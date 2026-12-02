//! The panes: each one a pseudo-console running an agent or a shell. The page
//! draws them with xterm.js; everything that must be right whatever the page
//! does (terminal queries, Claude's input workarounds, status, limits, the
//! saved layout, handing off) is here, on top of umbr's own code.

use anyhow::{anyhow, bail, Result};
use base64::Engine;
use umbr::agent::{self, Agent};
use umbr::sidebar::{Mode, Status, WorktreeInfo};
use umbr::workspace::{self, SavedPane, Start};
use umbr::{agent_data, conpty, handoff, launch, notify, osc7501, panels, quota, sessions, settings, worktree};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter};

/// Most panes open at once, as in the terminal app.
const MAX_PANES: usize = 64;
const LIMITS_EVERY: Duration = Duration::from_secs(5);

type Input = Arc<Mutex<Box<dyn Write + Send>>>;

struct Pane {
    /// Its program ended at its account's limit; kept to be handed off.
    ended: bool,
    account: String,
    /// None for a plain shell.
    agent: Option<Agent>,
    dir: PathBuf,
    /// The folder the layout groups it under: the repo for a worktree pane.
    project: PathBuf,
    worktree: Option<WorktreeInfo>,
    parser: Arc<Mutex<vt100::Parser>>,
    writer: Input,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn portable_pty::ChildKiller + Send + Sync>,
    reported: Arc<Mutex<osc7501::Reports>>,
    temp_files: Vec<PathBuf>,
    track: Option<PathBuf>,
    session_id: Option<String>,
    started: SystemTime,
    last_input: Instant,
    /// When a Ctrl+L is due after a resize (see `panels::RESIZE_NUDGE`).
    nudge_at: Option<Instant>,
    status: Status,
    notified_at: Option<Instant>,
    sub_notified_at: Option<Instant>,
    limited: bool,
}

impl Pane {
    /// The workarounds for Claude Code's redraw glitches apply to it alone.
    fn claude_quirks(&self) -> bool {
        self.agent == Some(Agent::Claude)
    }

    fn current_session(&self) -> Option<String> {
        self.track.as_deref().and_then(workspace::read_track).or_else(|| self.session_id.clone())
    }

    fn saved(&self, mode: Mode) -> SavedPane {
        SavedPane {
            profile: self.account.clone(),
            project: self.project.clone(),
            shell: self.agent.is_none(),
            mode,
            session_id: self.current_session(),
            worktree: self.worktree.clone(),
        }
    }

