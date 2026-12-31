//! What the sessions of Claude Code are doing, worked out from the events it hands to its hooks.
use crate::agents::Phase;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One session, the way it is kept between two events. Nothing of the conversation but a title.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub title: String,
    /// The folder it works in, by name.
    pub project: String,
    pub state: State,
    /// Since when, in seconds since 1970.
    pub at: i64,
    /// The window it was started from; 0 if nobody knows.
    pub window: isize,
    /// Put aside by the user, until there is news of it.
    pub hidden: bool,
    /// It runs in the cloud, and this is the page it is on, if it said so.
    pub cloud: bool,
    pub link: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    #[default]
    Working,
    Question,
    Approval,
    Done,
    Failed,
}
impl State {
    pub fn phase(self) -> Phase {
        match self {
            State::Working => Phase::Working,
            State::Question => Phase::Question,
            State::Approval => Phase::Approval,
            State::Done => Phase::Done,
            State::Failed => Phase::Failed,
        }
    }
    /// It is over, and stays on the bar until somebody has looked.
    pub fn over(self) -> bool {
        matches!(self, State::Done | State::Failed)
    }
}

/// The events Smooth asks for, and which kinds of them.
pub const EVENTS: &[(&str, &str)] = &[
    ("UserPromptSubmit", ""),
    ("PostToolUse", ""),
    ("PostToolUseFailure", ""),
    ("Notification", "permission_prompt|elicitation_dialog|elicitation_url_dialog|agent_needs_input"),
    ("Stop", ""),
    ("StopFailure", ""),
    ("Interrupt", ""),
    ("SessionEnd", ""),
];

const DAY: i64 = 86400;
/// Nobody has told how these ended, so the program was closed the hard way, or the computer was.
const LOST: i64 = DAY;
const OLD: i64 = 7 * DAY;

/// What becomes of a session with this event. `None`: there is nothing to tell about it any more.
/// `window` is the one in front.
pub fn step(was: Option<Session>, event: &Value, now: i64, window: isize) -> Option<Session> {
    let text = |k: &str| event[k].as_str().unwrap_or("");
    let to = |state| {
        let mut s = was.clone().unwrap_or_default();
        if s.id.is_empty() || s.state != state {
            s.at = now;
            s.hidden = false;
        }
        s.id = text("session_id").into();
        s.state = state;
        if let Some(folder) = text("cwd").rsplit(['/', '\\']).find(|p| !p.is_empty()).filter(|_| s.project.is_empty()) {
            s.project = folder.into();
        }
        Some(s)
    };
    match text("hook_event_name") {
        "UserPromptSubmit" => {
            let mut s = to(State::Working)?;
            s.at = now;
            s.hidden = false;
            if s.window == 0 {
                s.window = window;
            }
            let named = text("session_title").trim();
            if !named.is_empty() {
                s.title = short(named);
            } else if s.title.is_empty() {
                s.title = title(text("prompt"));
            }
            Some(s)
        }
        // It has got its answer, and goes on.
        "PostToolUse" | "PostToolUseFailure" if was.as_ref().is_some_and(|s| s.state.phase().waits()) => to(State::Working),
        "Notification" if text("notification_type") == "permission_prompt" => to(State::Approval),
        "Notification" => to(State::Question),
        "Stop" => {
            // A command left running does not keep it from being done, a helper does: it comes back to it.
            let helped = event["background_tasks"].as_array().is_some_and(|a| a.iter().any(|t| !matches!(t["type"].as_str(), Some("shell" | "monitor") | None)));
            to(if helped { State::Working } else { State::Done })
        }
        "StopFailure" => to(State::Failed),
        // Whoever stops it is there, and knows.
        "Interrupt" => None,
        "SessionEnd" => was.filter(|s| s.state.over()),
        _ => was,
    }
}

/// The first line somebody wrote, without what programs put in front of it.
fn title(prompt: &str) -> String {
    prompt.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('<')).map(short).unwrap_or_default()
}
fn short(s: &str) -> String {
    let mut out: String = s.chars().take(80).collect();
    if s.chars().nth(80).is_some() {
        out.push('…');
    }
    out
}

