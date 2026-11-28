//! Processes written as diagrams: Markdown pages in `docs/architecture/flows/`
//! with Mermaid state or sequence diagrams, whose steps can name the code they
//! describe.
//!
//! ```text
//! stateDiagram-v2
//!     %% code: rust/src/handoff.rs#copy_between
//!     checking --> refused : the session is there
//! ```
//!
//! A `%% code:` line links the step below it; Mermaid takes it for a comment,
//! so GitHub shows the diagram unchanged. Such a diagram is written by a person
//! or drafted by an agent: cpit cannot tell whether it is right. What it can
//! tell is whether a person marked it reviewed, and whether the linked code or
//! the diagram has changed since. That record is a comment in the page, so it
//! shows in git like any other change.

use crate::repomap;
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FOLDER: &str = "docs/architecture/flows";
const RECORD: &str = "<!-- cockpit:flow-reviewed ";
const MAX_BYTES: u64 = 300_000;
const MAX_LINKS: usize = 80;

// ---------------------------------------------------------------- diagrams

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    State,
    Sequence,
}

/// One line of a diagram that says something happens: a transition, or a
/// message.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Step {
    pub from: String,
    pub to: String,
    pub text: String,
    /// A message drawn dashed, as replies are.
    pub dashed: bool,
    /// The code it names, as written (`path` or `path#item`).
    pub code: Vec<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Row {
    Step {
        step: usize,
    },
    /// The start of a framed part (`alt`, `opt`, `loop`…), the start of its
    /// next branch, or its end.
    Frame {
        word: String,
        text: String,
    },
    Note {
        over: Vec<String>,
        text: String,
    },
}