    fn send(&self, bytes: &[u8]) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let _ = self.killer.kill();
        for file in &self.temp_files {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NewWorktree {
    name: String,
    base: String,
}

/// What the page asks for. `key` is its name for the pane, chosen before the
/// pane exists so that no early output is lost.
#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct OpenSpec {
    pub key: u32,
    pub account: String,
    pub dir: Option<PathBuf>,
    pub resume: Option<String>,
    /// The id a restored pane's new Claude session should have.
    pub fresh_id: Option<String>,
    pub shell: bool,
    pub project: Option<PathBuf>,
    pub worktree: Option<WorktreeInfo>,
    pub new_worktree: Option<NewWorktree>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PaneInfo {
    key: u32,
    account: String,
    /// "claude", "codex", "pi" or "shell".
    kind: String,
    dir: String,
    project: String,
    session_id: Option<String>,
    worktree: Option<String>,
    /// Set instead of starting anything: the pane already running the session.
    duplicate_of: Option<u32>,
}

fn info(key: u32, p: &Pane) -> PaneInfo {
    PaneInfo {
        key,
        account: p.account.clone(),
        kind: p.agent.map_or("shell", Agent::id).to_string(),
        dir: p.dir.display().to_string(),
        project: p.project.display().to_string(),
        session_id: p.current_session(),
        worktree: p.worktree.as_ref().map(|w| w.name.clone()),
        duplicate_of: None,
    }
}

#[derive(Serialize, Clone)]
struct Output {
    key: u32,
    data: String,
}

#[derive(Serialize, Clone)]
struct Exited {
    key: u32,
    ok: bool,
    /// Its session ended at its account's usage limit: the pane stays, so the
    /// session can be handed off.
    limit: bool,
}

/// How the page shows its panes, in order; the saved layout follows it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    focus: Option<u32>,
    window_focused: bool,
    /// (key, "small" | "full" | "hidden")
    panes: Vec<(u32, String)>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneState {
    key: u32,
    status: &'static str,
    session_id: Option<String>,
    limited: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct News {
    account: String,
    can_hand_off: bool,
}

#[derive(Serialize)]
pub struct Tick {
    panes: Vec<PaneState>,
    news: Vec<News>,
}

fn status_name(s: Status) -> &'static str {
    match s {
        Status::Unknown => "unknown",
        Status::Idle => "idle",
        Status::Working => "working",
        Status::Blocked => "blocked",
        Status::Done => "done",
    }
}

fn mode_of(name: &str) -> Mode {
    match name {
        "full" => Mode::Full,
        "hidden" => Mode::Hidden,
        _ => Mode::Small,
    }
}

pub struct Host {
    panes: HashMap<u32, Pane>,
    /// The folder the app was started in: where new panes go by default.
    pub cwd: PathBuf,
    store: Option<workspace::Store>,
    claim: Option<workspace::Claim>,
    /// Panes whose program failed: gone, but kept in the saved layout.
    lost: Vec<SavedPane>,
    told: HashMap<String, u64>,
    limits_checked: Option<Instant>,
    /// Set once the app is closing: exits from then on must not touch the
    /// saved layout.
    closing: bool,
}

pub type Shared = Arc<Mutex<Host>>;

impl Host {
    pub fn new(cwd: PathBuf) -> Host {
        Host {
            panes: HashMap::new(),
            cwd,
            store: workspace::Store::create_in(&workspace::dir()),
            claim: None,
            lost: Vec::new(),
            told: HashMap::new(),
            limits_checked: None,
            closing: false,
        }
    }

    fn running_session(&self, account: &str, id: &str) -> Option<u32> {
        self.panes
            .iter()
            .find(|(_, p)| p.agent.is_some() && p.account == account && p.current_session().as_deref() == Some(id))
            .map(|(k, _)| *k)
    }

    /// Where a pane is running for `account` (and, if given, its session),
    /// here or in the terminal app: what must not be deleted or changed from
    /// under it.
    pub fn in_use(&self, account: &str, session: Option<&str>) -> Option<String> {
        let here = self.panes.values().any(|p| !p.ended && p.agent.is_some() && p.account == account && session.map_or(true, |id| p.current_session().as_deref() == Some(id)));
        if here {
            return Some("a pane here".to_string());
        }
        workspace::running(Some(account), session, false)
    }

    /// Takes over a saved layout: it is deleted once the new panes are saved.
    pub fn claim(&mut self, path: &Path) -> Result<()> {
        self.claim = Some(workspace::Claim::new(path).ok_or_else(|| anyhow!("that layout is no longer available"))?);
        Ok(())
    }

    /// Sends the redraw Claude needs once a resize has settled.
    pub fn send_due_nudges(&mut self) {
        let now = Instant::now();
        for pane in self.panes.values_mut() {
            if pane.nudge_at.is_some_and(|at| now >= at) {
                pane.nudge_at = None;
                pane.send(&[0x0c]);
            }
        }
    }

    /// `typed` is false for what the terminal sends by itself (mouse and focus
    /// reports, replies), which the input workaround must not touch.
    pub fn write(&mut self, key: u32, data: &str, typed: bool) {
        let Some(pane) = self.panes.get_mut(&key) else { return };
        let mut bytes = Vec::with_capacity(data.len() + 1);
        if typed {
            if pane.claude_quirks() && pane.last_input.elapsed() >= panels::IDLE_NUDGE && data != "\x0c" {
                bytes.push(0x0c);
            }
            pane.last_input = Instant::now();
        }
        bytes.extend_from_slice(data.as_bytes());
        pane.send(&bytes);
    }

    pub fn resize(&mut self, key: u32, cols: u16, rows: u16) {
        let Some(pane) = self.panes.get_mut(&key) else { return };
        if cols < 2 || rows < 2 {
            return;
        }
        let changed = pane.parser.lock().is_ok_and(|p| p.screen().size() != (rows, cols));
        if !changed {
            return;
        }
        if pane.claude_quirks() {
            pane.nudge_at = Some(Instant::now() + panels::RESIZE_NUDGE);
        }
        let _ = pane.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        if let Ok(mut p) = pane.parser.lock() {
            p.set_size(rows, cols);
        }
    }

    /// How many files a worktree pane would lose, and its commits: for the
    /// question asked before closing it.
    pub fn worktree_status(&self, key: u32) -> Option<(String, usize, usize)> {
        let info = self.panes.get(&key)?.worktree.as_ref()?;
        let st = worktree::status(&info.path, &info.base);
        Some((info.name.clone(), st.changed, st.ahead))
    }

    /// Closes a pane; the branch of its worktree is never deleted.
    pub fn close(&mut self, key: u32, remove_worktree: bool) -> Option<String> {
        let pane = self.panes.remove(&key)?;
        let info = pane.worktree.clone();
        drop(pane); // kills it
        let info = info?;
        if !remove_worktree {
            return Some(format!("worktree {} kept at {}", info.name, info.path.display()));
        }
        if let Some(place) = workspace::folder_used(&info.path, false) {
            return Some(format!("worktree {} kept: a pane in {place} works there", info.name));
        }
        if worktree::status(&info.path, &info.base).changed > 0 {
            return Some(format!("worktree {} kept: it has uncommitted changes", info.name));
        }
        // Windows can hold the folder for a moment after the process dies.
        let mut result = Ok(());
        for _ in 0..15 {
            result = worktree::remove(&info.repo, &info.path);
            if result.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Some(match result {
            Ok(()) => format!("worktree {} removed (branch {} kept)", info.name, info.branch),
            Err(e) => format!("could not remove worktree: {e}"),
        })
    }

    /// A pane whose program ended by itself. A failed one stays in the
    /// layout. One whose session ended at its account's usage limit stays
    /// open, so the session can be handed off; returns whether it did.
    pub fn exited(&mut self, key: u32, ok: bool) -> bool {
        if self.closing {
            return false;
        }
        let at_limit = self.panes.get(&key).is_some_and(|p| {
            // The statusline reading can be older than the turn that hit the
            // limit, so what the pane printed counts too.
            let screen = p.parser.lock().ok().map(|p| p.screen().contents());
            p.agent.is_some_and(|a| a.can_hand_off()) && p.current_session().is_some() && quota::ended_at_limit(&p.account, screen.as_deref())
        });
        if at_limit {
            if let Some(pane) = self.panes.get_mut(&key) {
                pane.ended = true;
            }
            return true;
        }
        if let Some(pane) = self.panes.remove(&key) {
            if !ok {
                self.lost.push(pane.saved(Mode::Small));
            }
        }
        false
    }

    fn save_layout(&mut self, view: &View) {
        let Some(store) = &mut self.store else { return };
        let mut saved = Vec::new();
        let mut focus = 0;
        for (key, mode) in &view.panes {
            let Some(pane) = self.panes.get(key) else { continue };
            if view.focus == Some(*key) {
                focus = saved.len();
            }
            saved.push(pane.saved(mode_of(mode)));
        }
        saved.extend(self.lost.iter().cloned());
        // What runs now, for the terminal app to see (see `workspace`).
        let running = self
            .panes
            .values()
            .filter(|p| !p.ended)
            .map(|p| workspace::Running {
                profile: p.account.clone(),
                session_id: if p.agent.is_some() { p.current_session() } else { None },
                dir: p.worktree.as_ref().map_or_else(|| p.dir.clone(), |w| w.path.clone()),
            })
            .collect();
        if store.save(&workspace::Workspace { cwd: self.cwd.clone(), focus, panes: saved, app: "desktop".to_string(), running }) {
            if let Some(claim) = self.claim.take() {
                claim.finish();
            }
        }
    }

    /// The once-a-second look at every pane.
    pub fn tick(&mut self, view: View) -> Tick {
        let now = Instant::now();
        let mode = settings::notify_mode();
        for (key, pane) in &mut self.panes {
            let (report, subagents) = match pane.reported.lock() {
                Ok(mut r) => (r.status.clone(), r.take_finished()),
                Err(_) => (None, Vec::new()),
            };
            let status = report.as_ref().map_or(Status::Unknown, |r| r.status);
            let hidden = view.panes.iter().any(|(k, m)| k == key && m == "hidden");
            let watching = view.window_focused && view.focus == Some(*key) && !hidden;
            let project = umbr::sidebar::project_name(&pane.project);
            let title = pane.agent.map_or("shell", Agent::id);
            // A window has no terminal bell to ring: anything but "off" is a
            // desktop notification here.
            let say = |kind, body: String| {
                if mode != settings::NotifyMode::Off {
                    notify::send(settings::NotifyMode::Toast, kind, &body);
                }
            };
            if status != pane.status {
                let before = std::mem::replace(&mut pane.status, status);
                if let Some(kind) = notify::decide(before, status, watching, pane.notified_at, now) {
                    pane.notified_at = Some(now);
                    let (block, message) = report.as_ref().map_or((None, None), |r| (r.kind.as_deref(), r.msg.as_deref()));
                    say(kind, notify::message(title, &project, kind, block, message));
                }
            }
            if let Some(sub) = subagents.last() {
                if let Some(kind) = notify::decide_subagent(watching, pane.sub_notified_at, now) {
                    pane.sub_notified_at = Some(now);
                    say(kind, notify::message(title, &project, kind, None, Some(sub)));
                }
            }
        }

        let mut news = Vec::new();
        if self.limits_checked.map_or(true, |at| now.duration_since(at) >= LIMITS_EVERY) {
            self.limits_checked = Some(now);
            self.find_new_sessions();
            let mut limits: HashMap<String, Option<u64>> = HashMap::new();
            for pane in self.panes.values_mut().filter(|p| p.agent.is_some()) {
                let account = pane.account.clone();
                let told = &mut self.told;
                let limit = *limits.entry(account.clone()).or_insert_with(|| {
                    let limit = quota::load(&account).and_then(|q| quota::limit(&q));
                    if quota::announce(told, &account, limit) {
                        let can_hand_off = agent::of(&account).can_hand_off();
                        if mode != settings::NotifyMode::Off {
                            notify::send(settings::NotifyMode::Toast, notify::Kind::NeedsInput, &format!("{account} hit its limit"));
                        }
                        news.push(News { account: account.clone(), can_hand_off });
                    }
                    limit
                });
                pane.limited = limit.is_some();
            }
        }

        self.save_layout(&view);
        let panes = self
            .panes
            .iter()
            .map(|(key, p)| PaneState { key: *key, status: status_name(p.status), session_id: p.current_session(), limited: p.limited })
            .collect();
        Tick { panes, news }
    }

    /// Codex and Pi choose their own session ids: learn them once the files
    /// exist, so the panes can be restored and are not opened twice.
    fn find_new_sessions(&mut self) {
        let unknown: Vec<u32> = self
            .panes
            .iter()
            .filter(|(_, p)| matches!(p.agent, Some(Agent::Codex | Agent::Pi)) && p.session_id.is_none())
            .map(|(k, _)| *k)
            .collect();
        for key in unknown {
            let taken: Vec<String> = self.panes.values().filter_map(|p| p.session_id.clone()).collect();
            let Some(pane) = self.panes.get_mut(&key) else { continue };
            pane.session_id = agent_data::started_since(&agent::home(&pane.account), &pane.dir, pane.started, &taken);
        }
    }

    /// Saves the layout one last time and ends every pane.
    pub fn shut_down(&mut self, view: Option<View>) {
        if self.closing {
            return;
        }
        if let Some(view) = view {
            self.save_layout(&view);
        }
        self.closing = true;
        self.panes.clear();
        self.store = None; // releases the layout so it can be restored
    }
}

fn existing_dir(dir: Option<PathBuf>, fallback: &Path) -> Result<PathBuf> {
    let dir = dir.unwrap_or_else(|| fallback.to_path_buf());
    if !dir.is_dir() {
        bail!("folder {} does not exist", dir.display());
    }
    Ok(dir)
}

fn spawn(app: &AppHandle, shared: &Shared, key: u32, command: CommandBuilder, cols: u16, rows: u16) -> Result<(Pane, Box<dyn FnOnce() + Send>)> {
    conpty::init();
    let (cols, rows) = (cols.max(20), rows.max(5));
    let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader()?;
    let writer: Input = Arc::new(Mutex::new(pair.master.take_writer()?));
    let parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 0)));
    let reported = Arc::new(Mutex::new(osc7501::Reports::default()));
    let killer = child.clone_killer();

