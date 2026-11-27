//! Continuing a conversation from an earlier prompt: a new session holding the
//! history up to that point. The session it is made from is only read.
//!
//! Only the conversation goes back. Files on disk stay as they are now.
//!
//! A note beside the new file says which session it came from, so the two are
//! shown as one tree.

use crate::agent::Agent;
use crate::prompttree::{codex_node_id, Builder};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const NOTE_SUFFIX: &str = ".cpit-branch.json";
/// Records without an id that describe the session, copied up to the cut.
const CLAUDE_SETTINGS: [&str; 5] = ["mode", "permission-mode", "session-owner", "atis-latch", "ai-title"];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cut {
    /// Keep the prompt and everything that came of it.
    After,
    /// Keep only what came before the prompt, to ask it again.
    Before,
}

#[derive(Serialize, Debug)]
pub struct Branched {
    pub id: String,
    /// The whole text of the prompt branched at.
    pub prompt: String,
}

#[derive(Serialize, Deserialize)]
struct Note {
    file: String,
    from: String,
}

fn name_of(file: &Path) -> String {
    file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Records that the session in `new` was branched from the one in `from`.
pub(crate) fn link(new: &Path, from: &Path) -> std::io::Result<()> {
    let note = Note { file: name_of(new), from: name_of(from) };
    std::fs::write(new.with_extension("cpit-branch.json"), serde_json::to_vec(&note)?)
}

fn id_of(agent: Agent, file: &Path) -> String {
    match agent {
        Agent::Claude => file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
        _ => crate::agent_data::id_of(file),
    }
}

/// `file` and the sessions linked to it by branching, the oldest first. A
/// deleted session still links the ones on either side of it.
fn family(file: &Path) -> Vec<PathBuf> {
    let Some(dir) = file.parent() else { return vec![file.to_path_buf()] };
    let notes: Vec<Note> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(NOTE_SUFFIX))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect();
    let from: HashMap<&str, &str> = notes.iter().map(|n| (n.file.as_str(), n.from.as_str())).collect();
    let mut root = name_of(file);
    let mut seen = HashSet::new();
    while let Some(&up) = from.get(root.as_str()) {
        if !seen.insert(root.clone()) {
            break;
        }
        root = up.to_string();
    }
    let mut order = vec![root];
    let mut at = 0;
    while at < order.len() {
        let mut children: Vec<&str> = from.iter().filter(|(_, up)| **up == order[at]).map(|(file, _)| *file).collect();
        children.sort_unstable();
        for child in children {
            if !order.iter().any(|n| n == child) {
                order.push(child.to_string());
            }
        }
        at += 1;
    }
    // A note only ever names a file beside it.
    order.iter().filter(|n| !n.contains(['/', '\\'])).map(|n| dir.join(n)).filter(|p| p.is_file()).collect()
}

/// The session files making up the tree of `account`'s session, with their ids.
pub fn family_of(account: &str, id: &str) -> Result<Vec<(String, PathBuf)>> {
    let agent = crate::agent::of(account);
    let file = crate::session::session_file_path(account, id).ok_or_else(|| anyhow!("that session has nothing saved yet"))?;
    Ok(family(&file).into_iter().map(|f| (if f == file { id.to_string() } else { id_of(agent, &f) }, f)).collect())
}

