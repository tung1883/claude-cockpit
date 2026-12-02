//! Rules about how the software should behave, in the repository's
//! `.umbr/rules.json`: what a person says must hold, the code it is about,
//! and optionally a command that tests it.
//!
//! Two things are tracked, without AI. Whether the linked code changed since a
//! person last reviewed the rule against it. And what running the test showed,
//! with exactly which code it ran on. Neither says a rule holds: a passing test
//! covers what it checks and no more.
//!
//! The rules file comes with the repository, so a test command in it is not
//! trusted: it runs only after being approved, word for word, on this
//! computer. Approvals and results are kept in umbr's data folder, not in the
//! repository.

use crate::repomap;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub const RULES_FILE: &str = ".umbr/rules.json";
const MAX_LINKS: usize = 30;
const MAX_TEXT: usize = 600;
const MAX_COMMAND: usize = 1000;
const OUTPUT_KEPT: usize = 200_000;
const OUTPUT_LINES: usize = 200;
const HISTORY: usize = 10;
pub const TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Link {
    /// A file in the repository, with `/`.
    pub path: String,
    /// In Rust, one item of it: `function`, `Type` or `Type::method`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// What the code amounted to when a person last reviewed the rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<String>,
}

impl Link {
    pub fn name(&self) -> String {
        self.item.as_ref().map_or_else(|| self.path.clone(), |item| format!("{}#{item}", self.path))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Rule {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<String>,
    /// Anything else written in the file is kept.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Default)]
struct RulesFile {
    #[serde(default = "one")]
    version: u32,
    #[serde(default)]
    rules: Vec<Rule>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn one() -> u32 {
    1
}

// ---------------------------------------------------------------- the file

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 60 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A path that stays inside the repository.
fn inside(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\\', ':', '\0']) && !path.starts_with('/') && path.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

fn check(rule: &Rule) -> Result<()> {
    if !plain_id(&rule.id) {
        bail!("a rule's id is up to 60 lowercase letters, digits and dashes");
    }
    if rule.text.trim().is_empty() || rule.text.chars().count() > MAX_TEXT {
        bail!("say what must hold, in up to {MAX_TEXT} characters");
    }
    if rule.links.len() > MAX_LINKS {
        bail!("a rule links to at most {MAX_LINKS} places");
    }
    for link in &rule.links {
        if !inside(&link.path) {
            bail!("`{}` is not a path inside the repository", link.path);
        }
        if link.item.as_ref().is_some_and(|i| i.is_empty() || !i.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ':')) {
            bail!("`{}` is not the name of an item", link.item.as_deref().unwrap_or(""));
        }
    }
    if rule.test.as_ref().is_some_and(|t| t.trim().is_empty() || t.len() > MAX_COMMAND || t.contains(['\n', '\r', '\0'])) {
        bail!("a test is one command line of up to {MAX_COMMAND} characters");
    }
    Ok(())
}

fn rules_path(root: &Path) -> Result<PathBuf> {
    crate::paths::adopt_project_dir(root);
    let mut at = root.to_path_buf();
    for part in RULES_FILE.split('/') {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("{} is a link, so it is not used", at.display());
        }
    }
    Ok(at)
}

fn load(root: &Path) -> Result<(RulesFile, Option<String>)> {
    let path = rules_path(root)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((RulesFile { version: 1, ..Default::default() }, None)),
        Err(e) => return Err(e.into()),
    };
    let file: RulesFile = serde_json::from_str(&text).with_context(|| format!("{RULES_FILE} is not valid, so it is left as it is"))?;
    if file.version != 1 {
        bail!("{RULES_FILE} is from a newer umbr (version {})", file.version);
    }
    for (i, rule) in file.rules.iter().enumerate() {
        check(rule).with_context(|| format!("rule {} in {RULES_FILE}", i + 1))?;
        if file.rules[..i].iter().any(|other| other.id == rule.id) {
            bail!("two rules in {RULES_FILE} are called `{}`", rule.id);
        }
    }
    Ok((file, Some(text)))
}

/// Writes the file whole, unless it changed since it was read as `old`.
fn save(root: &Path, file: &RulesFile, old: Option<&str>) -> Result<()> {
    let path = rules_path(root)?;
    if std::fs::read_to_string(&path).ok().as_deref() != old {
        bail!("{RULES_FILE} changed while it was being saved, so it was left alone; try again");
    }
    let parent = path.parent().ok_or_else(|| anyhow!("no folder"))?;
    std::fs::create_dir_all(parent)?;
    let mut text = serde_json::to_string_pretty(file)? + "\n";
    if old.is_some_and(|t| t.contains("\r\n")) {
        text = text.replace('\n', "\r\n");
    }
    let partial = parent.join(format!(".rules-{}", uuid::Uuid::new_v4().simple()));
    std::fs::write(&partial, text)?;
    if let Err(e) = std::fs::rename(&partial, &path) {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    Ok(())
}

fn print_of(root: &Path, link: &Link) -> Result<Option<String>> {
    repomap::fingerprint(root, &link.path, link.item.as_deref())
}

/// Adds a rule, or replaces the one with its id. Saying a rule is how a person
/// reviews it, so a link not there before takes the code as it is now.
pub fn put(root: &Path, mut rule: Rule) -> Result<()> {
    rule.text = rule.text.split_whitespace().collect::<Vec<_>>().join(" ");
    rule.test = rule.test.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    check(&rule)?;
    let (mut file, old) = load(root)?;
    let before = file.rules.iter().find(|r| r.id == rule.id).cloned();
    for link in &mut rule.links {
        let kept = before.iter().flat_map(|r| &r.links).find(|l| l.path == link.path && l.item == link.item);
        match kept {
            Some(old) => link.reviewed = old.reviewed.clone(),
            None => {
                let print = print_of(root, link)?;
                link.reviewed = Some(print.ok_or_else(|| anyhow!("there is no `{}` in this checkout", link.name()))?);
            }
        }
    }
    match file.rules.iter_mut().find(|r| r.id == rule.id) {
        Some(existing) => {
            rule.extra = std::mem::take(&mut existing.extra);
            *existing = rule;
        }
        None => file.rules.push(rule),
    }
    save(root, &file, old.as_deref())
}

pub fn delete(root: &Path, id: &str) -> Result<()> {
    let (mut file, old) = load(root)?;
    let count = file.rules.len();
    file.rules.retain(|r| r.id != id);
    if file.rules.len() == count {
        bail!("there is no rule `{id}`");
    }
    save(root, &file, old.as_deref())
}

/// Says the rule still describes the linked code as it is now. `seen` are the
/// fingerprints the person was shown: code that changed since is not accepted.
pub fn mark_reviewed(root: &Path, id: &str, seen: &BTreeMap<String, Option<String>>) -> Result<()> {
    let (mut file, old) = load(root)?;
    let rule = file.rules.iter_mut().find(|r| r.id == id).ok_or_else(|| anyhow!("there is no rule `{id}`"))?;
    for link in &mut rule.links {
        let now = print_of(root, link)?;
        if seen.get(&link.name()) != Some(&now) {
            bail!("`{}` changed since you looked, so the rule was not marked reviewed; look again", link.name());
        }
        link.reviewed = Some(now.ok_or_else(|| anyhow!("`{}` is not there any more: change the rule's links first", link.name()))?);
    }
    save(root, &file, old.as_deref())
}

// ---------------------------------------------------------------- the code's state

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CodeState {
    pub commit: String,
    /// There were changes not committed.
    pub dirty: bool,
    /// A hash of the commit and every change to it that git does not ignore,
    /// the rules file aside.
    pub tree: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn code_state(root: &Path) -> Result<CodeState> {
    let git = |args: &[&str]| crate::gitview::stdout(root, args);
    // A repository without a commit has only new files.
    let commit = git(&["rev-parse", "--verify", "HEAD"]).map_or_else(|_| "none".to_string(), |s| s.trim().to_string());
    let skip = format!(":(exclude){RULES_FILE}");
    let changed = if commit == "none" { String::new() } else { git(&["diff", "HEAD", "--binary", "--no-ext-diff", "--no-textconv", "--no-renames", "--", ".", &skip])? };
    let new = git(&["ls-files", "-z", "--others", "--exclude-standard", "--", ".", &skip])?;
    let mut hash = Sha1::new();
    hash.update(commit.as_bytes());
    hash.update(changed.as_bytes());
    let mut any_new = false;
    for path in new.split('\0').filter(|p| !p.is_empty()) {
        any_new = true;
        hash.update(path.as_bytes());
        hash.update([0]);
        let mut content = Sha1::new();
        if let Ok(mut file) = std::fs::File::open(root.join(path)) {
            let mut buffer = [0u8; 64 * 1024];
            while let Ok(n @ 1..) = file.read(&mut buffer) {
                content.update(&buffer[..n]);
            }
        }
        hash.update(content.finalize());
    }
    Ok(CodeState { commit, dirty: any_new || !changed.is_empty(), tree: hex(&hash.finalize()) })
}

fn link_prints(root: &Path, rule: &Rule) -> BTreeMap<String, Option<String>> {
    rule.links.iter().map(|l| (l.name(), print_of(root, l).ok().flatten())).collect()
}

// ---------------------------------------------------------------- what is kept on this computer

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Evidence {
    pub command: String,
    /// Seconds since 1970.
    pub started: u64,
    pub seconds: f64,
    pub exit: Option<i32>,
    pub outcome: Outcome,
    pub code: CodeState,
    pub links: BTreeMap<String, Option<String>>,
    /// The code was not the same after the run as before it.
    pub changed_during: bool,
    /// It succeeded, but its output says no test ran.
    pub no_tests: bool,
    /// The end of what it printed.
    pub output: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    Failed,
    Timeout,
    Cancelled,
}

#[derive(Serialize, Deserialize, Default)]
struct Local {
    /// Rule id to the one command approved for it.
    #[serde(default)]
    approved: BTreeMap<String, String>,
    /// Rule id to its runs, the newest first.
    #[serde(default)]
    runs: BTreeMap<String, Vec<Evidence>>,
}

/// umbr's data folder; tests never touch the real one.
pub(crate) fn data_root() -> PathBuf {
    if cfg!(test) {
        std::env::temp_dir().join(format!("umbr-rules-data-{}", std::process::id()))
    } else {
        crate::paths::root()
    }
}

/// Where this computer keeps what it knows about the repository's rules. All
/// its checkouts share the file.
fn local_path(root: &Path) -> Result<PathBuf> {
    repo_file(root, "rules")
}

/// This computer's file about the repository at `root`, in `folder` of
/// umbr's data. All the repository's checkouts share it.
pub(crate) fn repo_file(root: &Path, folder: &str) -> Result<PathBuf> {
    let common = crate::gitview::stdout(root, &["rev-parse", "--git-common-dir"])?;
    let common = PathBuf::from(common.trim());
    let common = if common.is_absolute() { common } else { root.join(common) };
    let common = std::fs::canonicalize(&common).unwrap_or(common);
    let mut text = common.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text = text.to_lowercase();
    }
    Ok(data_root().join(folder).join(format!("{}.json", hex(&Sha1::digest(text.as_bytes())))))
}

fn local_load(path: &Path) -> Local {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn local_update(path: &Path, change: impl FnOnce(&mut Local)) -> Result<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut local = local_load(path);
    change(&mut local);
    std::fs::create_dir_all(path.parent().ok_or_else(|| anyhow!("no folder"))?)?;
    let partial = path.with_extension(format!("{}.partial", uuid::Uuid::new_v4().simple()));
    std::fs::write(&partial, serde_json::to_vec_pretty(&local)?)?;
    std::fs::rename(&partial, path)?;
    Ok(())
}

fn rule_of(root: &Path, id: &str) -> Result<Rule> {
    load(root)?.0.rules.into_iter().find(|r| r.id == id).ok_or_else(|| anyhow!("there is no rule `{id}`"))
}

/// Approves running `command` for rule `id` on this computer. It has to be the
/// command the rule has now: what was approved is what was read.
pub fn approve(root: &Path, id: &str, command: &str) -> Result<()> {
    if rule_of(root, id)?.test.as_deref() != Some(command) {
        bail!("the rule's command changed since you read it; read it again");
    }
    local_update(&local_path(root)?, |local| {
        local.approved.insert(id.to_string(), command.to_string());
    })
}

// ---------------------------------------------------------------- running

/// Whether the output of a command that succeeded says no test ran at all,
/// as when a filter matches nothing.
pub fn ran_no_tests(output: &str) -> bool {
    let lower = output.to_lowercase();
    let counts: Vec<u64> = lower.lines().filter(|l| l.contains("test result:")).filter_map(|l| l.split(" passed").next()?.split_whitespace().next_back()?.parse().ok()).collect();
    if !counts.is_empty() {
        return counts.iter().sum::<u64>() == 0;
    }
    ["no tests ran", "collected 0 items", "no tests found", "no test files", "0 passing"].iter().any(|s| lower.contains(s)) && !lower.lines().any(|l| l.starts_with("ok "))
}

fn shell(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("cmd");
        // The line as written: cmd takes what is between the outer quotes.
        cmd.raw_arg(format!("/D /S /C \"{command}\"")).creation_flags(0x0800_0000);
        cmd
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command).process_group(0);
        cmd
    }
}

/// Ends the command and everything it started.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).creation_flags(0x0800_0000).output();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-KILL", &format!("-{}", child.id())]).output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn keep_end(buffer: &Mutex<Vec<u8>>, chunk: &[u8]) {
    let mut kept = buffer.lock().unwrap_or_else(|e| e.into_inner());
    kept.extend_from_slice(chunk);
    if kept.len() > OUTPUT_KEPT * 2 {
        let cut = kept.len() - OUTPUT_KEPT;
        kept.drain(..cut);
    }
}

