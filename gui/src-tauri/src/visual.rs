//! Commands for the Map, Docs, Rules and Processes screens. The work is cpit's own
//! (`repomap`, `archdocs`, `rules`); all of it reads the checkout holding the
//! folder asked about.

use claude_cockpit::{archdocs, flows, models, repomap, rules};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::State;

type Answer<T> = Result<T, String>;

fn text<T>(result: anyhow::Result<T>) -> Answer<T> {
    result.map_err(|e| format!("{e:#}"))
}

fn root(dir: &str) -> Answer<PathBuf> {
    text(repomap::root_of(Path::new(dir)))
}

#[derive(Serialize)]
pub struct Mapped {
    map: repomap::RepoMap,
    changes: repomap::Changes,
}

#[tauri::command(async)]
pub fn map_scan(dir: String) -> Answer<Mapped> {
    let root = root(&dir)?;
    Ok(Mapped { map: text(repomap::scan(&root))?, changes: text(repomap::changes(&root))? })
}

/// Only what the checkouts changed: cheap enough to ask while the screen is up.
#[tauri::command(async)]
pub fn map_changes(dir: String) -> Answer<repomap::Changes> {
    text(repomap::changes(&root(&dir)?))
}

#[derive(Serialize)]
pub struct Planned {
    root: String,
    pages: Vec<archdocs::Page>,
}

fn plan(dir: &str) -> Answer<(PathBuf, Vec<archdocs::Page>)> {
    let root = root(dir)?;
    let map = text(repomap::scan(&root))?;
    let pages = text(archdocs::plan(&root, &map))?;
    Ok((root, pages))
}

#[tauri::command(async)]
pub fn docs_plan(dir: String) -> Answer<Planned> {
    let (root, pages) = plan(&dir)?;
    Ok(Planned { root: root.display().to_string(), pages })
}

#[derive(Deserialize)]
pub struct Seen {
    path: String,
    proposed: String,
}

/// Writes the pages the person was shown, as they were shown: a page whose new
/// text has since become different is not written.
#[tauri::command(async)]
pub fn docs_write(dir: String, seen: Vec<Seen>) -> Answer<Vec<String>> {
    let (root, pages) = plan(&dir)?;
    for shown in &seen {
        if !pages.iter().any(|p| p.path == shown.path && p.proposed.as_deref() == Some(shown.proposed.as_str())) {
            return Err(format!("{} changed since you looked, so nothing was written. Look again.", shown.path));
        }
    }
    let chosen: Vec<archdocs::Page> = pages.into_iter().filter(|p| seen.iter().any(|s| s.path == p.path)).collect();
    text(archdocs::write(&root, &chosen))
}

#[tauri::command(async)]
pub fn rules_report(dir: String) -> Answer<rules::Report> {
    text(rules::report(&root(&dir)?))
}

#[tauri::command(async)]
pub fn rules_put(dir: String, rule: rules::Rule) -> Answer<()> {
    text(rules::put(&root(&dir)?, rule))
}

#[tauri::command(async)]
pub fn rules_delete(dir: String, id: String) -> Answer<()> {
    text(rules::delete(&root(&dir)?, &id))
}

#[tauri::command(async)]
pub fn rules_review(dir: String, id: String, seen: BTreeMap<String, Option<String>>) -> Answer<()> {
    text(rules::mark_reviewed(&root(&dir)?, &id, &seen))
}

#[tauri::command(async)]
pub fn rules_approve(dir: String, id: String, command: String) -> Answer<()> {
    text(rules::approve(&root(&dir)?, &id, &command))
}

#[derive(Serialize)]
pub struct Processes {
    root: String,
    flows: Vec<Process>,
}

#[derive(Serialize)]
pub struct Process {
    #[serde(flatten)]
    flow: flows::Flow,
    /// What to ask an agent for; the person decides whether to send it.
    prompt: String,
    /// How its models stand.
    checks: Vec<models::ModelStatus>,
    /// Where its diagrams' boxes were placed, by diagram number.
    layout: BTreeMap<String, flows::Positions>,
}

#[tauri::command(async)]
pub fn flows_list(dir: String) -> Answer<Processes> {
    let root = root(&dir)?;
    let found = text(flows::list(&root))?;
    let mut placed = flows::layouts(&root);
    let flows = found
        .into_iter()
        .map(|flow| Process { prompt: flows::agent_prompt(&flow), checks: models::status(&root, &flow.models), layout: placed.remove(&flow.name).unwrap_or_default(), flow })
        .collect();
    Ok(Processes { root: root.display().to_string(), flows })
}