fn raw_lines(file: &Path) -> Result<Vec<(String, Value)>> {
    let text = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
    // A line still being written is left out.
    Ok(text.lines().filter_map(|l| Some((l.to_string(), serde_json::from_str(l).ok()?))).collect())
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

const NOTHING_BEFORE: &str = "there is nothing before the first prompt; open a new pane instead";

/// The lines of a branch of a Claude session. Every line belonging to a prompt
/// on the way to the cut is kept: following parents from the last message alone
/// would lose the results of tools that ran side by side.
fn claude_lines(file: &Path, node: &str, cut: Cut, old: &str, new: &str) -> Result<(Vec<String>, usize)> {
    let mut builder = Builder::default();
    builder.read(Agent::Claude, file)?;
    let target = builder.node(node).ok_or_else(|| anyhow!("that prompt is not in the session any more"))?;
    let end = match cut {
        Cut::After => Some(target),
        Cut::Before => builder.parent_of(target),
    };
    if end.is_none() {
        bail!(NOTHING_BEFORE);
    }
    let path: HashSet<usize> = builder.path_to(end).into_iter().collect();
    let lines = raw_lines(file)?;
    let parents: HashMap<&str, &str> = lines
        .iter()
        .filter_map(|(_, v)| Some((str_of(v, "uuid")?, str_of(v, "parentUuid").or_else(|| str_of(v, "logicalParentUuid"))?)))
        .collect();
    let mut keep: HashSet<&str> = builder.owner.iter().filter(|(_, o)| o.is_some_and(|o| path.contains(&o))).map(|(id, _)| id.as_str()).collect();
    // And what they hang from, such as what was attached when the session began.
    let mut above: Vec<&str> = keep.iter().filter_map(|id| parents.get(id).copied()).collect();
    while let Some(id) = above.pop() {
        if !builder.owner.get(id).is_some_and(Option::is_some) && keep.insert(id) {
            above.extend(parents.get(id));
        }
    }
    let kept = |v: &Value| str_of(v, "uuid").is_some_and(|id| keep.contains(id));
    let last = lines.iter().rposition(|(_, v)| kept(v)).ok_or_else(|| anyhow!("nothing to keep"))?;
    let renamed = |line: &str| line.replace(&format!("\"sessionId\":\"{old}\""), &format!("\"sessionId\":\"{new}\""));
    let mut out: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(at, (_, v))| {
            kept(v)
                || (*at < last && str_of(v, "uuid").is_none() && str_of(v, "type").is_some_and(|t| CLAUDE_SETTINGS.contains(&t)))
                // What code rewind restores from: a snapshot for each prompt,
                // then a record for each file changed after it.
                || (str_of(v, "type") == Some("file-history-snapshot") && str_of(v, "messageId").is_some_and(|id| keep.contains(id)))
                || (str_of(v, "type") == Some("file-history-delta") && ["messageId", "snapshotMessageId"].iter().all(|key| str_of(v, key).is_some_and(|id| keep.contains(id))))
        })
        .map(|(_, (line, _))| renamed(line))
        .collect();
    let leaf = str_of(&lines[last].1, "uuid").unwrap_or_default();
    let label: String = builder.label_of(target).chars().take(60).collect();
    out.push(json!({"type": "last-prompt", "leafUuid": leaf, "sessionId": new}).to_string());
    let title = if cut == Cut::After { format!("Branch after: {label}") } else { format!("Retry: {label}") };
    out.push(json!({"type": "custom-title", "customTitle": title, "sessionId": new}).to_string());
    Ok((out, last))
}

/// The lines of a branch of a Codex session: its history is one line of turns,
/// so a branch is everything before the turn that follows the cut.
fn codex_lines(file: &Path, node: &str, cut: Cut, old: &str, new: &str) -> Result<Vec<String>> {
    let lines = raw_lines(file)?;
    // Every prompt's line, with its id and turn.
    let prompts: Vec<(usize, String, String)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, (_, v))| {
            let p = v.get("payload")?;
            let item = p.get("item").filter(|i| str_of(i, "type") == Some("UserMessage"))?;
            Some((at, codex_node_id(p, item), str_of(p, "turn_id").unwrap_or("").to_string()))
        })
        .collect();
    if prompts.is_empty() {
        bail!("this session is in an older Codex format that cannot be branched");
    }
    let at = prompts.iter().position(|(_, id, _)| id == node).ok_or_else(|| anyhow!("that prompt is not in the session any more"))?;
    let starts = |turn: &str, line: usize| {
        let started = lines[..line].iter().rposition(|(_, v)| v.get("payload").is_some_and(|p| str_of(p, "type") == Some("task_started") && str_of(p, "turn_id") == Some(turn)));
        started.unwrap_or(line)
    };
    let shares_turn = |other: usize| prompts.get(other).is_some_and(|p| p.2 == prompts[at].2);
    let end = match cut {
        Cut::Before => {
            if at == 0 {
                bail!(NOTHING_BEFORE);
            }
            if shares_turn(at - 1) {
                bail!("this was said while Codex was already working, so its turn cannot be split");
            }
            starts(&prompts[at].2, prompts[at].0)
        }
        Cut::After => {
            if shares_turn(at + 1) {
                bail!("more was said while Codex was still working; branch after the last of those");
            }
            match prompts.get(at + 1) {
                Some((line, _, turn)) => starts(turn, *line),
                None => lines.len(),
            }
        }
    };
    Ok(lines[..end].iter().map(|(line, _)| line.replace(old, new)).collect())
}