/// What was printed, without colour codes, as its last lines.
#[cfg(test)]
fn tail(bytes: &[u8]) -> String {
    tail_of(bytes, OUTPUT_LINES)
}

fn tail_of(bytes: &[u8], most: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let plain = regex::Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").expect("a fixed pattern").replace_all(&text, "").replace('\r', "");
    let lines: Vec<&str> = plain.lines().collect();
    lines[lines.len().saturating_sub(most)..].join("\n")
}

fn execute(root: &Path, command: &str, timeout: Duration, cancel: &AtomicBool) -> Result<(Outcome, Option<i32>, String)> {
    run_child(shell(command), root, timeout, cancel, OUTPUT_LINES)
}

/// Runs `cmd` in `dir` until it ends, `timeout` passes or `cancel` is set,
/// and returns how it ended and the last `lines` it printed.
pub(crate) fn run_child(mut cmd: Command, dir: &Path, timeout: Duration, cancel: &AtomicBool, lines: usize) -> Result<(Outcome, Option<i32>, String)> {
    crate::launch::without_markers(&mut cmd);
    let mut child = cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("could not start the command")?;
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let (done, finished) = std::sync::mpsc::channel();
    let streams: [Option<Box<dyn Read + Send>>; 2] = [child.stdout.take().map(|s| Box::new(s) as _), child.stderr.take().map(|s| Box::new(s) as _)];
    for mut stream in streams.into_iter().flatten() {
        let (buffer, done) = (buffer.clone(), done.clone());
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n @ 1..) = stream.read(&mut chunk) {
                keep_end(&buffer, &chunk[..n]);
            }
            let _ = done.send(());
        });
    }
    let started = Instant::now();
    let (outcome, exit) = loop {
        if let Some(status) = child.try_wait()? {
            break (if status.success() { Outcome::Passed } else { Outcome::Failed }, status.code());
        }
        if cancel.load(Ordering::SeqCst) || started.elapsed() >= timeout {
            let why = if cancel.load(Ordering::SeqCst) { Outcome::Cancelled } else { Outcome::Timeout };
            kill_tree(&mut child);
            break (why, None);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // Something it left running may hold the output open: do not wait for ever.
    let until = Instant::now() + Duration::from_secs(3);
    for _ in 0..2 {
        if finished.recv_timeout(until.saturating_duration_since(Instant::now())).is_err() {
            break;
        }
    }
    let output = tail_of(&buffer.lock().unwrap_or_else(|e| e.into_inner()), lines);
    Ok((outcome, exit, output))
}

/// Runs rule `id`'s test in the checkout at `root` and keeps what it showed.
pub fn run(root: &Path, id: &str, timeout: Duration, cancel: &AtomicBool) -> Result<Evidence> {
    let rule = rule_of(root, id)?;
    let command = rule.test.clone().ok_or_else(|| anyhow!("the rule `{id}` has no test"))?;
    let local = local_path(root)?;
    if local_load(&local).approved.get(id) != Some(&command) {
        bail!("this command has not been approved on this computer");
    }
    let (code, links) = (code_state(root)?, link_prints(root, &rule));
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let clock = Instant::now();
    let (outcome, exit, output) = execute(root, &command, timeout, cancel)?;
    let seconds = clock.elapsed().as_secs_f64();
    let changed_during = code_state(root)?.tree != code.tree;
    let no_tests = outcome == Outcome::Passed && ran_no_tests(&output);
    let evidence = Evidence { command, started, seconds, exit, outcome, code, links, changed_during, no_tests, output };
    local_update(&local, |local| {
        let runs = local.runs.entry(id.to_string()).or_default();
        runs.insert(0, evidence.clone());
        runs.truncate(HISTORY);
    })?;
    Ok(evidence)
}

// ---------------------------------------------------------------- how things stand

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    Reviewed,
    Changed,
    Missing,
    Unreviewed,
    /// The file could not be read or parsed.
    Unreadable,
}

