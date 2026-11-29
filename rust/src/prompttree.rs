//! A session as a tree of prompts: what the user asked, where the
//! conversation was taken back and continued another way, and for each prompt
//! what the transcript records was changed and run. A session and the branches
//! tayson made from it (see `branch`) are read as one tree: they share the ids of
//! the messages they have in common.
//!
//! The "receipts" are only what was recorded. Edits made by shell commands or
//! by sub-agents are not seen, and a command that succeeded says nothing about
//! what it covered.

use crate::agent::Agent;
use crate::toc::{self, EntryKind};
use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};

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
    /// What the transcript calls this prompt; the same in every copy of it.
    pub id: String,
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

/// One session file of the family the tree was read from.
#[derive(Serialize, Debug)]
pub struct Member {
    pub id: String,
    /// The prompt its newest message belongs to: resuming it continues there.
    pub head: Option<usize>,
    /// The session the tree was asked for.
    pub opened: bool,
}

#[derive(Serialize, Debug)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// Prompts continued in more than one way.
    pub forks: usize,
    pub sessions: Vec<Member>,
    /// False when the files are of a kind whose tool calls are not read, so
    /// nothing can be said about edits and commands.
    pub records: bool,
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

impl Turn {
    fn tool(&mut self) {
        self.tools += 1;
        self.clock += 1;
    }
    fn edit(&mut self, id: &str, path: String) {
        self.tool();
        self.edits.push((id.to_string(), self.clock, path));
    }
    fn run(&mut self, id: &str, command: &str) {
        self.tool();
        self.commands.push((id.to_string(), self.clock, command.to_string()));
    }
    fn say(&mut self, said: Option<&str>) {
        if let Some(said) = said.filter(|s| !s.trim().is_empty()) {
            self.reply = clip(said, TEXT_CAP);
        }
    }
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

/// The lines of a session file as JSON; a line still being written is skipped.
fn json_lines(file: &Path, mut each: impl FnMut(Value)) -> Result<()> {
    let reader = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(file).map_err(|e| anyhow!("cannot read the session: {e}"))?);
    for line in reader.split(b'\n') {
        if let Ok(v) = serde_json::from_slice::<Value>(&line?) {
            each(v);
        }
    }
    Ok(())
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// Gathers prompts from one or more files. What a later file repeats from an
/// earlier one is not counted twice.
#[derive(Default)]
pub(crate) struct Builder {
    nodes: Vec<Node>,
    turns: Vec<Turn>,
    by_id: HashMap<String, usize>,
    /// For every message: the prompt it belongs to.
    pub(crate) owner: HashMap<String, Option<usize>>,
    unread_records: bool,
}

impl Builder {
    fn add(&mut self, id: &str, parent: Option<usize>, kind: &'static str, label: String, text: &str, time: &str) -> usize {
        self.by_id.insert(id.to_string(), self.nodes.len());
        self.nodes.push(Node {
            id: id.to_string(),
            parent,
            kind,
            text: clip(text, TEXT_CAP),
            label,
            reply: String::new(),
            time: time.to_string(),
            tools: 0,
            files: Vec::new(),
            commands: Vec::new(),
            evidence: Evidence::NoEdits,
            current: false,
        });
        self.turns.push(Turn::default());
        self.nodes.len() - 1
    }

