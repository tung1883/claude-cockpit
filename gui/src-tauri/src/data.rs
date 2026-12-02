//! What the page shows: accounts, folders, sessions and saved layouts, read
//! with umbr's own code.

use anyhow::{anyhow, Result};
use umbr::agent::{self, Agent};
use umbr::sidebar::Mode;
use umbr::workspace::{self, Start};
use umbr::{dirpick, launch, profiles, quota, session, session_label, sessions, worktree};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Newest sessions listed across all accounts.
const MAX_SESSIONS: usize = 300;
/// Newest messages shown in a session preview, and the longest each gets.
const MAX_TURNS: usize = 80;
const MAX_TURN_CHARS: usize = 4000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    five: Option<f64>,
    seven: Option<f64>,
    text: String,
    limited: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    name: String,
    agent: &'static str,
    agent_title: &'static str,
    sessions: usize,
    age: String,
    usage: Option<Usage>,
    can_hand_off: bool,
    reports_usage: bool,
    installed: bool,
}

pub fn accounts() -> Result<Vec<Account>> {
    Ok(profiles::list_profiles()?
        .into_iter()
        .map(|p| {
            let stat = umbr::layout::account_stat(&p.name);
            let usage = quota::load(&p.name).map(|q| Usage {
                // A window whose reset time has passed counts as empty.
                five: q.five_pct.filter(|_| q.five_resets_at.map_or(true, |t| t > now_secs())),
                seven: q.seven_pct.filter(|_| q.seven_resets_at.map_or(true, |t| t > now_secs())),
                text: quota::describe(&q),
                limited: quota::is_exhausted(&q),
            });
            Account {
                agent: p.agent.id(),
                agent_title: p.agent.title(),
                sessions: stat.count,
                age: stat.age,
                usage,
                can_hand_off: p.agent.can_hand_off(),
                reports_usage: p.agent.reports_usage(),
                installed: launch::installed(p.agent),
                name: p.name,
            }
        })
        .collect())
}

fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Where an agent already keeps a login on this machine.
fn existing_home(kind: Agent) -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)?;
    let dir = match kind {
        Agent::Codex => home.join(".codex"),
        Agent::Pi => home.join(".pi").join("agent"),
        Agent::Claude => return None,
    };
    dir.is_dir().then_some(dir)
}

#[derive(Serialize)]
pub struct AgentChoice {
    id: &'static str,
    title: &'static str,
    installed: bool,
    existing: Option<String>,
}

pub fn agents() -> Vec<AgentChoice> {
    Agent::ALL
        .into_iter()
        .map(|a| AgentChoice { id: a.id(), title: a.title(), installed: launch::installed(a), existing: existing_home(a).map(|d| d.display().to_string()) })
        .collect()
}

pub fn add_account(name: &str, kind: &str, use_existing: bool) -> Result<()> {
    let kind = Agent::parse(kind).ok_or_else(|| anyhow!("unknown agent"))?;
    let home = if use_existing { Some(existing_home(kind).ok_or_else(|| anyhow!("no existing {} folder was found", kind.title()))?) } else { None };
    profiles::create_agent_account(name.trim(), kind, home.as_deref())?;
    Ok(())
}

/// What the other account holds of a session, when it holds one.
#[derive(Serialize)]
pub struct Compared {
    /// "same", "older", "newer", "diverged" or "unrelated": how the one there
    /// compares with this.
    relation: &'static str,
    text: String,
}

pub fn handoff_compare(from: &str, to: &str, id: &str) -> Result<Option<Compared>> {
    use umbr::handoff::Relation;
    Ok(umbr::handoff::compare(from, to, id)?.map(|e| Compared {
        relation: match e.relation {
            Relation::Same => "same",
            Relation::SourceNewer { .. } => "older",
            Relation::TargetNewer { .. } => "newer",
            Relation::Diverged { .. } => "diverged",
            Relation::Unrelated => "unrelated",
        },
        text: e.describe(to),
    }))
}

/// What to do about a session the account has already: "replace", "new", or
/// anything else to refuse.
pub fn conflict_of(name: &str) -> umbr::handoff::Conflict {
    match name {
        "replace" => umbr::handoff::Conflict::Replace,
        "new" => umbr::handoff::Conflict::CopyAsNew,
        _ => umbr::handoff::Conflict::Refuse,
    }
}

