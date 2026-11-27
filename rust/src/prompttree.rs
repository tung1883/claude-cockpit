//! A Claude Code session as a tree of prompts: what the user asked, where the
//! conversation was taken back and continued another way, and for each prompt
//! what the transcript records was changed and run.
//!
//! The "receipts" are only what was recorded. Edits made by shell commands or
//! by sub-agents are not seen, and a command that succeeded says nothing about
//! what it covered.

use crate::toc::{self, EntryKind};
use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::BufRead;
use std::path::Path;

const TEXT_CAP: usize = 3000;
const COMMAND_CAP: usize = 200;
/// Commands listed per prompt; the latest are kept.
const MAX_COMMANDS: usize = 12;

/// What the record shows about a prompt's changes.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Evidence {
    /// No file was changed by an edit tool.
    NoEdits,
    /// Nothing ran after the last edit.
    NothingRan,
    /// The last test run after the last edit reported an error.
    TestFailed,
    /// Something ran after the last edit, but no test command.
    SomethingRan,
    /// A test command ran after the last edit, but was piped or chained, so
    /// the record does not say whether the tests passed.
    TestUnclear,
    /// A test command, run on its own after the last edit, succeeded.
    TestPassed,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub command: String,
    /// None when no result was recorded.
    pub failed: Option<bool>,
    pub after_last_edit: bool,
    pub test: bool,
    /// Piped or chained, so its success may not be the test's.
    pub mixed: bool,
}

#[derive(Serialize, Debug)]
pub struct File {
    pub path: String,
    pub edits: usize,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    /// Index of the prompt this one continued from; None for a start.
    pub parent: Option<usize>,
    pub kind: &'static str,
    pub label: String,
    pub text: String,
    /// The last thing the agent said before the next prompt.
    pub reply: String,
    pub time: String,
    pub tools: usize,
    pub files: Vec<File>,
    pub commands: Vec<Command>,
    pub evidence: Evidence,
    /// On the way from the start to the newest message.
    pub current: bool,
}

#[derive(Serialize, Debug)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// Prompts continued in more than one way.
    pub forks: usize,
}

