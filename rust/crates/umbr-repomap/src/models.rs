//! Checking a process's model with Quint and TLC.
//!
//! A process page names its model in a comment, which GitHub does not show:
//!
//! ```text
//! <!-- cockpit:model docs/models/handoff.qnt main=locked invariant=safe -->
//! ```
//!
//! TLC then tries every reachable state of the module `main` for one where
//! `invariant` is false. Quint is installed on first use, at a fixed version,
//! into umbr's own data folder, and run from there: never from the repository,
//! which could hold a package of the same name. A model is a description of the
//! code, not the code: that it holds says nothing about code it leaves out.
//! Results stay on this computer, with a hash of the model they are about.

use crate::Host;
use crate::rules::{self, Outcome};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const QUINT: &str = "0.33.1";
pub const TIMEOUT: Duration = Duration::from_secs(10 * 60);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const MARK: &str = "umbr:model";
/// What pages say from before the rename; still read.
const OLD_MARK: &str = "cockpit:model";
const MAX_MODEL_BYTES: u64 = 500_000;
/// A failing run is printed whole; long ones are cut from the start.
const OUTPUT_LINES: usize = 4000;
const STEPS_KEPT: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ModelRef {
    pub path: String,
    pub main: String,
    pub invariant: String,
}

impl ModelRef {
    fn key(&self) -> String {
        format!("{} {} {}", self.path, self.main, self.invariant)
    }
}