    let (app_out, parser_out, writer_out, reported_out) = (app.clone(), parser.clone(), writer.clone(), reported.clone());
    std::thread::spawn(move || {
        let mut buf = [0u8; 16384];
        let mut carry = Vec::with_capacity(panels::CARRY);
        let mut osc = osc7501::Scanner::default();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    // Answers the terminal queries and notes status reports.
                    panels::process_output(&mut carry, &mut osc, &buf[..n], &parser_out, &writer_out, &reported_out);
                    let data = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                    let _ = app_out.emit("pane-output", Output { key, data });
                }
            }
        }
    });
    // Started only once the pane is registered, so an instant exit is seen.
    let (app_exit, shared_exit) = (app.clone(), shared.clone());
    let watch = Box::new(move || {
        std::thread::spawn(move || {
            let ok = child.wait().is_ok_and(|s| s.success());
            // Let the last output arrive first.
            std::thread::sleep(Duration::from_millis(150));
            let mut limit = false;
            if let Ok(mut host) = shared_exit.lock() {
                if host.closing {
                    return;
                }
                limit = host.exited(key, ok);
            }
            let _ = app_exit.emit("pane-exit", Exited { key, ok, limit });
        });
    });

    let pane = Pane {
        ended: false,
        account: String::new(),
        agent: None,
        dir: PathBuf::new(),
        project: PathBuf::new(),
        worktree: None,
        parser,
        writer,
        master: pair.master,
        killer,
        reported,
        temp_files: Vec::new(),
        track: None,
        session_id: None,
        started: SystemTime::now(),
        last_input: Instant::now(),
        nudge_at: None,
        status: Status::Unknown,
        notified_at: None,
        sub_notified_at: None,
        limited: false,
    };
    Ok((pane, watch))
}