#[tauri::command(async)]
pub fn flows_create(dir: String, name: String, sequence: bool) -> Answer<String> {
    text(flows::create(&root(&dir)?, &name, if sequence { flows::Kind::Sequence } else { flows::Kind::State }))
}

#[tauri::command(async)]
pub fn flows_save(dir: String, name: String, body: String, version: String) -> Answer<()> {
    text(flows::save(&root(&dir)?, &name, &body, &version))
}

#[tauri::command(async)]
pub fn flows_layout(dir: String, name: String, diagram: usize, positions: Option<flows::Positions>) -> Answer<()> {
    text(flows::save_layout(&root(&dir)?, &name, diagram, positions))
}

#[tauri::command(async)]
pub fn map_order(dir: String, order: Vec<String>) -> Answer<()> {
    text(repomap::save_order(&root(&dir)?, &order))
}

#[tauri::command(async)]
pub fn flows_review(dir: String, name: String, diagram_hash: String, seen: BTreeMap<String, Option<String>>) -> Answer<()> {
    text(flows::mark_reviewed(&root(&dir)?, &name, &diagram_hash, &seen))
}

/// What checking a model needs, and what this computer has.
#[tauri::command(async)]
pub fn models_tools() -> models::Tools {
    models::tools()
}

/// The one model check (or Quint's installation) running, apart from tests.
#[derive(Default)]
pub struct Checking(Running);

impl Checking {
    pub fn stop(&self) -> bool {
        self.0.stop()
    }
}

/// Runs `work` in `slot`, as `id` of `root`, unless something already is.
fn in_slot<T>(slot: &Running, root: &Path, id: &str, work: impl FnOnce(&AtomicBool) -> anyhow::Result<T>) -> Answer<T> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut held = slot.0.lock().map_err(|_| "the runner is unavailable".to_string())?;
        if held.is_some() {
            return Err("a check is already running; wait for it or cancel it".to_string());
        }
        *held = Some((root.display().to_string(), id.to_string(), cancel.clone()));
    }
    let result = text(work(&cancel));
    *slot.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    result
}

#[tauri::command(async)]
pub fn models_install(checking: State<'_, Checking>) -> Answer<()> {
    in_slot(&checking.0, Path::new(""), "install", models::install)
}

#[tauri::command(async)]
pub fn models_check(dir: String, model: models::ModelRef, checking: State<'_, Checking>) -> Answer<models::Check> {
    let root = root(&dir)?;
    let id = format!("{} {} {}", model.path, model.main, model.invariant);
    in_slot(&checking.0, &root, &id, |cancel| models::check(&root, &model, models::TIMEOUT, cancel))
}

#[tauri::command]
pub fn models_running(checking: State<'_, Checking>) -> Option<Active> {
    let slot = checking.0 .0.lock().unwrap_or_else(|e| e.into_inner());
    slot.as_ref().map(|(root, id, _)| Active { root: root.clone(), id: id.clone() })
}

#[tauri::command]
pub fn models_cancel(checking: State<'_, Checking>) {
    checking.stop();
}

/// The one test running, if any: its checkout, rule, and the switch that stops
/// it.
#[derive(Default)]
pub struct Running(Mutex<Option<(String, String, Arc<AtomicBool>)>>);

impl Running {
    /// Stops the test that is running; used when the app closes too.
    pub fn stop(&self) -> bool {
        let slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref().map(|(_, _, cancel)| cancel.store(true, Ordering::SeqCst)).is_some()
    }
}

#[derive(Serialize)]
pub struct Active {
    root: String,
    id: String,
}

#[tauri::command]
pub fn rules_running(running: State<'_, Running>) -> Option<Active> {
    let slot = running.0.lock().unwrap_or_else(|e| e.into_inner());
    slot.as_ref().map(|(root, id, _)| Active { root: root.clone(), id: id.clone() })
}

#[tauri::command]
pub fn rules_cancel(running: State<'_, Running>) {
    running.stop();
}

#[tauri::command(async)]
pub fn rules_run(dir: String, id: String, running: State<'_, Running>) -> Answer<rules::Evidence> {
    let root = root(&dir)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = running.0.lock().map_err(|_| "the test runner is unavailable".to_string())?;
        if slot.is_some() {
            return Err("a test is already running; wait for it or cancel it".to_string());
        }
        *slot = Some((root.display().to_string(), id.clone(), cancel.clone()));
    }
    let result = text(rules::run(&root, &id, rules::TIMEOUT, &cancel));
    *running.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    result
}