/// What Claude in the cloud has to say, about one thread.
#[derive(Deserialize)]
struct Word {
    id: String,
    state: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    link: String,
}
/// Which session a message from the cloud is about, and what becomes of it: `None` when there is nothing to tell any more.
/// Whoever knows the address can write there, so nothing of it is believed but words to show.
pub fn told(message: &str, at: i64) -> Option<(String, Option<Session>)> {
    let w: Word = serde_json::from_str(message.trim()).ok()?;
    // Never one of those on this computer.
    let id = format!("cloud-{}", w.id);
    file(&id).filter(|_| !w.id.is_empty())?;
    let state = match w.state.as_str() {
        "done" => State::Done,
        "need" => State::Question,
        "failed" => State::Failed,
        "clear" => return Some((id, None)),
        _ => return None,
    };
    let line = |s: &str| short(s.split_whitespace().collect::<Vec<_>>().join(" ").as_str());
    let link = if w.link.starts_with("https://claude.ai/") { w.link } else { String::new() };
    Some((id.clone(), Some(Session { id, title: line(&w.title), project: line(&w.project), state, at, cloud: true, link, ..Default::default() })))
}
/// What to put into the instructions of a project, so that Claude tells.
pub fn brief(address: &str) -> String {
    include_str!("claude.txt").replace("{address}", address)
}

