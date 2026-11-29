//! Reading what Codex and Pi save: their session files, and the usage limits
//! Codex records in them. Claude's formats are handled where they always were
//! (`session.rs`, `quota.rs`), which call in here for the other two.

use crate::agent::Agent;
use crate::quota::Quota;
use crate::session::Turn;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How much of a session file is searched for its first prompt.
const HEAD_LINES: usize = 400;
/// How much of the end of a Codex session is searched for its latest limits.
const TAIL_BYTES: u64 = 512 * 1024;

/// The first record of a Codex or Pi session says what it is.
pub struct Header {
    pub agent: Agent,
    pub id: String,
    pub cwd: String,
}

fn parse_header(line: &str) -> Option<Header> {
    let v: Value = serde_json::from_str(line).ok()?;
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    match v.get("type")?.as_str()? {
        "session_meta" => {
            let p = v.get("payload")?;
            Some(Header { agent: Agent::Codex, id: text(p, "id")?, cwd: text(p, "cwd").unwrap_or_default() })
        }
        // Claude has no record of this type.
        "session" => Some(Header { agent: Agent::Pi, id: text(&v, "id")?, cwd: text(&v, "cwd")? }),
        _ => None,
    }
}

/// `file`'s header when it is a Codex or Pi session; None for a Claude one.
pub fn header(file: &Path) -> Option<Header> {
    let mut line = String::new();
    BufReader::new(std::fs::File::open(file).ok()?).read_line(&mut line).ok()?;
    parse_header(&line)
}

/// Calls `f` for every session file under an agent's data folder. Codex files
/// them by date, Pi by project folder.
pub fn for_each_file(home: &Path, f: &mut dyn FnMut(PathBuf, SystemTime)) {
    fn walk(dir: &Path, depth: usize, f: &mut dyn FnMut(PathBuf, SystemTime)) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && depth < 4 {
                walk(&entry.path(), depth + 1, f);
            } else if kind.is_file() && entry.path().extension().is_some_and(|e| e == "jsonl") {
                let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                f(entry.path(), modified);
            }
        }
    }
    walk(&home.join("sessions"), 0, f)
}

/// The id a session file is for. Both agents end the file name with it, after
/// a timestamp, so most files need not be opened.
pub fn id_of(file: &Path) -> String {
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if let Some((_, id)) = stem.rsplit_once('_') {
        return id.to_string(); // Pi: <timestamp>_<id>
    }
    // Codex: rollout-<date>T<time>-<uuid>
    let tail = stem.len().checked_sub(36).and_then(|at| stem.get(at..));
    match tail.filter(|t| uuid::Uuid::parse_str(t).is_ok()) {
        Some(id) => id.to_string(),
        None => header(file).map(|h| h.id).unwrap_or(stem),
    }
}

pub fn find(home: &Path, id: &str) -> Option<PathBuf> {
    let mut found = None;
    for_each_file(home, &mut |file, _| {
        if found.is_none() && id_of(&file) == id {
            found = Some(file);
        }
    });
    found
}

/// The session an agent started in `cwd` after `since`: how a new Codex or Pi
/// pane learns its id, which cannot be chosen up front. `taken` are ids that
/// belong to other panes.
pub fn started_since(home: &Path, cwd: &Path, since: SystemTime, taken: &[String]) -> Option<String> {
    let wanted = crate::sessions::norm_path(&cwd.to_string_lossy());
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    for_each_file(home, &mut |file, modified| {
        let created = std::fs::metadata(&file).and_then(|m| m.created()).unwrap_or(modified);
        if created >= since {
            candidates.push((created, file));
        }
    });
    candidates.sort();
    candidates.into_iter().find_map(|(_, file)| {
        let h = header(&file)?;
        (crate::sessions::same_path(&crate::sessions::norm_path(&h.cwd), &wanted) && !taken.contains(&h.id)).then_some(h.id)
    })
}

/// The text of a message's content: a string, or parts with text in them.
fn content_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// The message one line holds, if it holds one.
fn turn_of(agent: Agent, v: &Value) -> Option<Turn> {
    let (role, text) = match agent {
        Agent::Codex => {
            // What was typed and said; the raw model items also hold context
            // the user never wrote.
            let p = v.get("payload")?;
            if v.get("type")?.as_str()? != "event_msg" {
                return None;
            }
            match p.get("type")?.as_str()? {
                "item_completed" => {
                    let item = p.get("item")?;
                    let role = match item.get("type")?.as_str()? {
                        "UserMessage" => "user",
                        "AgentMessage" => "assistant",
                        _ => return None,
                    };
                    (role, content_text(item.get("content")?))
                }
                // Earlier versions.
                "user_message" => ("user", p.get("message")?.as_str()?.to_string()),
                "agent_message" => ("assistant", p.get("message")?.as_str()?.to_string()),
                _ => return None,
            }
        }
        Agent::Pi => {
            if v.get("type")?.as_str()? != "message" {
                return None;
            }
            let m = v.get("message")?;
            let role = match m.get("role")?.as_str()? {
                "user" => "user",
                "assistant" => "assistant",
                _ => return None,
            };
            (role, content_text(m.get("content")?))
        }
        Agent::Claude => return None,
    };
    (!text.trim().is_empty()).then(|| Turn { role: role.to_string(), text })
}