/// Starts the pane `spec` describes and registers it.
fn start(app: &AppHandle, shared: &Shared, spec: &OpenSpec, dir: PathBuf, made: Option<WorktreeInfo>) -> Result<PaneInfo> {
    let kind = (!spec.shell).then(|| agent::of(&spec.account));
    let mut track = None;
    let mut temp_files = Vec::new();
    let mut session_id = None;
    let mut command = match kind {
        None => launch::shell_pty_command(&dir),
        Some(kind) => {
            let begin = match (&spec.resume, &spec.fresh_id) {
                (Some(id), _) => Start::Resume(id.clone()),
                (None, Some(id)) => Start::Fresh(id.clone()),
                (None, None) => Start::Fresh(uuid::Uuid::new_v4().to_string()),
            };
            // Only Claude takes the id it is given for a new session.
            session_id = match &begin {
                Start::Resume(id) => Some(id.clone()),
                Start::Fresh(id) => (kind == Agent::Claude).then(|| id.clone()),
                Start::Shell => None,
            };
            let file = workspace::new_track_path();
            let (command, prompt) = launch::agent_pty_command(&spec.account, &dir, &begin, &file)?;
            temp_files.extend(prompt);
            temp_files.push(file.clone());
            track = Some(file);
            command
        }
    };
    command.env("COLORTERM", "truecolor");
    let (mut pane, watch) = spawn(app, shared, spec.key, command, spec.cols, spec.rows)?;
    pane.account = spec.account.clone();
    pane.agent = kind;
    pane.worktree = made.or_else(|| spec.worktree.clone());
    pane.project = pane.worktree.as_ref().map(|w| w.repo.clone()).or_else(|| spec.project.clone()).unwrap_or_else(|| dir.clone());
    pane.dir = dir;
    pane.temp_files = temp_files;
    pane.track = track;
    pane.session_id = session_id;
    let result = info(spec.key, &pane);
    shared.lock().map_err(|_| anyhow!("the pane list is unavailable"))?.panes.insert(spec.key, pane);
    watch();
    Ok(result)
}