/// Copies a session to another account, for resuming there. Returns how many
/// thinking blocks had to be left out, and the id the copy has.
pub fn copy_session(from: &str, to: &str, id: &str, conflict: &str) -> Result<(usize, String)> {
    if !agent::of(from).can_hand_off() || !agent::of(to).can_hand_off() {
        return Err(anyhow!("handing off is only available between Claude Code accounts"));
    }
    let copied = umbr::handoff::copy_session_with(from, to, id, conflict_of(conflict))?;
    Ok((copied.stripped, copied.id.clone()))
}

#[derive(Serialize)]
pub struct AccountFolder {
    name: String,
    agent: &'static str,
    folder: String,
    /// The account uses a folder umbr did not make, which removing it keeps.
    external: bool,
}

pub fn account_folders() -> Result<Vec<AccountFolder>> {
    Ok(profiles::list_profiles()?
        .into_iter()
        .map(|p| AccountFolder { folder: agent::home(&p.name).display().to_string(), external: p.home.is_some(), agent: p.agent.title(), name: p.name })
        .collect())
}

/// Accounts a session of `from` can be copied to, the most headroom first.
pub fn handoff_targets(from: &str) -> Result<Vec<String>> {
    let mut targets: Vec<(f64, String)> = profiles::list_profiles()?
        .into_iter()
        .filter(|p| p.name != from && p.agent.can_hand_off())
        .map(|p| (quota::load(&p.name).map_or(f64::MAX, |q| quota::usage(&q)), p.name))
        .collect();
    targets.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(targets.into_iter().map(|t| t.1).collect())
}

#[derive(Serialize)]
pub struct Folder {
    path: String,
    label: String,
    current: bool,
    sessions: usize,
}