#[derive(Serialize, Debug, Default)]
pub struct Box_ {
    pub id: String,
    pub label: String,
    /// For a state inside another: which.
    pub group: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Diagram {
    pub kind: Kind,
    /// States, or the participants in the order they appear.
    pub boxes: Vec<Box_>,
    pub steps: Vec<Step>,
    /// Sequences: what happens, in order.
    pub rows: Vec<Row>,
    /// Lines this reader does not draw. GitHub may.
    pub unread: Vec<String>,
}

fn add_box(boxes: &mut Vec<Box_>, id: &str, group: Option<&str>) {
    if !boxes.iter().any(|b| b.id == id) {
        boxes.push(Box_ { id: id.to_string(), label: id.to_string(), group: group.map(str::to_string) });
    }
}

fn code_of(line: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix("%%")?.trim_start().strip_prefix("code:")?;
    Some(rest.split([',', ' ']).filter(|s| !s.is_empty()).map(str::to_string).collect())
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// Reads the part of Mermaid these two kinds of diagram mostly use. None if it
/// is another kind of diagram.
pub fn read_diagram(source: &str) -> Option<(Diagram, Vec<String>)> {
    let mut lines = source.lines().map(str::trim);
    let mut loose: Vec<String> = Vec::new();
    // Comments may come before the word that says what kind it is.
    let head = loop {
        let line = lines.next()?;
        if let Some(code) = code_of(line) {
            loose.extend(code);
        } else if !line.is_empty() && !line.starts_with("%%") {
            break line;
        }
    };
    let kind = match head {
        "stateDiagram-v2" | "stateDiagram" => Kind::State,
        "sequenceDiagram" => Kind::Sequence,
        _ => return None,
    };
    let mut d = Diagram { kind, boxes: Vec::new(), steps: Vec::new(), rows: Vec::new(), unread: Vec::new() };
    let mut waiting: Vec<String> = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some(code) = code_of(line) {
            waiting.extend(code);
            continue;
        }
        if line.starts_with("%%") {
            continue;
        }
        let read = match kind {
            Kind::State => state_line(&mut d, &mut groups, &mut waiting, line),
            Kind::Sequence => sequence_line(&mut d, &mut waiting, line),
        };
        if !read {
            d.unread.push(line.to_string());
        }
    }
    // Links with no step under them speak for the whole diagram.
    loose.append(&mut waiting);
    Some((d, loose))
}

fn state_line(d: &mut Diagram, groups: &mut Vec<String>, waiting: &mut Vec<String>, line: &str) -> bool {
    let group = groups.last().cloned();
    if line == "}" {
        return groups.pop().is_some();
    }
    if line.starts_with("direction ") {
        return true;
    }
    if let Some(rest) = line.strip_prefix("state ") {
        if let Some(name) = rest.strip_suffix('{').map(str::trim).filter(|n| plain_name(n)) {
            groups.push(name.to_string());
            return true;
        }
        // state "Words" as id
        if let Some((words, id)) = rest.strip_prefix('"').and_then(|r| r.split_once("\" as ")).filter(|(_, id)| plain_name(id.trim())) {
            add_box(&mut d.boxes, id.trim(), group.as_deref());
            if let Some(b) = d.boxes.iter_mut().find(|b| b.id == id.trim()) {
                b.label = words.to_string();
            }
            return true;
        }
        return false;
    }
    let Some((from, rest)) = line.split_once("-->") else { return false };
    let (to, text) = rest.split_once(':').map_or((rest, ""), |(to, text)| (to, text));
    // `[*]` is where a diagram, or a state within it, starts or ends.
    let mut end = |name: &str, starting: bool| -> Option<String> {
        let name = name.trim();
        if name == "[*]" {
            let id = format!("{}:{}", if starting { "start" } else { "end" }, group.as_deref().unwrap_or(""));
            add_box(&mut d.boxes, &id, group.as_deref());
            return Some(id);
        }
        plain_name(name).then(|| {
            // A group's own name is the group, not another state.
            if !groups.iter().any(|g| g == name) {
                add_box(&mut d.boxes, name, group.as_deref());
            }
            name.to_string()
        })
    };
    let (Some(from), Some(to)) = (end(from, true), end(to, false)) else { return false };
    d.steps.push(Step { from, to, text: text.trim().to_string(), dashed: false, code: std::mem::take(waiting) });
    true
}

/// The arrows of a sequence diagram, the longest first so none is cut short.
const ARROWS: [&str; 8] = ["-->>", "->>", "--x", "--)", "-->", "-x", "-)", "->"];

fn sequence_line(d: &mut Diagram, waiting: &mut Vec<String>, line: &str) -> bool {
    let (word, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(w, r)| (w, r.trim()));
    match word {
        "autonumber" | "activate" | "deactivate" => return true,
        "participant" | "actor" => {
            let (id, label) = rest.split_once(" as ").unwrap_or((rest, rest));
            if !plain_name(id.trim()) {
                return false;
            }
            add_box(&mut d.boxes, id.trim(), None);
            if let Some(b) = d.boxes.iter_mut().find(|b| b.id == id.trim()) {
                b.label = label.trim().to_string();
            }
            return true;
        }
        "alt" | "opt" | "loop" | "par" | "critical" | "break" | "else" | "and" | "option" | "end" => {
            d.rows.push(Row::Frame { word: word.to_string(), text: rest.to_string() });
            return true;
        }
        _ => {}
    }
    if word.eq_ignore_ascii_case("note") {
        let Some((place, text)) = rest.split_once(':') else { return false };
        let names = ["over ", "left of ", "right of "].iter().find_map(|p| place.strip_prefix(p));
        let Some(names) = names else { return false };
        let over: Vec<String> = names.split(',').map(|n| n.trim().to_string()).filter(|n| plain_name(n)).collect();
        over.iter().for_each(|n| add_box(&mut d.boxes, n, None));
        d.rows.push(Row::Note { over, text: text.trim().to_string() });
        return true;
    }
    let Some((message, text)) = line.split_once(':') else { return false };
    // The first arrow in the line, taking the longest that starts there.
    let found = ARROWS.iter().filter_map(|a| message.find(a).map(|at| (at, *a))).min_by_key(|(at, a)| (*at, usize::MAX - a.len()));
    let Some((at, arrow)) = found else { return false };
    let from = message[..at].trim();
    let to = message[at + arrow.len()..].trim().trim_start_matches(['+', '-']);
    if !plain_name(from) || !plain_name(to) {
        return false;
    }
    add_box(&mut d.boxes, from, None);
    add_box(&mut d.boxes, to, None);
    d.rows.push(Row::Step { step: d.steps.len() });
    d.steps.push(Step { from: from.to_string(), to: to.to_string(), text: text.trim().to_string(), dashed: arrow.starts_with("--"), code: std::mem::take(waiting) });
    true
}

/// The bodies of the page's ```mermaid blocks. Err when one is not closed.
fn mermaid_blocks(text: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in text.lines() {
        match &mut open {
            None if line.trim() == "```mermaid" => open = Some(Vec::new()),
            Some(body) if line.trim() == "```" => {
                out.push(body.join("\n"));
                open = None;
            }
            Some(body) => body.push(line),
            None => {}
        }
    }
    if open.is_some() {
        bail!("a ```mermaid block is not closed");
    }
    Ok(out)
}

// ---------------------------------------------------------------- pages

#[derive(Serialize, serde::Deserialize, Debug, Default)]
struct Record {
    /// A hash of the diagrams as they were reviewed.
    diagrams: String,
    /// Each link to what the code amounted to.
    code: BTreeMap<String, String>,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// No one has marked it reviewed.
    Draft,
    Reviewed,
    CodeChanged,
    DiagramChanged,
    /// A link leads nowhere, or the page cannot be read.
    Broken,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    Reviewed,
    Changed,
    /// Not reviewed yet.
    New,
    Missing,
}

#[derive(Serialize, Debug)]
pub struct Link {
    pub name: String,
    pub path: String,
    pub state: LinkState,
    /// What the code amounts to now, handed back when marking reviewed.
    pub now: Option<String>,
    /// Where it is, and its first lines.
    pub line: usize,
    pub excerpt: String,
    pub why: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Flow {
    /// The file's name without `.md`.
    pub name: String,
    pub path: String,
    pub title: String,
    pub text: String,
    /// Changes when the page does, to save over only what was read.
    pub version: String,
    pub diagrams: Vec<Diagram>,
    pub diagram_hash: String,
    pub links: Vec<Link>,
    /// Steps that name no code: nothing will flag them.
    pub unlinked_steps: usize,
    /// Models of the process, to check with Quint (see `models`).
    pub models: Vec<crate::models::ModelRef>,
    /// Lines meant to name a model that could not be read.
    pub model_problems: Vec<String>,
    pub status: Status,
    pub why: Vec<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn plain_flow_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 60 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn folder_of(root: &Path) -> Result<PathBuf> {
    let mut at = root.to_path_buf();
    for part in FOLDER.split('/') {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| !m.is_dir()) {
            bail!("{} is not a plain folder", at.display());
        }
    }
    Ok(at)
}

fn file_of(root: &Path, name: &str) -> Result<PathBuf> {
    if !plain_flow_name(name) {
        bail!("a process is named with up to 60 lowercase letters, digits and dashes");
    }
    let file = folder_of(root)?.join(format!("{name}.md"));
    if std::fs::symlink_metadata(&file).is_ok_and(|m| !m.is_file()) {
        bail!("{} is not a plain file", file.display());
    }
    Ok(file)
}

fn read_page(file: &Path) -> Result<String> {
    if std::fs::metadata(file)?.len() > MAX_BYTES {
        bail!("the page is too large");
    }
    Ok(std::fs::read_to_string(file)?)
}

fn record_of(text: &str) -> Option<Record> {
    let line = text.lines().rev().find_map(|l| l.trim().strip_prefix(RECORD))?;
    serde_json::from_str(line.strip_suffix("-->")?.trim()).ok()
}

/// A link's path and item, if the path stays in the repository.
fn split_link(link: &str) -> Option<(&str, Option<&str>)> {
    let (path, item) = link.split_once('#').map_or((link, None), |(p, i)| (p, Some(i)));
    let safe = !path.is_empty() && !path.contains(['\\', ':']) && !path.starts_with('/') && path.split('/').all(|p| !p.is_empty() && p != "." && p != "..");
    safe.then_some((path, item))
}

fn look(root: &Path, name: &str, reviewed: Option<&Record>) -> Link {
    let mut link = Link { name: name.to_string(), path: String::new(), state: LinkState::Missing, now: None, line: 0, excerpt: String::new(), why: None };
    let Some((path, item)) = split_link(name) else {
        link.why = Some("not a path inside the repository".to_string());
        return link;
    };
    link.path = path.to_string();
    match repomap::fingerprint(root, path, item) {
        Err(e) => link.why = Some(e.to_string()),
        Ok(None) => link.why = Some("not found".to_string()),
        Ok(Some(now)) => {
            link.state = match reviewed.and_then(|r| r.code.get(name)) {
                None => LinkState::New,
                Some(before) if *before == now => LinkState::Reviewed,
                Some(_) => LinkState::Changed,
            };
            link.now = Some(now);
            if let Ok(Some((line, text))) = repomap::excerpt(root, path, item) {
                (link.line, link.excerpt) = (line, text);
            }
        }
    }
    link
}

fn describe(root: &Path, name: &str, text: String) -> Flow {
    let version = hex(&Sha1::digest(text.as_bytes()));
    let unix = text.replace("\r\n", "\n");
    let title = unix.lines().find_map(|l| l.strip_prefix("# ")).unwrap_or(name).trim().to_string();
    let mut flow = Flow {
        name: name.to_string(),
        path: format!("{FOLDER}/{name}.md"),
        title,
        text: unix.clone(),
        version,
        diagrams: Vec::new(),
        diagram_hash: String::new(),
        links: Vec::new(),
        unlinked_steps: 0,
        models: Vec::new(),
        model_problems: Vec::new(),
        status: Status::Broken,
        why: Vec::new(),
    };
    (flow.models, flow.model_problems) = crate::models::refs_in(&unix);
    let blocks = match mermaid_blocks(&unix) {
        Ok(blocks) => blocks,
        Err(e) => {
            flow.why.push(e.to_string());
            return flow;
        }
    };
    let mut hash = Sha1::new();
    let mut names: Vec<String> = Vec::new();
    for block in &blocks {
        hash.update(block.as_bytes());
        hash.update([0]);
        let Some((diagram, loose)) = read_diagram(block) else { continue };
        flow.unlinked_steps += diagram.steps.iter().filter(|s| s.code.is_empty()).count();
        names.extend(loose);
        names.extend(diagram.steps.iter().flat_map(|s| s.code.clone()));
        flow.diagrams.push(diagram);
    }
    flow.diagram_hash = hex(&hash.finalize());
    if flow.diagrams.is_empty() {
        flow.why.push("there is no state or sequence diagram in it".to_string());
        return flow;
    }
    names.sort();
    names.dedup();
    if names.len() > MAX_LINKS {
        flow.why.push(format!("more than {MAX_LINKS} links"));
        return flow;
    }
    let record = record_of(&unix);
    flow.links = names.iter().map(|n| look(root, n, record.as_ref())).collect();
    let broken: Vec<String> = flow.links.iter().filter(|l| l.state == LinkState::Missing).map(|l| format!("{}: {}", l.name, l.why.clone().unwrap_or_default())).collect();
    flow.status = if !broken.is_empty() {
        flow.why = broken;
        Status::Broken
    } else {
        match &record {
            None => Status::Draft,
            Some(r) => {
                // A link taken away counts as a change to the diagram, which
                // holds the links.
                let changed: Vec<String> = flow.links.iter().filter(|l| l.state != LinkState::Reviewed).map(|l| l.name.clone()).collect();
                if r.diagrams != flow.diagram_hash {
                    flow.why.push("the diagram was edited after it was reviewed".to_string());
                    Status::DiagramChanged
                } else if !changed.is_empty() {
                    flow.why = changed;
                    Status::CodeChanged
                } else {
                    Status::Reviewed
                }
            }
        }
    };
    flow
}

fn names_in(root: &Path) -> Result<Vec<String>> {
    let folder = folder_of(root)?;
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".md").map(str::to_string))
        .filter(|n| plain_flow_name(n))
        .collect();
    names.sort();
    Ok(names)
}