pub fn open(app: &AppHandle, shared: &Shared, spec: OpenSpec) -> Result<PaneInfo> {
    let cwd = {
        let host = shared.lock().map_err(|_| anyhow!("the pane list is unavailable"))?;
        if host.panes.len() >= MAX_PANES {
            bail!("pane limit reached");
        }
        // Two agents must not write one transcript, here or in the terminal app.
        if let Some(existing) = spec.resume.as_deref().filter(|_| !spec.shell).and_then(|id| host.running_session(&spec.account, id)) {
            let mut found = info(existing, &host.panes[&existing]);
            found.duplicate_of = Some(existing);
            return Ok(found);
        }
        if let Some(place) = spec.resume.as_deref().filter(|_| !spec.shell).and_then(|id| workspace::running(Some(&spec.account), Some(id), false)) {
            bail!("that session is open in {place}; close it there first");
        }
        host.cwd.clone()
    };
    if !spec.shell {
        umbr::profiles::get_profile(&spec.account)?;
    }
    let dir = existing_dir(spec.dir.clone(), &cwd)?;
    let Some(new) = &spec.new_worktree else { return start(app, shared, &spec, dir, None) };
    let repo = worktree::repo_root(&dir).ok_or_else(|| anyhow!("{} is not in a git repository", dir.display()))?;
    if let Some(problem) = worktree::name_problem(&repo, &new.name) {
        bail!("{problem}");
    }
    let made = worktree::create(&repo, &new.name, &new.base)?;
    let info = WorktreeInfo { name: new.name.clone(), path: made.path.clone(), repo: repo.clone(), branch: made.branch, base: new.base.clone() };
    start(app, shared, &spec, made.path.clone(), Some(info)).inspect_err(|_| {
        // Nothing started, so no unused worktree is left behind.
        let _ = worktree::remove(&repo, &made.path);
    })
}