fn native(path: &str) -> PathBuf {
    PathBuf::from(path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

fn same_folder(a: &str, b: &str) -> bool {
    sessions::same_path(&sessions::norm_path(a), &sessions::norm_path(b))
}

/// The current folder, then the account's project folders, newest first.
pub fn folders(account: &str, cwd: &Path) -> Vec<Folder> {
    let groups = session::grouped_sessions(account);
    let here = cwd.display().to_string();
    let folder = |path: String, current, count| Folder { label: sessions::short_path(&sessions::norm_path(&path)), path, current, sessions: count };
    let mine = groups.iter().find(|g| same_folder(&g.folder, &here)).map_or(0, |g| g.sessions.len());
    let mut rows = vec![folder(here.clone(), true, mine)];
    for g in &groups {
        if !same_folder(&g.folder, &here) && g.folder != "(unknown project)" && native(&g.folder).is_dir() {
            rows.push(folder(native(&g.folder).display().to_string(), false, g.sessions.len()));
        }
    }
    rows
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    account: String,
    agent: &'static str,
    id: String,
    title: String,
    folder: String,
    age: String,
    modified: u64,
}

fn describe(account: &str, kind: Agent, file: &session::SessionFile) -> Session {
    let (name, summary) = session::session_preview(&file.file);
    let folder = sessions::started_folder(&file.file).unwrap_or_default();
    Session {
        account: account.to_string(),
        agent: kind.id(),
        title: session_label(file, &name, &summary),
        folder: sessions::short_path(&folder),
        id: file.id.clone(),
        age: session::relative_age(Some(file.modified)),
        modified: file.modified.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
    }
}

pub fn folder_sessions(account: &str, folder: &str) -> Vec<Session> {
    let kind = agent::of(account);
    let rows = session::grouped_sessions(account)
        .iter()
        .find(|g| same_folder(&g.folder, folder))
        .map(|g| g.sessions.iter().take(100).map(|f| describe(account, kind, f)).collect())
        .unwrap_or_default();
    session::flush_preview_cache();
    rows
}

/// The newest sessions of every account.
pub fn all_sessions() -> Result<Vec<Session>> {
    let mut files: Vec<(String, Agent, session::SessionFile)> = Vec::new();
    for p in profiles::list_profiles()? {
        files.extend(session::session_files(&p.name).into_iter().map(|f| (p.name.clone(), p.agent, f)));
    }
    files.sort_by(|a, b| b.2.modified.cmp(&a.2.modified));
    let rows = files.iter().take(MAX_SESSIONS).map(|(account, kind, f)| describe(account, *kind, f)).collect();
    session::flush_preview_cache();
    Ok(rows)
}

/// The folder a resumed session must start in, if it still exists.
pub fn session_dir(account: &str, id: &str) -> Option<String> {
    let file = session::session_file_path(account, id)?;
    let folder = native(&sessions::started_folder(&file)?);
    folder.is_dir().then(|| folder.display().to_string())
}

#[derive(Serialize)]
pub struct Message {
    role: String,
    text: String,
}

pub fn transcript(account: &str, id: &str) -> Vec<Message> {
    let Some(file) = session::session_file_path(account, id) else { return Vec::new() };
    let turns = session::read_transcript(&file);
    let skip = turns.len().saturating_sub(MAX_TURNS);
    turns
        .into_iter()
        .skip(skip)
        .map(|t| {
            let mut text: String = t.text.chars().take(MAX_TURN_CHARS).collect();
            if text.len() < t.text.len() {
                text.push('…');
            }
            Message { role: t.role, text }
        })
        .collect()
}

/// Folders completing what has been typed into a path field.
pub fn complete_dir(input: &str, cwd: &Path) -> Vec<String> {
    let (parent, name) = dirpick::split(input);
    let dir = if parent.is_empty() { cwd.to_path_buf() } else { PathBuf::from(parent) };
    dirpick::matches(&dir, name).into_iter().take(60).map(|n| dirpick::accept(input, &n)).collect()
}

#[derive(Serialize)]
pub struct Repo {
    bases: Vec<String>,
    suggested: String,
}

/// What a new worktree in `dir`'s repository would offer.
pub fn repo(dir: &str) -> Option<Repo> {
    let repo = worktree::repo_root(Path::new(dir))?;
    let base = worktree::default_base(&repo);
    let current = worktree::current_branch(&repo);
    let mut bases = vec![base.clone()];
    if current != "HEAD" && current != base {
        bases.push(current);
    }
    Some(Repo { bases, suggested: worktree::default_name(&worktree::existing_names(&repo), 2) })
}

#[derive(Serialize)]
pub struct SavedLayout {
    path: String,
    description: String,
    age: String,
}

pub fn saved_layout() -> Option<SavedLayout> {
    let saved = workspace::list().into_iter().next()?;
    Some(SavedLayout {
        path: saved.path.display().to_string(),
        description: workspace::describe(&saved.workspace),
        age: session::relative_age(Some(saved.modified)),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restored {
    account: String,
    dir: PathBuf,
    resume: Option<String>,
    fresh_id: Option<String>,
    shell: bool,
    project: PathBuf,
    worktree: Option<umbr::sidebar::WorktreeInfo>,
    mode: &'static str,
}

#[derive(Serialize)]
pub struct RestorePlan {
    panes: Vec<Restored>,
    focus: usize,
    notes: Vec<String>,
}

pub fn restore_plan(path: &str) -> Result<RestorePlan> {
    let saved = workspace::list().into_iter().find(|s| s.path == Path::new(path)).ok_or_else(|| anyhow!("that layout is no longer available"))?;
    let (planned, focus, notes) = workspace::plan(&saved.workspace, &workspace::Disk, || uuid::Uuid::new_v4().to_string());
    let panes = planned
        .into_iter()
        .map(|r| {
            let (resume, fresh_id) = match r.start {
                Start::Resume(id) => (Some(id), None),
                Start::Fresh(id) => (None, Some(id)),
                Start::Shell => (None, None),
            };
            Restored {
                account: r.saved.profile,
                dir: r.dir,
                resume,
                fresh_id,
                shell: r.saved.shell,
                project: r.saved.project,
                worktree: r.saved.worktree,
                mode: match r.saved.mode {
                    Mode::Full => "full",
                    Mode::Hidden => "hidden",
                    Mode::Small => "small",
                },
            }
        })
        .collect();
    Ok(RestorePlan { panes, focus, notes })
}