/// The names and titles of the process pages, for the index of the docs.
pub fn titles(root: &Path) -> Vec<(String, String)> {
    names_in(root)
        .unwrap_or_default()
        .into_iter()
        .map(|name| {
            let title = file_of(root, &name).and_then(|f| read_page(&f)).ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("# ").map(|s| s.trim().to_string())));
            let title = title.unwrap_or_else(|| name.clone());
            (name, title)
        })
        .collect()
}

pub fn list(root: &Path) -> Result<Vec<Flow>> {
    names_in(root)?
        .into_iter()
        .map(|name| {
            let file = file_of(root, &name)?;
            Ok(match read_page(&file) {
                Ok(text) => describe(root, &name, text),
                Err(e) => {
                    let mut flow = describe(root, &name, String::new());
                    flow.why = vec![e.to_string()];
                    flow
                }
            })
        })
        .collect()
}

pub fn get(root: &Path, name: &str) -> Result<Flow> {
    Ok(describe(root, name, read_page(&file_of(root, name)?)?))
}

/// Writes a page whole, unless it is no longer what was read as `version`
/// (None: it must not exist yet). Line endings stay as the file had them.
fn write_page(file: &Path, text: &str, version: Option<&str>) -> Result<()> {
    if text.len() as u64 > MAX_BYTES {
        bail!("the page is too large");
    }
    let old = std::fs::read_to_string(file).ok();
    if old.as_ref().map(|t| hex(&Sha1::digest(t.as_bytes()))).as_deref() != version {
        bail!("the page changed on disk since you opened it, so it was not overwritten");
    }
    let unix = text.replace("\r\n", "\n");
    let body = if old.is_some_and(|t| t.contains("\r\n")) { unix.replace('\n', "\r\n") } else { unix };
    let folder = file.parent().ok_or_else(|| anyhow!("no folder"))?;
    std::fs::create_dir_all(folder)?;
    let partial = folder.join(format!(".cockpit-{}", uuid::Uuid::new_v4().simple()));
    std::fs::write(&partial, body)?;
    if let Err(e) = std::fs::rename(&partial, file) {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    Ok(())
}

pub fn save(root: &Path, name: &str, text: &str, version: &str) -> Result<()> {
    write_page(&file_of(root, name)?, text, Some(version))
}

/// Says a person checked the diagrams against the linked code. `diagram_hash`
/// and `seen` are what they were shown: nothing that changed since is accepted.
pub fn mark_reviewed(root: &Path, name: &str, diagram_hash: &str, seen: &BTreeMap<String, Option<String>>) -> Result<()> {
    let flow = get(root, name)?;
    if flow.status == Status::Broken {
        bail!("fix the page first: {}", flow.why.join("; "));
    }
    let now: BTreeMap<String, Option<String>> = flow.links.iter().map(|l| (l.name.clone(), l.now.clone())).collect();
    if flow.diagram_hash != diagram_hash || &now != seen {
        bail!("the diagram or its code changed since you looked, so it was not marked reviewed; look again");
    }
    let record = Record { diagrams: flow.diagram_hash.clone(), code: now.into_iter().filter_map(|(k, v)| Some((k, v?))).collect() };
    let mut lines: Vec<&str> = flow.text.lines().filter(|l| !l.trim().starts_with(RECORD)).collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    // `--` cannot appear inside an HTML comment, nor can it in these values.
    let text = format!("{}\n\n{RECORD}{} -->\n", lines.join("\n"), serde_json::to_string(&record)?);
    write_page(&file_of(root, name)?, &text, Some(&flow.version))
}

/// Starts a process page with an example to replace. Returns its path.
pub fn create(root: &Path, name: &str, kind: Kind) -> Result<String> {
    let file = file_of(root, name)?;
    if file.exists() {
        bail!("there is a process called `{name}` already");
    }
    let words = name.split('-').collect::<Vec<_>>().join(" ");
    let mut title = words.clone();
    if let Some(first) = title.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    let example = match kind {
        Kind::State => "stateDiagram-v2\n    [*] --> waiting\n    %% code: path/to/file.rs#function\n    waiting --> done : what makes it move\n    done --> [*]",
        Kind::Sequence => "sequenceDiagram\n    participant a as First part\n    participant b as Second part\n    %% code: path/to/file.rs#function\n    a->>b: what is asked\n    b-->>a: what comes back",
    };
    let text = format!("# {title}\n\n_What this process is for._\n\n```mermaid\n{example}\n```\n\nA `%% code:` line above a step names the code it describes.\n");
    write_page(&file, &text, None)?;
    Ok(format!("{FOLDER}/{name}.md"))
}

/// What to ask an agent for, to draft or bring up to date the page `name`.
/// Sending it is up to the person, and uses their tokens.
pub fn agent_prompt(flow: &Flow) -> String {
    let trouble = if flow.why.is_empty() { String::new() } else { format!(" Cockpit says: {}.", flow.why.join("; ")) };
    format!(
        "Update the process diagrams in {} so they describe what the code does now.{trouble}\n\n\
         Rules for the page:\n\
         - Keep it Markdown with ```mermaid blocks of type stateDiagram-v2 or sequenceDiagram, about 15 boxes at most.\n\
         - Above each transition or message, add a line `%% code: path/from/repo/root.rs#item` naming the code that does it \
         (item is a function, type or Type::method; leave `#item` out for other languages). If no single place in the code does a step, leave the line out; do not guess.\n\
         - Describe what the code does, including failure paths, not what it should do. If something looks wrong, say so to me instead of drawing it as intended.\n\
         - Keep any text a person wrote. Do not add or change the `cockpit:flow-reviewed` comment: only a person marks a page reviewed.",
        flow.path
    )
}

#[cfg(test)]
#[path = "flows_tests.rs"]
mod tests;