fn clip(text: &str, cap: usize) -> String {
    let mut out: String = text.chars().take(cap).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// Commands that run tests, as typed.
fn is_test(command: &str) -> bool {
    const RUNNERS: [&str; 14] = ["cargo test", "cargo nextest", "npm test", "npm run test", "pnpm test", "yarn test", "pytest", "go test", "vitest", "jest", "dotnet test", "gradle test", "gradlew test", "mvn test"];
    let lower = command.to_lowercase();
    RUNNERS.iter().any(|r| lower.contains(r))
}

/// Whether the exit status may come from something other than the command
/// itself: a pipe, another command after it, or an ignored failure.
fn is_mixed(command: &str) -> bool {
    let body = command.trim();
    // Leading `cd somewhere &&` changes folder and fails the whole line.
    let body = body.strip_prefix("cd ").and_then(|rest| rest.split_once("&&")).map_or(body, |(_, after)| after.trim());
    body.contains(['|', ';', '\n']) || body.contains("&&") || body.ends_with('&')
}

/// What is gathered for one prompt while reading.
#[derive(Default)]
struct Turn {
    tools: usize,
    /// Position of each edit and command, to tell what came after what.
    clock: usize,
    edits: Vec<(String, usize, String)>,
    commands: Vec<(String, usize, String)>,
    results: HashMap<String, bool>,
    reply: String,
}

fn prompt_text(v: &Value) -> String {
    match v.get("message").and_then(|m| m.get("content")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("text")).filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn finish(turn: Turn) -> (usize, Vec<File>, Vec<Command>, Evidence, String) {
    // An edit or command that was refused or failed to apply changed nothing.
    let applied: Vec<&(String, usize, String)> = turn.edits.iter().filter(|(id, ..)| turn.results.get(id) != Some(&true)).collect();
    let last_edit = applied.iter().map(|(_, at, _)| *at).max();
    let mut files: Vec<File> = Vec::new();
    for (_, _, path) in &applied {
        match files.iter_mut().find(|f| f.path == *path) {
            Some(f) => f.edits += 1,
            None => files.push(File { path: path.clone(), edits: 1 }),
        }
    }
    let all: Vec<Command> = turn
        .commands
        .iter()
        .map(|(id, at, text)| Command {
            command: clip(text.lines().next().unwrap_or(""), COMMAND_CAP),
            failed: turn.results.get(id).copied(),
            after_last_edit: last_edit.is_some_and(|edit| *at > edit),
            test: is_test(text),
            mixed: is_mixed(text),
        })
        .collect();
    let after: Vec<&Command> = all.iter().filter(|c| c.after_last_edit).collect();
    let evidence = if last_edit.is_none() {
        Evidence::NoEdits
    } else if after.is_empty() {
        Evidence::NothingRan
    } else {
        match after.iter().rev().find(|c| c.test && !c.mixed) {
            Some(c) if c.failed == Some(false) => Evidence::TestPassed,
            Some(c) if c.failed == Some(true) => Evidence::TestFailed,
            _ if after.iter().any(|c| c.test) => Evidence::TestUnclear,
            _ => Evidence::SomethingRan,
        }
    };
    let skip = all.len().saturating_sub(MAX_COMMANDS);
    (turn.tools, files, all.into_iter().skip(skip).collect(), evidence, turn.reply)
}

pub fn build(file: &Path) -> Result<Tree> {
    let reader = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(file).map_err(|e| anyhow!("cannot read the session: {e}"))?);
    let mut nodes: Vec<Node> = Vec::new();
    let mut turns: Vec<Turn> = Vec::new();
    // For every message: the prompt it belongs to.
    let mut owner: HashMap<String, Option<usize>> = HashMap::new();
    let mut newest: Option<usize> = None;
    for line in reader.lines() {
        let line = line?;
        if !line.contains("\"uuid\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let text = |key: &str| v.get(key).and_then(Value::as_str);
        let Some(uuid) = text("uuid") else { continue };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) || owner.contains_key(uuid) {
            continue;
        }
        // Across a compaction the chain is carried by the logical parent.
        let mut above = text("parentUuid").or_else(|| text("logicalParentUuid")).and_then(|p| owner.get(p).copied().flatten());
        // Some compactions record no usable link, yet the conversation goes on.
        if above.is_none() && text("subtype") == Some("compact_boundary") {
            above = newest;
        }
        let prompt = match toc::classify(&v) {
            Some((kind @ (EntryKind::Prompt | EntryKind::Command | EntryKind::Shell), label)) => Some((kind, label)),
            _ => None,
        };
        let mine = match prompt {
            Some((kind, label)) => {
                nodes.push(Node {
                    parent: above,
                    kind: match kind {
                        EntryKind::Command => "command",
                        EntryKind::Shell => "shell",
                        _ => "prompt",
                    },
                    text: clip(&prompt_text(&v), TEXT_CAP),
                    label,
                    reply: String::new(),
                    time: text("timestamp").unwrap_or("").to_string(),
                    tools: 0,
                    files: Vec::new(),
                    commands: Vec::new(),
                    evidence: Evidence::NoEdits,
                    current: false,
                });
                turns.push(Turn::default());
                Some(nodes.len() - 1)
            }
            None => above,
        };
        owner.insert(uuid.to_string(), mine);
        let Some(at) = mine else { continue };
        newest = Some(at);
        let turn = &mut turns[at];
        let blocks = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array);
        for block in blocks.into_iter().flatten() {
            turn.clock += 1;
            match block.get("type").and_then(Value::as_str) {
                Some("text") if text("type") == Some("assistant") => {
                    if let Some(said) = block.get("text").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                        turn.reply = clip(said, TEXT_CAP);
                    }
                }
                Some("tool_use") => {
                    turn.tools += 1;
                    let id = block.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                    if let Some(path) = toc::edited_file(block) {
                        turn.edits.push((id, turn.clock, path));
                    } else if matches!(block.get("name").and_then(Value::as_str), Some("Bash" | "PowerShell")) {
                        if let Some(command) = block.get("input").and_then(|i| i.get("command")).and_then(Value::as_str) {
                            turn.commands.push((id, turn.clock, command.to_string()));
                        }
                    }
                }
                Some("tool_result") => {
                    if let Some(id) = block.get("tool_use_id").and_then(Value::as_str) {
                        turn.results.insert(id.to_string(), block.get("is_error").and_then(Value::as_bool) == Some(true));
                    }
                }
                _ => {}
            }
        }
    }
    for (node, turn) in nodes.iter_mut().zip(turns) {
        (node.tools, node.files, node.commands, node.evidence, node.reply) = finish(turn);
    }
    let mut step = newest;
    while let Some(i) = step {
        nodes[i].current = true;
        step = nodes[i].parent;
    }
    let mut children = vec![0usize; nodes.len()];
    for n in &nodes {
        if let Some(p) = n.parent {
            children[p] += 1;
        }
    }
    let forks = children.iter().filter(|&&c| c > 1).count();
    Ok(Tree { nodes, forks })
}