/// Moves a pane's session to another account: copies it, starts it there, and
/// only then ends the old pane.
pub fn hand_off(app: &AppHandle, shared: &Shared, key: u32, to: String, new_key: u32, cols: u16, rows: u16, conflict: &str) -> Result<(PaneInfo, usize)> {
    let (from, id, mut spec, fallback) = {
        let host = shared.lock().map_err(|_| anyhow!("the pane list is unavailable"))?;
        let pane = host.panes.get(&key).ok_or_else(|| anyhow!("that pane is gone"))?;
        let kind = pane.agent.ok_or_else(|| anyhow!("only an agent pane can be handed off"))?;
        if !kind.can_hand_off() || !agent::of(&to).can_hand_off() {
            bail!("handing off is only available between Claude Code accounts");
        }
        let id = pane.current_session().ok_or_else(|| anyhow!("this pane has not reported its session"))?;
        let spec = OpenSpec { key: new_key, account: to.clone(), project: Some(pane.project.clone()), worktree: pane.worktree.clone(), cols, rows, ..Default::default() };
        let fallback = pane.worktree.as_ref().map_or_else(|| pane.project.clone(), |w| w.path.clone());
        (pane.account.clone(), id, spec, fallback)
    };
    // "use": the account's own copy is the same, so it is used as it is.
    let copied = if conflict == "use" { None } else { Some(handoff::copy_session_with(&from, &to, &id, crate::data::conflict_of(conflict))?) };
    let (copy, id, stripped) = match &copied {
        Some(c) => (c.target.clone(), c.id.clone(), c.stripped),
        None => (
            umbr::session::find_in_profile_dir(&umbr::paths::profile_dir(&to), &id).ok_or_else(|| anyhow!("that session is no longer in {to}"))?,
            id,
            0,
        ),
    };
    // Claude finds a session by the folder it started in.
    let dir = sessions::started_folder(&copy)
        .map(|d| PathBuf::from(d.replace('/', std::path::MAIN_SEPARATOR_STR)))
        .filter(|d| d.is_dir())
        .unwrap_or(fallback);
    spec.resume = Some(id);
    match start(app, shared, &spec, dir, None) {
        Ok(info) => {
            if let Ok(mut host) = shared.lock() {
                host.panes.remove(&key);
            }
            Ok((info, stripped))
        }
        Err(e) => {
            // Left behind, the copy would block the next attempt, and leave
            // the other account holding part of a session.
            if let Some(copied) = copied {
                copied.undo();
            }
            Err(e)
        }
    }
}