    pub(crate) fn node(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    /// `at` and the prompts it continued from.
    pub(crate) fn path_to(&self, at: Option<usize>) -> Vec<usize> {
        std::iter::successors(at, |&i| self.nodes[i].parent).collect()
    }

    pub(crate) fn parent_of(&self, node: usize) -> Option<usize> {
        self.nodes[node].parent
    }

    pub(crate) fn label_of(&self, node: usize) -> &str {
        &self.nodes[node].label
    }

    /// Reads one file; returns the prompt its newest message belongs to.
    pub(crate) fn read(&mut self, agent: Agent, file: &Path) -> Result<Option<usize>> {
        match agent {
            Agent::Claude => self.claude(file),
            Agent::Codex => self.codex(file),
            Agent::Pi => self.pi(file),
        }
    }

    fn claude(&mut self, file: &Path) -> Result<Option<usize>> {
        let mut newest: Option<usize> = None;
        json_lines(file, |v| {
            let text = |key: &str| str_of(&v, key);
            let Some(uuid) = text("uuid") else { return };
            if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
                return;
            }
            if let Some(&seen) = self.owner.get(uuid) {
                newest = seen.or(newest);
                return;
            }
            // Across a compaction the chain is carried by the logical parent.
            let mut above = text("parentUuid").or_else(|| text("logicalParentUuid")).and_then(|p| self.owner.get(p).copied().flatten());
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
                    let kind = match kind {
                        EntryKind::Command => "command",
                        EntryKind::Shell => "shell",
                        _ => "prompt",
                    };
                    Some(self.add(uuid, above, kind, label, &prompt_text(&v), text("timestamp").unwrap_or("")))
                }
                None => above,
            };
            self.owner.insert(uuid.to_string(), mine);
            let Some(at) = mine else { return };
            newest = Some(at);
            let turn = &mut self.turns[at];
            let blocks = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array);
            for block in blocks.into_iter().flatten() {
                match str_of(block, "type") {
                    Some("text") if text("type") == Some("assistant") => turn.say(str_of(block, "text")),
                    Some("tool_use") => {
                        let id = str_of(block, "id").unwrap_or("");
                        let command = block.get("input").and_then(|i| str_of(i, "command"));
                        match (toc::edited_file(block), str_of(block, "name"), command) {
                            (Some(path), ..) => turn.edit(id, path),
                            (None, Some("Bash" | "PowerShell"), Some(command)) => turn.run(id, command),
                            _ => turn.tool(),
                        }
                    }
                    Some("tool_result") => {
                        if let Some(id) = str_of(block, "tool_use_id") {
                            turn.results.insert(id.to_string(), block.get("is_error").and_then(Value::as_bool) == Some(true));
                        }
                    }
                    _ => {}
                }
            }
        })?;
        Ok(newest)
    }

    /// Pi keeps a tree itself: every entry names the one it followed.
    fn pi(&mut self, file: &Path) -> Result<Option<usize>> {
        let mut newest = None;
        json_lines(file, |v| {
            if str_of(&v, "type") == Some("session") {
                return;
            }
            let Some(id) = str_of(&v, "id") else { return };
            if let Some(&seen) = self.owner.get(id) {
                newest = seen.or(newest);
                return;
            }
            let above = str_of(&v, "parentId").and_then(|p| self.owner.get(p).copied().flatten());
            let message = v.get("message").filter(|_| str_of(&v, "type") == Some("message"));
            let role = message.and_then(|m| str_of(m, "role"));
            let content = message.and_then(|m| m.get("content"));
            let mine = match role {
                Some("user") => {
                    let said = content.map(text_of).unwrap_or_default();
                    Some(self.add(id, above, "prompt", one_line(&said), &said, str_of(&v, "timestamp").unwrap_or("")))
                }
                _ => above,
            };
            self.owner.insert(id.to_string(), mine);
            let Some(at) = mine else { return };
            newest = Some(at);
            let turn = &mut self.turns[at];
            match (role, message) {
                (Some("assistant"), _) => {
                    for block in content.and_then(Value::as_array).into_iter().flatten() {
                        match str_of(block, "type") {
                            Some("text") => turn.say(str_of(block, "text")),
                            Some("toolCall") => {
                                let call = str_of(block, "id").unwrap_or("");
                                let arg = |key: &str| block.get("arguments").and_then(|a| str_of(a, key));
                                match (str_of(block, "name"), arg("path"), arg("command")) {
                                    (Some("edit" | "write"), Some(path), _) => turn.edit(call, path.to_string()),
                                    (Some("bash"), _, Some(command)) => turn.run(call, command),
                                    _ => turn.tool(),
                                }
                            }
                            _ => {}
                        }
                    }
                }
                (Some("toolResult"), Some(m)) => {
                    if let Some(call) = str_of(m, "toolCallId") {
                        turn.results.insert(call.to_string(), m.get("isError").and_then(Value::as_bool) == Some(true));
                    }
                }
                _ => {}
            }
        })?;
        Ok(newest)
    }

    /// Codex writes one line of history; it forks only where turns were rolled
    /// back, or where a branch was made into another file.
    fn codex(&mut self, file: &Path) -> Result<Option<usize>> {
        let mut leaf: Option<usize> = None;
        // True while reading a prompt an earlier file already gave.
        let mut repeated = false;
        let (mut items, mut old_style) = (false, Vec::new());
        json_lines(file, |v| {
            let Some(p) = v.get("payload").filter(|_| str_of(&v, "type") == Some("event_msg")) else { return };
            let time = str_of(&v, "timestamp").unwrap_or("");
            match str_of(p, "type") {
                Some("thread_rolled_back") => {
                    for _ in 0..p.get("num_turns").and_then(Value::as_u64).unwrap_or(0) {
                        leaf = leaf.and_then(|i| self.nodes[i].parent);
                    }
                }
                Some("user_message" | "agent_message") => old_style.push(v.clone()),
                Some("item_completed") => {
                    items = true;
                    let Some(item) = p.get("item") else { return };
                    let item_id = str_of(item, "id").unwrap_or("");
                    let kind = str_of(item, "type");
                    if kind == Some("UserMessage") {
                        let id = codex_node_id(p, item);
                        repeated = self.by_id.contains_key(&id);
                        let said = item.get("content").map(text_of).unwrap_or_default();
                        leaf = Some(match self.node(&id) {
                            Some(seen) => seen,
                            None => self.add(&id, leaf, "prompt", one_line(&said), &said, time),
                        });
                        return;
                    }
                    let Some(at) = leaf.filter(|_| !repeated) else { return };
                    let turn = &mut self.turns[at];
                    match kind {
                        Some("AgentMessage") => turn.say(item.get("content").map(text_of).as_deref()),
                        Some("CommandExecution") => {
                            turn.run(item_id, &codex_command(item));
                            let status = str_of(item, "status");
                            let failed = item.get("exit_code").and_then(Value::as_i64).map(|code| code != 0).or((status == Some("failed")).then_some(true));
                            if let Some(failed) = failed {
                                turn.results.insert(item_id.to_string(), failed);
                            }
                        }
                        Some("FileChange") if str_of(item, "status") == Some("completed") => {
                            let paths = item.get("changes").and_then(Value::as_object);
                            for path in paths.into_iter().flat_map(|m| m.keys()) {
                                turn.edit(item_id, path.clone());
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        })?;
        // Earlier versions recorded what was said as events of their own.
        if !items && !old_style.is_empty() {
            self.unread_records = true;
            for v in old_style {
                let Some(p) = v.get("payload") else { continue };
                let said = str_of(p, "message").unwrap_or("");
                if str_of(p, "type") == Some("user_message") {
                    let time = str_of(&v, "timestamp").unwrap_or("");
                    let id = format!("{time}/{}", said.len());
                    leaf = Some(match self.node(&id) {
                        Some(seen) => seen,
                        None => self.add(&id, leaf, "prompt", one_line(said), said, time),
                    });
                } else if let Some(at) = leaf {
                    self.turns[at].say(Some(said));
                }
            }
        }
        Ok(leaf)
    }

    fn finish(mut self, sessions: Vec<Member>) -> Tree {
        for (node, turn) in self.nodes.iter_mut().zip(std::mem::take(&mut self.turns)) {
            (node.tools, node.files, node.commands, node.evidence, node.reply) = finish(turn);
        }
        for i in self.path_to(sessions.iter().find(|m| m.opened).and_then(|m| m.head)) {
            self.nodes[i].current = true;
        }
        let mut children = vec![0usize; self.nodes.len()];
        for n in &self.nodes {
            if let Some(p) = n.parent {
                children[p] += 1;
            }
        }
        let forks = children.iter().filter(|&&c| c > 1).count();
        Tree { nodes: self.nodes, forks, sessions, records: !self.unread_records }
    }
}

/// A Codex prompt's id: its turn, and the item within it.
pub(crate) fn codex_node_id(payload: &Value, item: &Value) -> String {
    format!("{}/{}", str_of(payload, "turn_id").unwrap_or(""), str_of(item, "id").unwrap_or(""))
}

/// The script of a Codex command, recorded as `[shell, flag, script]`.
fn codex_command(item: &Value) -> String {
    match item.get("command") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => {
            let parts: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
            match parts.as_slice() {
                [_, flag, script] if matches!(flag.to_lowercase().as_str(), "-command" | "-c" | "-lc" | "/c") => (*script).to_string(),
                _ => parts.join(" "),
            }
        }
        _ => String::new(),
    }
}

/// The text of a message's content: a string, or parts with text in them.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| str_of(p, "text")).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        "[no text]".to_string()
    } else {
        line.chars().take(200).collect()
    }
}

/// The tree of `files`, parents before their branches. `opened` is the one
/// asked for.
pub fn build_family(agent: Agent, files: &[(String, PathBuf)], opened: &str) -> Result<Tree> {
    let mut builder = Builder::default();
    let mut members = Vec::new();
    for (id, file) in files {
        let head = builder.read(agent, file)?;
        members.push(Member { id: id.clone(), head, opened: id == opened });
    }
    Ok(builder.finish(members))
}

/// The tree of `account`'s session `id` and its branches.
pub fn of_session(account: &str, id: &str) -> Result<Tree> {
    let agent = crate::agent::of(account);
    build_family(agent, &crate::branch::family_of(account, id)?, id)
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
    fn tree_of(agent: Agent, lines: &[Value]) -> Tree {
        let file = std::env::temp_dir().join(format!("cockpit-tree-{}-{}.jsonl", std::process::id(), uuid::Uuid::new_v4().simple()));
        std::fs::write(&file, lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let t = build_family(agent, &[("s".to_string(), file.clone())], "s").unwrap();
        let _ = std::fs::remove_file(file);
        t
    }
    fn tree(lines: &[Value]) -> Tree {
        tree_of(Agent::Claude, lines)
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
    fn codex_turns_commands_changes_and_rollbacks_are_read() {
        let event = |p: Value| json!({"type":"event_msg","timestamp":"t","payload":p});
        let item = |turn: &str, item: Value| event(json!({"type":"item_completed","turn_id":turn,"item":item}));
        let asked = |turn: &str, text: &str| item(turn, json!({"type":"UserMessage","id":"u","content":[{"type":"text","text":text}]}));
        let t = tree_of(Agent::Codex, &[
            asked("1", "start"),
            item("1", json!({"type":"FileChange","id":"f","status":"completed","changes":{"a.rs":{"type":"update"}}})),
            item("1", json!({"type":"CommandExecution","id":"c","status":"completed","exit_code":0,"command":["pwsh.exe","-Command","cargo test"]})),
            item("1", json!({"type":"AgentMessage","id":"m","content":[{"type":"Text","text":"ok"}]})),
            asked("2", "wrong way"),
            item("2", json!({"type":"FileChange","id":"f2","status":"declined","changes":{"b.rs":{}}})),
            event(json!({"type":"thread_rolled_back","num_turns":1})),
            asked("3", "right way"),
            item("3", json!({"type":"FileChange","id":"f3","status":"completed","changes":{"c.rs":{}}})),
            item("3", json!({"type":"CommandExecution","id":"c3","status":"failed","exit_code":1,"command":["bash","-lc","npm test"]})),
        ]);
        assert_eq!(t.nodes.iter().map(|n| n.parent).collect::<Vec<_>>(), [None, Some(0), Some(0)]);
        assert_eq!(t.nodes.iter().map(|n| n.evidence).collect::<Vec<_>>(), [Evidence::TestPassed, Evidence::NoEdits, Evidence::TestFailed]);
        assert_eq!((t.nodes[0].commands[0].command.as_str(), t.nodes[0].reply.as_str(), t.records), ("cargo test", "ok", true));
        let old = tree_of(Agent::Codex, &[event(json!({"type":"user_message","message":"hi"})), event(json!({"type":"agent_message","message":"yo"}))]);
        assert_eq!((old.nodes.len(), old.nodes[0].reply.as_str(), old.records), (1, "yo", false));
    }

    #[test]
    fn pi_entries_form_a_tree() {
        let message = |id: &str, parent: &str, m: Value| json!({"type":"message","id":id,"parentId":parent,"message":m});
        let t = tree_of(Agent::Pi, &[
            json!({"type":"session","id":"whole","cwd":"C:/p"}),
            message("1", "", json!({"role":"user","content":"start"})),
            message("2", "1", json!({"role":"assistant","content":[{"type":"toolCall","id":"e","name":"edit","arguments":{"path":"a.rs"}},{"type":"toolCall","id":"c","name":"bash","arguments":{"command":"pytest"}}]})),
            message("3", "2", json!({"role":"toolResult","toolCallId":"c","isError":false})),
            message("4", "3", json!({"role":"user","content":[{"type":"text","text":"one way"}]})),
            message("5", "3", json!({"role":"user","content":"another"})),
        ]);
        assert_eq!(t.nodes.iter().map(|n| (n.parent, n.current)).collect::<Vec<_>>(), [(None, true), (Some(0), false), (Some(0), true)]);
        assert_eq!(t.nodes[0].evidence, Evidence::TestPassed);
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