/// The name of its file, if it is one that can be a file.
pub fn file(id: &str) -> Option<String> {
    (!id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| format!("{id}.json"))
}
/// Is it still worth showing?
pub fn fresh(s: &Session, now: i64) -> bool {
    // Nothing in the cloud ends with the computer.
    now - s.at < if s.state.over() || s.cloud { OLD } else { LOST }
}
/// What waits for the user comes first, then what is over, then the rest. The newest of each on top.
pub fn sort(all: &mut [Session]) {
    all.sort_by_key(|s| {
        let rank = match s.state {
            State::Question | State::Approval => 0,
            State::Failed | State::Done => 1,
            State::Working => 2,
        };
        (rank, -s.at)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(events: &[Value]) -> Option<Session> {
        events.iter().enumerate().fold(None, |s, (i, e)| {
            let mut e = e.clone();
            e["session_id"] = "a-1".into();
            e["cwd"] = r"C:\Code\notes".into();
            step(s, &e, 100 + i as i64, 7)
        })
    }
    fn ask(prompt: &str) -> Value {
        json!({"hook_event_name": "UserPromptSubmit", "prompt": prompt})
    }
    fn plain(name: &str) -> Value {
        json!({"hook_event_name": name})
    }

    #[test]
    fn from_question_to_answer() {
        let s = run(&[ask("\n<file>x</file>\nFix the export button\nplease")]).unwrap();
        assert_eq!((s.title.as_str(), s.project.as_str(), s.state, s.window), ("Fix the export button", "notes", State::Working, 7));
        let s = run(&[ask("Fix it"), plain("Stop")]).unwrap();
        assert_eq!((s.state, s.at, s.title.as_str()), (State::Done, 101, "Fix it"));
        // The next question makes it work again, under the same name.
        let s = run(&[ask("Fix it"), plain("Stop"), ask("And that")]).unwrap();
        assert_eq!((s.state, s.at, s.title.as_str()), (State::Working, 102, "Fix it"));
        assert_eq!(run(&[ask("Fix it"), plain("StopFailure")]).unwrap().state, State::Failed);
    }
    #[test]
    fn it_waits_until_it_goes_on() {
        let wants = json!({"hook_event_name": "Notification", "notification_type": "permission_prompt"});
        let form = json!({"hook_event_name": "Notification", "notification_type": "elicitation_dialog"});
        assert_eq!(run(&[ask("x"), wants.clone()]).unwrap().state, State::Approval);
        assert_eq!(run(&[ask("x"), form]).unwrap().state, State::Question);
        assert_eq!(run(&[ask("x"), wants, plain("PostToolUse")]).unwrap().state, State::Working);
        let s = run(&[ask("x"), plain("Stop"), plain("PostToolUse")]).unwrap();
        assert_eq!((s.state, s.at), (State::Done, 101), "a late word about a tool changes nothing");
    }
    #[test]
    fn helpers_keep_it_at_work() {
        let stop = |kind: &str| json!({"hook_event_name": "Stop", "background_tasks": [{"id": "1", "type": kind}]});
        assert_eq!(run(&[ask("x"), stop("subagent")]).unwrap().state, State::Working);
        assert_eq!(run(&[ask("x"), stop("shell")]).unwrap().state, State::Done);
    }
    #[test]
    fn put_aside_until_there_is_news() {
        let aside = Session { hidden: true, ..run(&[ask("Fix it")]).unwrap() };
        let then = |e: Value| step(Some(aside.clone()), &e, 200, 7).unwrap();
        assert!(then(plain("PostToolUse")).hidden, "it only goes on");
        let done = then(plain("Stop"));
        assert_eq!((done.hidden, done.state, done.title.as_str()), (false, State::Done, "Fix it"));
        assert!(!then(ask("And that")).hidden);
        assert!(!then(json!({"hook_event_name": "Notification", "notification_type": "permission_prompt"})).hidden);
    }
    #[test]
    fn words_from_the_cloud() {
        let (id, s) = told(r#"{"id":"cmsg_1","state":"need","title":"Pick a\n relay","project":"Smooth","link":"https://claude.ai/code/x"}"#, 5).unwrap();
        let s = s.unwrap();
        assert_eq!((id.as_str(), s.title.as_str(), s.state, s.at), ("cloud-cmsg_1", "Pick a relay", State::Question, 5));
        assert_eq!(s.link, "https://claude.ai/code/x");
        assert!(fresh(&s, 2 * DAY) && !fresh(&s, 8 * DAY));
        assert_eq!(told(r#"{"id":"a","state":"clear"}"#, 5).unwrap(), ("cloud-a".into(), None));
        assert_eq!(told(r#"{"id":"a","state":"done","link":"file:///c:/x.exe"}"#, 5).unwrap().1.unwrap().link, "");
        for bad in ["", "hello", r#"{"id":"","state":"done"}"#, r#"{"id":"../x","state":"done"}"#, r#"{"id":"a","state":"dance"}"#] {
            assert_eq!(told(bad, 5), None, "{bad}");
        }
        // Each example in the instructions is one we understand.
        let brief = brief("https://ntfy.sh/x");
        assert!(brief.contains("https://ntfy.sh/x") && !brief.contains("{address}"));
        assert_eq!(brief.lines().filter(|l| told(l, 5).is_some()).count(), 1);
    }
    #[test]
    fn only_what_nobody_saw_stays() {
        assert_eq!(run(&[ask("x"), plain("SessionEnd")]), None);
        assert_eq!(run(&[ask("x"), plain("Interrupt")]), None);
        assert_eq!(run(&[ask("x"), plain("Stop"), plain("SessionEnd")]).unwrap().state, State::Done);
        assert_eq!(run(&[plain("PostToolUse")]), None);
        assert_eq!(run(&[json!({})]), None);
        let s = |state, at| Session { state, at, ..Default::default() };
        assert!(fresh(&s(State::Done, 0), 2 * DAY) && !fresh(&s(State::Working, 0), 2 * DAY) && !fresh(&s(State::Done, 0), 8 * DAY));
        let mut all = [s(State::Working, 9), s(State::Done, 1), s(State::Done, 2), s(State::Approval, 0)];
        sort(&mut all);
        assert_eq!(all.map(|s| s.at), [0, 2, 1, 9]);
    }
    #[test]
    fn names_that_are_no_files() {
        assert_eq!(file("0a-b").as_deref(), Some("0a-b.json"));
        for bad in ["", "..", "a/b", r"a\b", "c:x"] {
            assert_eq!(file(bad), None);
        }
        assert_eq!(short(&"ư".repeat(90)).chars().count(), 81);
    }
}