#[derive(Serialize, Debug)]
pub struct LinkStatus {
    pub path: String,
    pub item: Option<String>,
    pub name: String,
    pub state: LinkState,
    pub why: Option<String>,
    /// What the code amounts to now, handed back to mark it reviewed.
    pub now: Option<String>,
}

/// How much the latest run says about the code as it is now.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Freshness {
    /// It ran on exactly this code.
    ThisCode,
    /// The linked code is the same; something else changed since.
    SameLinks,
    /// The linked code changed since.
    Stale,
    /// The code changed while the test ran.
    Unsure,
    /// The rule's command is not the one that ran.
    OtherCommand,
}

/// A checkout whose own work changed code the rule is about.
#[derive(Serialize, Debug)]
pub struct Touched {
    pub path: String,
    pub branch: String,
    pub links: Vec<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RuleStatus {
    pub id: String,
    pub text: String,
    pub test: Option<String>,
    /// The command may run: it was approved here.
    pub approved: bool,
    pub links: Vec<LinkStatus>,
    pub latest: Option<Evidence>,
    pub freshness: Option<Freshness>,
    pub touched: Vec<Touched>,
    /// Something needs a person: linked code differs from what was reviewed
    /// here or in another checkout, or the last test did not pass.
    pub attention: bool,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub root: String,
    pub code: CodeState,
    pub rules: Vec<RuleStatus>,
}

pub fn report(root: &Path) -> Result<Report> {
    let (file, _) = load(root)?;
    let code = code_state(root)?;
    let local = local_load(&local_path(root)?);
    let changes = if file.rules.is_empty() { None } else { repomap::changes(root).ok() };
    let here = std::fs::canonicalize(root).ok();
    let rules = file
        .rules
        .iter()
        .map(|rule| {
            let links: Vec<LinkStatus> = rule
                .links
                .iter()
                .map(|link| {
                    let (state, why, now) = match print_of(root, link) {
                        Err(e) => (LinkState::Unreadable, Some(e.to_string()), None),
                        Ok(None) => (LinkState::Missing, None, None),
                        Ok(Some(now)) => {
                            let state = match &link.reviewed {
                                None => LinkState::Unreviewed,
                                Some(reviewed) if *reviewed == now => LinkState::Reviewed,
                                Some(_) => LinkState::Changed,
                            };
                            (state, None, Some(now))
                        }
                    };
                    LinkStatus { path: link.path.clone(), item: link.item.clone(), name: link.name(), state, why, now }
                })
                .collect();
            // Other checkouts whose own work changed the linked code, to
            // something else than what was reviewed. A checkout that is only
            // behind, or changed another part of the file, has not.
            let touched: Vec<Touched> = changes
                .iter()
                .flat_map(|c| &c.checkouts)
                .filter(|c| std::fs::canonicalize(&c.path).ok() != here)
                .filter_map(|checkout| {
                    let differing: Vec<String> = rule
                        .links
                        .iter()
                        // Only files the checkout itself changed: one that is merely
                        // behind has not touched anything.
                        .filter(|l| checkout.files.contains_key(&l.path))
                        .filter(|l| {
                            let theirs = Path::new(&checkout.path);
                            match (print_of(theirs, l), repomap::fingerprint_at(theirs, &checkout.from, &l.path, l.item.as_deref())) {
                                (Ok(now), Ok(before)) => now != before && now != l.reviewed,
                                // Code that cannot be read is worth a look.
                                _ => true,
                            }
                        })
                        .map(Link::name)
                        .collect();
                    (!differing.is_empty()).then(|| Touched { path: checkout.path.clone(), branch: checkout.branch.clone(), links: differing })
                })
                .collect();
            let latest = local.runs.get(&rule.id).and_then(|r| r.first()).cloned();
            let freshness = latest.as_ref().map(|run| {
                if rule.test.as_ref() != Some(&run.command) {
                    Freshness::OtherCommand
                } else if run.changed_during {
                    Freshness::Unsure
                } else if run.code.tree == code.tree {
                    Freshness::ThisCode
                } else if links.iter().all(|l| run.links.get(&l.name) == Some(&l.now)) && !links.is_empty() {
                    Freshness::SameLinks
                } else {
                    Freshness::Stale
                }
            });
            let attention = links.iter().any(|l| l.state != LinkState::Reviewed)
                || !touched.is_empty()
                || latest.as_ref().is_some_and(|r| r.outcome != Outcome::Passed || r.no_tests)
                || matches!(freshness, Some(Freshness::Stale | Freshness::Unsure | Freshness::OtherCommand));
            let approved = rule.test.is_some() && local.approved.get(&rule.id) == rule.test.as_ref();
            RuleStatus { id: rule.id.clone(), text: rule.text.clone(), test: rule.test.clone(), approved, links, latest, freshness, touched, attention }
        })
        .collect();
    Ok(Report { root: root.display().to_string(), code, rules })
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