/// The lines of a branch of a Pi session: the entries leading to the cut.
fn pi_lines(file: &Path, node: &str, cut: Cut, new: &str) -> Result<Vec<String>> {
    let mut builder = Builder::default();
    builder.read(Agent::Pi, file)?;
    let target = builder.node(node).ok_or_else(|| anyhow!("that prompt is not in the session any more"))?;
    let lines = raw_lines(file)?;
    let entry = |v: &Value| str_of(v, "type") != Some("session");
    let parents: HashMap<&str, &str> = lines.iter().filter(|(_, v)| entry(v)).filter_map(|(_, v)| Some((str_of(v, "id")?, str_of(v, "parentId")?))).collect();
    let leaf = match cut {
        Cut::Before => {
            if builder.parent_of(target).is_none() {
                bail!(NOTHING_BEFORE);
            }
            parents.get(node).copied()
        }
        Cut::After => lines.iter().rev().filter(|(_, v)| entry(v)).filter_map(|(_, v)| str_of(v, "id")).find(|id| builder.owner.get(*id) == Some(&Some(target))),
    };
    let mut keep = HashSet::new();
    let mut step = leaf;
    while let Some(id) = step.filter(|id| keep.insert(*id)) {
        step = parents.get(id).copied();
    }
    let (_, header) = lines.iter().find(|(_, v)| !entry(v)).ok_or_else(|| anyhow!("this is not a Pi session"))?;
    let mut header = header.clone();
    header["id"] = json!(new);
    header["parentSession"] = json!(file.display().to_string());
    let kept = lines.iter().filter(|(_, v)| entry(v) && str_of(v, "id").is_some_and(|id| keep.contains(id)));
    Ok(std::iter::once(header.to_string()).chain(kept.map(|(line, _)| line.clone())).collect())
}

/// What a branch of `file` is called: the agent's own pattern, with the new id.
fn branch_file(agent: Agent, file: &Path, old: &str, new: &str) -> PathBuf {
    let name = name_of(file);
    let renamed = match agent {
        Agent::Claude => format!("{new}.jsonl"),
        _ if name.contains(old) => name.replace(old, new),
        _ => format!("{new}.jsonl"),
    };
    file.with_file_name(renamed)
}

/// The sub-agent transcripts the kept tool calls point to.
fn copy_subagents(file: &Path, dest: &Path, lines: &[String]) {
    let from = file.with_extension("").join("subagents");
    let to = dest.with_extension("").join("subagents");
    let agents = lines.iter().filter(|l| l.contains("\"agentId\"")).filter_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        str_of(v.get("toolUseResult")?, "agentId").map(str::to_string)
    });
    for id in agents.filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
        for ext in ["jsonl", "meta.json"] {
            let name = format!("agent-{id}.{ext}");
            if from.join(&name).is_file() && std::fs::create_dir_all(&to).is_ok() {
                let _ = std::fs::copy(from.join(&name), to.join(&name));
            }
        }
    }
}

/// Makes the branch of the session in `file` at the prompt `node`.
pub fn branch_file_at(agent: Agent, file: &Path, old: &str, node: &str, cut: Cut) -> Result<(String, PathBuf)> {
    let new = uuid::Uuid::new_v4().to_string();
    let lines = match agent {
        Agent::Claude => claude_lines(file, node, cut, old, &new)?.0,
        Agent::Codex => codex_lines(file, node, cut, old, &new)?,
        Agent::Pi => pi_lines(file, node, cut, &new)?,
    };
    let dest = branch_file(agent, file, old, &new);
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    if agent == Agent::Claude {
        crate::session::copy_file_history(file, &dest)?;
    }
    // The session appears whole or not at all.
    let partial = dest.with_extension("jsonl.partial");
    let written = std::fs::write(&partial, lines.join("\n") + "\n").and_then(|()| std::fs::rename(&partial, &dest));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    link(&dest, file)?;
    if agent == Agent::Claude {
        copy_subagents(file, &dest, &lines);
    }
    crate::layout::invalidate_stats();
    Ok((new, dest))
}