fn plain_name(name: &str) -> bool {
    name.len() <= 64 && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn inside(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\\', ':']) && !path.starts_with('/') && path.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

/// The models a page names, and the lines naming one that could not be read.
pub fn refs_in(text: &str) -> (Vec<ModelRef>, Vec<String>) {
    let (mut found, mut bad) = (Vec::new(), Vec::new());
    for line in text.lines().map(str::trim) {
        let Some(rest) = line.strip_prefix("<!--").and_then(|r| r.strip_suffix("-->")).map(str::trim) else { continue };
        let Some(rest) = rest.strip_prefix(MARK).or_else(|| rest.strip_prefix(OLD_MARK)) else { continue };
        let mut parts = rest.split_whitespace();
        let path = parts.next().unwrap_or_default();
        let (mut main, mut invariant) = (None, None);
        for part in parts {
            match part.split_once('=') {
                Some(("main", v)) => main = Some(v),
                Some(("invariant", v)) => invariant = Some(v),
                _ => {}
            }
        }
        match (main, invariant) {
            (Some(main), Some(invariant)) if inside(path) && path.ends_with(".qnt") && plain_name(main) && plain_name(invariant) => {
                let model = ModelRef { path: path.to_string(), main: main.to_string(), invariant: invariant.to_string() };
                if !found.contains(&model) {
                    found.push(model);
                }
            }
            _ => bad.push(line.to_string()),
        }
    }
    (found, bad)
}

// ---------------------------------------------------------------- the tool

fn tool_dir(host: &Host) -> PathBuf {
    host.data_dir.join("tools").join(format!("quint-{QUINT}"))
}

fn cli(host: &Host) -> PathBuf {
    tool_dir(host).join("node_modules").join("@informalsystems").join("quint").join("dist").join("src").join("cli.js")
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn works(program: &str, arg: &str) -> bool {
    quiet(Command::new(program).arg(arg)).output().is_ok_and(|o| o.status.success())
}

#[derive(Serialize, Debug)]
pub struct Tools {
    pub node: bool,
    pub java: bool,
    pub quint: bool,
    pub version: &'static str,
}

/// What checking needs, and what is there.
pub fn tools(host: &Host) -> Tools {
    Tools { node: works("node", "--version"), java: works("java", "-version"), quint: cli(host).is_file(), version: QUINT }
}

/// Installs Quint into umbr's data folder, without running its packages'
/// install scripts.
pub fn install(host: &Host, cancel: &AtomicBool) -> Result<()> {
    if cli(host).is_file() {
        return Ok(());
    }
    let dir = tool_dir(host);
    std::fs::create_dir_all(&dir)?;
    // Its own package file, so npm does not look further up for one.
    std::fs::write(dir.join("package.json"), "{\"private\":true}\n")?;
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/D", "/C", "npm"]);
        c
    } else {
        Command::new("npm")
    };
    cmd.args(["install", &format!("@informalsystems/quint@{QUINT}"), "--ignore-scripts", "--no-fund", "--no-audit", "--save-exact"]);
    quiet(&mut cmd);
    let (outcome, _, output) = rules::run_child(host, cmd, &dir, INSTALL_TIMEOUT, cancel, 40)?;
    if outcome != Outcome::Passed || !cli(host).is_file() {
        bail!("Quint could not be installed:\n{output}");
    }
    Ok(())
}

// ---------------------------------------------------------------- checking

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// No reachable state breaks the invariant.
    Holds,
    Violated,
    /// The model could not be checked: it does not parse, say.
    Error,
    Timeout,
    Cancelled,
}

/// One state of a run that breaks the invariant.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Step {
    /// The action that led here, as `name(arguments)`; `start` for the first.
    pub action: String,
    pub values: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Check {
    pub model: ModelRef,
    pub hash: String,
    pub verdict: Verdict,
    /// Distinct states seen.
    pub states: Option<u64>,
    pub started: u64,
    pub seconds: f64,
    pub trace: Vec<Step>,
    pub output: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The model file, if it is a plain file inside the repository.
fn model_file(root: &Path, model: &ModelRef) -> Result<(PathBuf, String)> {
    if !inside(&model.path) {
        bail!("{} is not a path inside the repository", model.path);
    }
    let file = root.join(&model.path);
    let meta = std::fs::symlink_metadata(&file).with_context(|| format!("{} was not found", model.path))?;
    if !meta.is_file() {
        bail!("{} is not a plain file", model.path);
    }
    if meta.len() > MAX_MODEL_BYTES {
        bail!("{} is too large", model.path);
    }
    let text = std::fs::read_to_string(&file)?.replace("\r\n", "\n");
    Ok((file, text))
}

/// What a model amounts to now: None if it is not there.
pub fn hash_of(root: &Path, model: &ModelRef) -> Option<String> {
    model_file(root, model).ok().map(|(_, text)| hex(&Sha1::digest(text.as_bytes())))
}

/// TLC names a variable `<main>_<module>_<name>`, the module being the one
/// `main` takes it from.
fn plain_variable(name: &str, main: &str, modules: &[String]) -> String {
    let Some(rest) = name.strip_prefix(&format!("{main}_")) else { return name.to_string() };
    modules.iter().find_map(|m| rest.strip_prefix(&format!("{m}_"))).unwrap_or(rest).to_string()
}

/// TLC's values, a little easier to read: `<<a, b>>` as `[a, b]`, strings
/// without quotes.
fn plain_value(value: &str) -> String {
    let joined = value.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.replace("<< ", "[").replace("<<", "[").replace(" >>", "]").replace(">>", "]").replace('"', "")
}

/// How TLC's run ended, from what it printed.
fn read_output(output: &str, main: &str, modules: &[String]) -> (Verdict, Option<u64>, Vec<Step>) {
    let states = output.lines().find_map(|l| l.split(" distinct states found").next().filter(|_| l.contains(" distinct states found"))?.rsplit(", ").next()?.split_whitespace().next()?.parse().ok());
    if output.contains("No error has been found") {
        return (Verdict::Holds, states, Vec::new());
    }
    if !output.contains("is violated") {
        return (Verdict::Error, states, Vec::new());
    }
    let mut trace: Vec<Step> = Vec::new();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("State ").and_then(|r| r.split_once(": <")).map(|(_, r)| r) {
            let action = rest.split(" line ").next().unwrap_or(rest).trim_end_matches('>');
            let action = if action == "Initial predicate" { "start".to_string() } else { plain_variable(action, main, modules) };
            trace.push(Step { action, values: Vec::new() });
        } else if let (Some(step), Some(rest)) = (trace.last_mut(), line.strip_prefix("/\\ ")) {
            if let Some((name, value)) = rest.split_once(" = ") {
                step.values.push((plain_variable(name.trim(), main, modules), value.to_string()));
            }
        } else if let Some(step) = trace.last_mut().filter(|_| line.starts_with(' ') && !line.trim().is_empty()) {
            // A value that went on to the next line.
            if let Some((_, value)) = step.values.last_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
        } else if !trace.is_empty() && line.contains("states generated") {
            // The summary after the run.
            break;
        }
    }
    for step in &mut trace {
        step.values.iter_mut().for_each(|(_, v)| *v = plain_value(v));
        step.values.sort();
    }
    trace.truncate(STEPS_KEPT);
    (Verdict::Violated, states, trace)
}

/// Checks `model` of the repository at `root`, and keeps what it found.
pub fn check(host: &Host, root: &Path, model: &ModelRef, timeout: Duration, cancel: &AtomicBool) -> Result<Check> {
    let (file, text) = model_file(root, model)?;
    if !cli(host).is_file() {
        bail!("Quint is not installed yet");
    }
    let modules: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("module ")?.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().map(str::to_string)).collect();
    if !modules.contains(&model.main) {
        bail!("{} has no module `{}`", model.path, model.main);
    }
    let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let clock = std::time::Instant::now();
    let mut cmd = Command::new("node");
    cmd.arg(cli(host)).args(["verify", "--backend=tlc", &format!("--main={}", model.main), &format!("--invariant={}", model.invariant)]).arg(&file);
    quiet(&mut cmd);
    let (outcome, _, output) = rules::run_child(host, cmd, &tool_dir(host), timeout, cancel, OUTPUT_LINES)?;
    let (verdict, states, trace) = match outcome {
        Outcome::Timeout => (Verdict::Timeout, None, Vec::new()),
        Outcome::Cancelled => (Verdict::Cancelled, None, Vec::new()),
        _ => read_output(&output, &model.main, &modules),
    };
    let lines: Vec<&str> = output.lines().collect();
    let output = lines[lines.len().saturating_sub(120)..].join("\n");
    let check = Check { model: model.clone(), hash: hex(&Sha1::digest(text.as_bytes())), verdict, states, started, seconds: clock.elapsed().as_secs_f64(), trace, output };
    save(host, root, &check)?;
    Ok(check)
}