/// The tree of `account`'s session `id`.
pub fn of_session(account: &str, id: &str) -> Result<Tree> {
    if crate::agent::of(account) != crate::agent::Agent::Claude {
        return Err(anyhow!("the prompt tree reads Claude Code sessions only"));
    }
    let file = crate::session::session_file_path(account, id).ok_or_else(|| anyhow!("that session has nothing saved yet"))?;
    build(&file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(uuid: &str, parent: Option<&str>, text: &str) -> Value {
        json!({"type":"user","uuid":uuid,"parentUuid":parent,"timestamp":"t","message":{"role":"user","content":text}})
    }
    fn call(uuid: &str, parent: &str, id: &str, name: &str, input: Value) -> Value {
        json!({"type":"assistant","uuid":uuid,"parentUuid":parent,"message":{"role":"assistant","content":[{"type":"tool_use","id":id,"name":name,"input":input}]}})
    }
    fn result(uuid: &str, parent: &str, id: &str, error: bool) -> Value {
        json!({"type":"user","uuid":uuid,"parentUuid":parent,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"is_error":error,"content":"x"}]}})
    }
    fn tree(lines: &[Value]) -> Tree {
        let file = std::env::temp_dir().join(format!("cockpit-tree-{}-{}.jsonl", std::process::id(), uuid::Uuid::new_v4().simple()));
        std::fs::write(&file, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let t = build(&file).unwrap();
        let _ = std::fs::remove_file(file);
        t
    }
    /// A prompt that edits a file and then runs `command`.
    fn edit_then(command: &str, failed: bool) -> Evidence {
        tree(&[
            user("u", None, "fix it"),
            call("a", "u", "e", "Edit", json!({"file_path":"a.rs"})),
            result("r", "a", "e", false),
            call("b", "r", "c", "Bash", json!({"command":command})),
            result("s", "b", "c", failed),
        ])
        .nodes[0]
            .evidence
    }

    #[test]
    fn a_taken_back_conversation_forks_and_the_newest_branch_is_current() {
        let t = tree(&[
            user("1", None, "start"),
            json!({"type":"assistant","uuid":"a1","parentUuid":"1","message":{"content":[{"type":"text","text":"ok"}]}}),
            user("2", Some("a1"), "first try"),
            user("3", Some("a1"), "second try"),
            json!({"type":"user","uuid":"n","parentUuid":"3","origin":{"kind":"task-notification"},"message":{"content":"<task-notification>x</task-notification>"}}),
            json!({"type":"system","uuid":"sys","parentUuid":null,"logicalParentUuid":"n"}),
            user("4", Some("sys"), "after compaction"),
        ]);
        let shape: Vec<(&str, Option<usize>, bool)> = t.nodes.iter().map(|n| (n.label.as_str(), n.parent, n.current)).collect();
        assert_eq!(shape, [("start", None, true), ("first try", Some(0), false), ("second try", Some(0), true), ("after compaction", Some(2), true)]);
        assert_eq!((t.forks, t.nodes[0].reply.as_str()), (1, "ok"));
    }

    #[test]
    fn evidence_says_only_what_was_recorded() {
        assert_eq!(edit_then("cargo test", false), Evidence::TestPassed);
        assert_eq!(edit_then("cd rust && cargo test --lib", false), Evidence::TestPassed);
        assert_eq!(edit_then("cargo test", true), Evidence::TestFailed);
        // The status could be grep's, or the later command's.
        assert_eq!(edit_then("cargo test 2>&1 | grep result", false), Evidence::TestUnclear);
        assert_eq!(edit_then("cargo test; echo done", false), Evidence::TestUnclear);
        assert_eq!(edit_then("git status", false), Evidence::SomethingRan);
        let before = tree(&[
            user("u", None, "x"),
            call("b", "u", "c", "Bash", json!({"command":"cargo test"})),
            result("s", "b", "c", false),
            call("a", "s", "e", "Write", json!({"file_path":"a.rs"})),
        ]);
        assert_eq!(before.nodes[0].evidence, Evidence::NothingRan);
        let refused = tree(&[user("u", None, "x"), call("a", "u", "e", "Edit", json!({"file_path":"a.rs"})), result("r", "a", "e", true)]);
        assert_eq!((refused.nodes[0].evidence, refused.nodes[0].files.len()), (Evidence::NoEdits, 0));
    }

    #[test]
    fn a_compaction_without_a_link_still_continues_the_conversation() {
        let t = tree(&[
            user("1", None, "before"),
            json!({"type":"system","subtype":"compact_boundary","uuid":"c","parentUuid":null}),
            user("2", Some("c"), "after"),
            json!({"type":"attachment","uuid":"x","parentUuid":null}),
            user("3", Some("x"), "unrelated"),
        ]);
        assert_eq!(t.nodes.iter().map(|n| n.parent).collect::<Vec<_>>(), [None, Some(0), None]);
    }

    #[test]
    fn sub_agents_and_unknown_parents_are_left_out_or_start_a_branch() {
        let t = tree(&[
            user("1", None, "main"),
            json!({"type":"user","uuid":"s","parentUuid":"1","isSidechain":true,"message":{"content":"sub task"}}),
            user("2", Some("gone"), "orphan"),
        ]);
        assert_eq!(t.nodes.len(), 2);
        assert_eq!(t.nodes[1].parent, None);
        assert!(!t.nodes[0].current && t.nodes[1].current);
    }
}