/// The whole text of the prompt `node`.
fn prompt_in(agent: Agent, file: &Path, node: &str) -> Option<String> {
    let lines = raw_lines(file).ok()?;
    let content = lines.iter().find_map(|(_, v)| match agent {
        Agent::Claude => (str_of(v, "uuid") == Some(node)).then(|| v.get("message")?.get("content").cloned()).flatten(),
        Agent::Pi => (str_of(v, "id") == Some(node)).then(|| v.get("message")?.get("content").cloned()).flatten(),
        Agent::Codex => {
            let p = v.get("payload")?;
            let item = p.get("item")?;
            (codex_node_id(p, item) == node).then(|| item.get("content").cloned()).flatten()
        }
    })?;
    Some(match content {
        Value::String(s) => s,
        Value::Array(parts) => parts.iter().filter_map(|p| str_of(p, "text")).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    })
}

/// Branches `account`'s session at the prompt `node`, wherever in the session's
/// family that prompt is.
pub fn branch(account: &str, session: &str, node: &str, cut: Cut) -> Result<Branched> {
    let agent = crate::agent::of(account);
    let mut files = family_of(account, session)?;
    // The session asked about first, so it is the source when it has the prompt.
    files.sort_by_key(|(id, _)| id != session);
    for (id, file) in &files {
        let mut builder = Builder::default();
        builder.read(agent, file)?;
        if builder.node(node).is_some() {
            let prompt = prompt_in(agent, file, node).unwrap_or_default();
            let (new, _) = branch_file_at(agent, file, id, node, cut)?;
            return Ok(Branched { id: new, prompt });
        }
    }
    Err(anyhow!("that prompt is not in the session any more"))
}