fn turns(file: &Path, agent: Agent, limit: usize) -> impl Iterator<Item = Turn> {
    std::fs::File::open(file)
        .ok()
        .into_iter()
        .flat_map(|f| BufReader::new(f).lines().map_while(std::io::Result::ok))
        .take(limit)
        .filter_map(move |line| turn_of(agent, &serde_json::from_str(&line).ok()?))
}

pub fn transcript(file: &Path, agent: Agent) -> Vec<Turn> {
    turns(file, agent, usize::MAX).collect()
}

/// What the session lists show for a session: its first prompt.
pub fn first_prompt(file: &Path, agent: Agent) -> String {
    turns(file, agent, HEAD_LINES)
        .find(|t| t.role == "user")
        .map(|t| t.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect())
        .unwrap_or_default()
}

/// The two windows of a Codex `rate_limits` record, put where tayson keeps
/// Claude's: short windows as the 5-hour one, longer ones as the 7-day one.
fn codex_quota(limits: &Value, updated_ms: f64) -> Quota {
    let mut quota = Quota { updated_ms, ..Default::default() };
    for window in ["primary", "secondary"] {
        let Some(w) = limits.get(window).filter(|w| w.is_object()) else { continue };
        let number = |key: &str| w.get(key).and_then(Value::as_f64);
        let (pct, resets) = (number("used_percent"), number("resets_at"));
        if number("window_minutes").is_some_and(|m| m <= 360.0) {
            (quota.five_pct, quota.five_resets_at) = (pct, resets);
        } else {
            (quota.seven_pct, quota.seven_resets_at) = (pct, resets);
        }
    }
    quota
}

fn last_limits(file: &Path) -> Option<Value> {
    let mut f = std::fs::File::open(file).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES))).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes).lines().rev().filter(|l| l.contains("\"rate_limits\"")).find_map(|line| {
        let v: Value = serde_json::from_str(line).ok()?;
        v.get("payload")?.get("rate_limits").filter(|r| r.is_object()).cloned()
    })
}

/// The latest limits a Codex account recorded. Codex writes them while it is
/// used, so an idle account's reading can be old.
pub fn codex_usage(home: &Path) -> Option<Quota> {
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for_each_file(home, &mut |file, modified| files.push((modified, file)));
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().take(5).find_map(|(modified, file)| {
        let ms = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_millis() as f64;
        Some(codex_quota(&last_limits(&file)?, ms))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cockpit-agent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    const ID: &str = "01a20f54-2aab-7481-8cd4-11221a3053f7";

    fn codex_home(name: &str) -> (PathBuf, PathBuf) {
        let home = temp(name);
        let dir = home.join("sessions/2026/11/25");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("rollout-2026-11-25T03-51-48-{ID}.jsonl"));
        let lines = [
            format!(r#"{{"type":"session_meta","payload":{{"id":"{ID}","cwd":"C:\\proj"}}}}"#),
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hidden context"}]}}"#.to_string(),
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"fix  the\nbuild"}]}}}"#.to_string(),
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"done"}]}}}"#.to_string(),
            r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":42.0,"window_minutes":10080,"resets_at":2000},"secondary":null}}}"#.to_string(),
        ];
        std::fs::write(&file, lines.join("\n")).unwrap();
        (home, file)
    }

    #[test]
    fn a_codex_session_is_read() {
        let (home, file) = codex_home("codex");
        let h = header(&file).unwrap();
        assert_eq!((h.agent, h.id.as_str(), h.cwd.as_str()), (Agent::Codex, ID, "C:\\proj"));
        assert_eq!(id_of(&file), ID);
        assert_eq!(find(&home, ID), Some(file.clone()));
        assert_eq!(first_prompt(&file, Agent::Codex), "fix the build");
        let said: Vec<(String, String)> = transcript(&file, Agent::Codex).into_iter().map(|t| (t.role, t.text)).collect();
        assert_eq!(said, [("user".into(), "fix  the\nbuild".into()), ("assistant".into(), "done".into())]);
        let q = codex_usage(&home).unwrap();
        assert_eq!((q.five_pct, q.seven_pct, q.seven_resets_at), (None, Some(42.0), Some(2000.0)));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_new_session_is_matched_by_folder_and_not_shared() {
        let (home, _) = codex_home("since");
        let before = SystemTime::now() - std::time::Duration::from_secs(60);
        let found = |cwd: &str, since, taken: &[String]| started_since(&home, Path::new(cwd), since, taken);
        assert_eq!(found("c:/proj", before, &[]).as_deref(), Some(ID));
        assert_eq!(found("C:/other", before, &[]), None);
        assert_eq!(found("C:/proj", before, &[ID.to_string()]), None);
        assert_eq!(found("C:/proj", SystemTime::now() + std::time::Duration::from_secs(60), &[]), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_pi_session_is_read_and_claude_is_left_alone() {
        let home = temp("pi");
        let dir = home.join("sessions/--C--proj--");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("2026-09-12T19-47-27-726Z_abc.jsonl");
        std::fs::write(&file, "{\"type\":\"session\",\"version\":3,\"id\":\"abc\",\"cwd\":\"C:/proj\"}\n{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n").unwrap();
        assert_eq!(header(&file).unwrap().agent, Agent::Pi);
        assert_eq!(id_of(&file), "abc");
        assert_eq!(first_prompt(&file, Agent::Pi), "hi");
        assert!(parse_header(r#"{"type":"user","cwd":"C:/p","message":{}}"#).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }
}