fn save(host: &Host, root: &Path, check: &Check) -> Result<()> {
    let path = rules::repo_file(host, root, "models")?;
    let mut all = latest(host, root);
    all.insert(check.model.key(), check.clone());
    std::fs::create_dir_all(path.parent().ok_or_else(|| anyhow!("no folder"))?)?;
    let partial = path.with_extension(format!("{}.partial", uuid::Uuid::new_v4().simple()));
    std::fs::write(&partial, serde_json::to_vec_pretty(&all)?)?;
    std::fs::rename(&partial, &path)?;
    Ok(())
}

/// The latest check of each model, by model.
pub fn latest(host: &Host, root: &Path) -> BTreeMap<String, Check> {
    rules::repo_file(host, root, "models").ok().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

#[derive(Serialize, Debug)]
pub struct ModelStatus {
    pub model: ModelRef,
    /// None when the model file is missing or cannot be read.
    pub hash: Option<String>,
    pub latest: Option<Check>,
    /// The latest check was of the model as it is now.
    pub current: bool,
}

/// How each of `models` stands.
pub fn status(host: &Host, root: &Path, models: &[ModelRef]) -> Vec<ModelStatus> {
    let all = latest(host, root);
    models
        .iter()
        .map(|model| {
            let hash = hash_of(root, model);
            let latest = all.get(&model.key()).cloned();
            let current = latest.as_ref().is_some_and(|c| Some(&c.hash) == hash.as_ref());
            ModelStatus { model: model.clone(), hash, latest, current }
        })
        .collect()
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