/// Changes when any file of the session's tree does: cheap enough to ask often.
pub fn stamp(account: &str, session: &str) -> Result<String> {
    let mut out = String::new();
    for (_, file) in family_of(account, session)? {
        let meta = std::fs::metadata(&file)?;
        let modified = meta.modified()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        out.push_str(&format!("{}:{modified};", meta.len()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompttree::build_family;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cockpit-branch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(file: &Path, lines: &[Value]) {
        std::fs::write(file, lines.iter().map(|v| v.to_string() + "\n").collect::<String>()).unwrap();
    }

    fn user(uuid: &str, parent: Option<&str>, content: Value) -> Value {
        json!({"type":"user","uuid":uuid,"parentUuid":parent,"sessionId":"old","message":{"role":"user","content":content}})
    }
    fn assistant(uuid: &str, parent: &str, block: Value) -> Value {
        json!({"type":"assistant","uuid":uuid,"parentUuid":parent,"sessionId":"old","message":{"role":"assistant","content":[block]}})
    }
    fn result(uuid: &str, parent: &str, id: &str) -> Value {
        user(uuid, Some(parent), json!([{"type":"tool_result","tool_use_id":id,"content":"x"}]))
    }
    fn call(id: &str) -> Value {
        json!({"type":"tool_use","id":id,"name":"Bash","input":{"command":"ls"}})
    }

    /// The shape Claude Code writes when two tools run side by side: only one
    /// of their results is on the chain of parents.
    fn claude_session(file: &Path) {
        write(file, &[
            json!({"type":"queue-operation","sessionId":"old"}),
            user("1", None, json!("first")),
            assistant("2", "1", json!({"type":"text","text":"ok"})),
            user("3", Some("2"), json!("second, in parallel")),
            assistant("4", "3", call("a")),
            assistant("5", "4", call("b")),
            result("6", "4", "a"),
            result("7", "5", "b"),
            assistant("8", "7", json!({"type":"text","text":"both done"})),
            json!({"type":"mode","mode":"normal","sessionId":"old"}),
            user("9", Some("8"), json!("third")),
            assistant("10", "9", json!({"type":"text","text":"later"})),
            user("11", Some("2"), json!("a way left behind")),
            json!({"type":"custom-title","customTitle":"mine","sessionId":"old"}),
        ]);
    }

    fn uuids(file: &Path) -> Vec<String> {
        raw_lines(file).unwrap().iter().filter_map(|(_, v)| str_of(v, "uuid").map(str::to_string)).collect()
    }

    #[test]
    fn a_claude_branch_keeps_parallel_results_and_leaves_other_ways_out() {
        let dir = temp("claude");
        let file = dir.join("old.jsonl");
        claude_session(&file);
        let original = std::fs::read(&file).unwrap();
        let (id, after) = branch_file_at(Agent::Claude, &file, "old", "3", Cut::After).unwrap();
        assert_eq!(uuids(&after), ["1", "2", "3", "4", "5", "6", "7", "8"]);
        let text = std::fs::read_to_string(&after).unwrap();
        assert!(!text.contains("\"sessionId\":\"old\"") && text.contains(&id));
        let lines = raw_lines(&after).unwrap();
        assert_eq!(str_of(&lines[lines.len() - 2].1, "leafUuid"), Some("8"));
        assert_eq!(str_of(&lines[lines.len() - 1].1, "customTitle"), Some("Branch after: second, in parallel"));
        let (_, before) = branch_file_at(Agent::Claude, &file, "old", "3", Cut::Before).unwrap();
        assert_eq!(uuids(&before), ["1", "2"]);
        assert!(branch_file_at(Agent::Claude, &file, "old", "1", Cut::Before).is_err());
        assert!(branch_file_at(Agent::Claude, &file, "old", "gone", Cut::After).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), original, "the original is only read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_of_a_session_can_still_rewind_code() {
        let account = temp("rewind");
        let dir = account.join("projects").join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("old.jsonl");
        let snapshot = |prompt: &str| json!({"type":"file-history-snapshot","messageId":prompt,"snapshot":{"messageId":prompt,"trackedFileBackups":{}}});
        let delta = |by: &str, prompt: &str| json!({"type":"file-history-delta","messageId":by,"snapshotMessageId":prompt,"trackingPath":"a.rs","backup":{"backupFileName":"f@v1"}});
        write(&file, &[
            user("1", None, json!("first")),
            snapshot("1"),
            assistant("2", "1", call("a")),
            delta("2", "1"),
            user("3", Some("2"), json!("second")),
            snapshot("3"),
            assistant("4", "3", call("b")),
            delta("4", "3"),
        ]);
        let backup = account.join("file-history").join("old").join("f@v1");
        std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
        std::fs::write(&backup, "before").unwrap();
        let has_backup = |id: &str| std::fs::read_to_string(account.join("file-history").join(id).join("f@v1")).is_ok_and(|text| text == "before");
        let history = |id: &str| raw_lines(&dir.join(format!("{id}.jsonl"))).unwrap().iter().filter(|(_, v)| str_of(v, "type").is_some_and(|t| t.starts_with("file-history"))).count();
        // A branch keeps the records of the prompts it keeps, and only those.
        let (branched, _) = branch_file_at(Agent::Claude, &file, "old", "1", Cut::After).unwrap();
        assert_eq!((history(&branched), has_backup(&branched)), (2, true));
        let (retry, _) = branch_file_at(Agent::Claude, &file, "old", "3", Cut::Before).unwrap();
        assert_eq!((history(&retry), has_backup(&retry)), (2, true));
        let cloned = crate::session::clone_file(&file).unwrap();
        assert_eq!((history(&cloned), has_backup(&cloned)), (4, true));
        let forked = crate::transcript::Editor::open(&file, "old").unwrap().fork(99).unwrap();
        assert!(has_backup(&forked));
        let _ = std::fs::remove_dir_all(&account);
    }

    #[test]
    fn branches_show_in_one_tree_even_after_a_middle_one_is_deleted() {
        let dir = temp("family");
        let file = dir.join("old.jsonl");
        claude_session(&file);
        let (first, middle) = branch_file_at(Agent::Claude, &file, "old", "3", Cut::After).unwrap();
        // The branch goes its own way, then is branched itself.
        let mut text = std::fs::read_to_string(&middle).unwrap();
        text += &(user("n1", Some("8"), json!("in the branch")).to_string() + "\n");
        std::fs::write(&middle, text).unwrap();
        let (_, last) = branch_file_at(Agent::Claude, &middle, &first, "n1", Cut::After).unwrap();
        let files = family(&last);
        assert_eq!(files, [file.clone(), middle.clone(), last.clone()]);
        let named: Vec<(String, PathBuf)> = files.iter().map(|f| (id_of(Agent::Claude, f), f.clone())).collect();
        let tree = build_family(Agent::Claude, &named, "old").unwrap();
        let shape: Vec<(&str, Option<usize>)> = tree.nodes.iter().map(|n| (n.id.as_str(), n.parent)).collect();
        assert_eq!(shape, [("1", None), ("3", Some(0)), ("9", Some(1)), ("11", Some(0)), ("n1", Some(1))]);
        // Shared tool calls are counted once.
        assert_eq!(tree.nodes[1].tools, 2);
        assert_eq!(tree.sessions.iter().map(|m| m.head).collect::<Vec<_>>(), [Some(3), Some(4), Some(4)]);
        std::fs::remove_file(&middle).unwrap();
        assert_eq!(family(&file), [file.clone(), last.clone()]);
        // A note cannot point outside its folder.
        std::fs::write(dir.join(format!("x{NOTE_SUFFIX}")), json!({"file":"../secret.jsonl","from":"old.jsonl"}).to_string()).unwrap();
        assert_eq!(family(&file).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_codex_branch_is_everything_before_the_next_turn() {
        let dir = temp("codex");
        let old = "01a20f54-2aab-7481-8cd4-11221a3053f7";
        let file = dir.join(format!("rollout-2026-11-27T10-00-00-{old}.jsonl"));
        let event = |p: Value| json!({"type":"event_msg","payload":p});
        let mut lines = vec![json!({"type":"session_meta","payload":{"id":old,"session_id":old,"cwd":"C:/p"}})];
        for turn in ["t1", "t2", "t3"] {
            lines.push(event(json!({"type":"task_started","turn_id":turn})));
            lines.push(event(json!({"type":"item_completed","turn_id":turn,"thread_id":old,"item":{"type":"UserMessage","id":"u","content":[{"type":"text","text":turn}]}})));
            lines.push(event(json!({"type":"task_complete","turn_id":turn})));
        }
        write(&file, &lines);
        let (id, after) = branch_file_at(Agent::Codex, &file, old, "t2/u", Cut::After).unwrap();
        assert_eq!(name_of(&after), format!("rollout-2026-11-27T10-00-00-{id}.jsonl"));
        assert_eq!(raw_lines(&after).unwrap().len(), 7);
        assert!(!std::fs::read_to_string(&after).unwrap().contains(old));
        assert_eq!(crate::agent_data::header(&after).unwrap().id, id);
        let (_, before) = branch_file_at(Agent::Codex, &file, old, "t2/u", Cut::Before).unwrap();
        assert_eq!(raw_lines(&before).unwrap().len(), 4);
        assert!(branch_file_at(Agent::Codex, &file, old, "t1/u", Cut::Before).is_err());
        assert_eq!(prompt_in(Agent::Codex, &file, "t3/u").as_deref(), Some("t3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pi_branch_keeps_the_way_to_the_prompt() {
        let dir = temp("pi");
        let file = dir.join("2026-09-12T19-47-27-726Z_old.jsonl");
        let message = |id: &str, parent: Option<&str>, role: &str| json!({"type":"message","id":id,"parentId":parent,"message":{"role":role,"content":id}});
        write(&file, &[
            json!({"type":"session","version":3,"id":"old","cwd":"C:/p"}),
            message("1", None, "user"),
            message("2", Some("1"), "assistant"),
            message("3", Some("2"), "user"),
            message("4", Some("2"), "user"),
            message("5", Some("3"), "assistant"),
        ]);
        let ids = |f: &Path| raw_lines(f).unwrap().iter().map(|(_, v)| str_of(v, "id").unwrap().to_string()).collect::<Vec<_>>();
        let (id, after) = branch_file_at(Agent::Pi, &file, "old", "3", Cut::After).unwrap();
        assert_eq!(ids(&after), [id.as_str(), "1", "2", "3", "5"]);
        assert_eq!(name_of(&after), format!("2026-09-12T19-47-27-726Z_{id}.jsonl"));
        let (id, before) = branch_file_at(Agent::Pi, &file, "old", "3", Cut::Before).unwrap();
        assert_eq!(ids(&before), [id.as_str(), "1", "2"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
