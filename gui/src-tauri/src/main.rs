// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod data;
mod editing;
mod host;
mod visual;

use umbr::manage;

use host::{Host, OpenSpec, PaneInfo, Shared, Tick, View};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};

/// Errors reach the page as text.
type Answer<T> = Result<T, String>;

fn text<T>(result: anyhow::Result<T>) -> Answer<T> {
    result.map_err(|e| e.to_string())
}

fn lock<'a>(shared: &'a State<'_, Shared>) -> Answer<std::sync::MutexGuard<'a, Host>> {
    shared.lock().map_err(|_| "the pane list is unavailable".to_string())
}

#[derive(serde::Serialize)]
struct About {
    cwd: String,
    version: &'static str,
}

#[tauri::command]
fn about(shared: State<'_, Shared>) -> Answer<About> {
    Ok(About { cwd: lock(&shared)?.cwd.display().to_string(), version: env!("CARGO_PKG_VERSION") })
}

// Commands marked `async` run off the window's thread, so reading many
// session files never freezes it.

#[tauri::command(async)]
fn accounts() -> Answer<Vec<data::Account>> {
    text(data::accounts())
}

#[tauri::command(async)]
fn agents() -> Vec<data::AgentChoice> {
    data::agents()
}

#[tauri::command(async)]
fn add_account(name: String, agent: String, use_existing: bool) -> Answer<()> {
    text(data::add_account(&name, &agent, use_existing))
}

#[tauri::command(async)]
fn copy_session(from: String, to: String, id: String, conflict: String) -> Answer<(usize, String)> {
    text(data::copy_session(&from, &to, &id, &conflict))
}

#[tauri::command(async)]
fn handoff_compare(from: String, to: String, id: String) -> Answer<Option<data::Compared>> {
    text(data::handoff_compare(&from, &to, &id))
}

#[tauri::command(async)]
fn handoff_targets(from: String) -> Answer<Vec<String>> {
    text(data::handoff_targets(&from))
}

#[tauri::command(async)]
fn folders(account: String, shared: State<'_, Shared>) -> Answer<Vec<data::Folder>> {
    let cwd = lock(&shared)?.cwd.clone();
    Ok(data::folders(&account, &cwd))
}

#[tauri::command(async)]
fn folder_sessions(account: String, folder: String) -> Vec<data::Session> {
    data::folder_sessions(&account, &folder)
}

#[tauri::command(async)]
fn all_sessions() -> Answer<Vec<data::Session>> {
    text(data::all_sessions())
}

#[tauri::command(async)]
fn session_dir(account: String, id: String) -> Option<String> {
    data::session_dir(&account, &id)
}

#[tauri::command(async)]
fn transcript(account: String, id: String) -> Vec<data::Message> {
    data::transcript(&account, &id)
}

#[tauri::command(async)]
fn complete_dir(input: String, shared: State<'_, Shared>) -> Answer<Vec<String>> {
    let cwd = lock(&shared)?.cwd.clone();
    Ok(data::complete_dir(&input, &cwd))
}

#[tauri::command(async)]
fn repo(dir: String) -> Option<data::Repo> {
    data::repo(&dir)
}

#[tauri::command(async)]
fn rename_session(account: String, id: String, title: String) -> Answer<()> {
    text(manage::rename_session(&account, &id, &title))
}

#[tauri::command(async)]
fn clone_session(account: String, id: String) -> Answer<String> {
    text(manage::clone_session(&account, &id))
}

#[tauri::command(async)]
fn delete_session(account: String, id: String, shared: State<'_, Shared>) -> Answer<()> {
    // Held while deleting, so no pane can open it in between.
    let host = lock(&shared)?;
    if let Some(place) = host.in_use(&account, Some(&id)) {
        return Err(format!("that session is open in {place}; close it there first"));
    }
    text(manage::delete_session(&account, &id))
}

#[tauri::command(async)]
fn remove_account(name: String, typed: String, shared: State<'_, Shared>) -> Answer<()> {
    if typed != name {
        return Err("the name typed does not match".to_string());
    }
    let host = lock(&shared)?;
    if let Some(place) = host.in_use(&name, None) {
        return Err(format!("that account has panes open in {place}; close them first"));
    }
    text(umbr::profiles::remove_profile(&name).map(|_| ()))
}

#[tauri::command(async)]
fn account_folders() -> Answer<Vec<data::AccountFolder>> {
    text(data::account_folders())
}

#[tauri::command(async)]
fn notify_mode() -> &'static str {
    umbr::settings::notify_mode().label()
}

#[tauri::command(async)]
fn set_notify_mode(on: bool) {
    use umbr::settings::NotifyMode;
    umbr::settings::set_notify_mode(if on { NotifyMode::Toast } else { NotifyMode::Off });
}

#[tauri::command(async)]
fn memory_files(account: String, dir: String) -> Answer<Vec<manage::MemoryFile>> {
    text(manage::memory_files(&account, std::path::Path::new(&dir)))
}

#[tauri::command(async)]
fn read_memory(account: String, dir: String, id: String) -> Answer<manage::Opened> {
    text(manage::read_memory(&account, std::path::Path::new(&dir), &id))
}

#[tauri::command(async)]
fn write_memory(account: String, dir: String, id: String, body: String, version: String) -> Answer<String> {
    text(manage::write_memory(&account, std::path::Path::new(&dir), &id, &body, &version))
}

#[tauri::command(async)]
fn prompt_tree(account: String, id: String) -> Answer<umbr::prompttree::Tree> {
    text(umbr::prompttree::of_session(&account, &id))
}

#[tauri::command(async)]
fn tree_stamp(account: String, id: String) -> Answer<String> {
    text(umbr::branch::stamp(&account, &id))
}

#[tauri::command(async)]
fn branch_session(account: String, id: String, node: String, cut: umbr::branch::Cut) -> Answer<umbr::branch::Branched> {
    text(umbr::branch::branch(&account, &id, &node, cut))
}

#[tauri::command(async)]
fn git_overview(dir: String) -> Answer<umbr::gitview::Overview> {
    text(umbr::gitview::overview(std::path::Path::new(&dir)))
}

#[tauri::command(async)]
fn git_files(repo: String, id: String) -> Answer<Vec<umbr::gitview::FileChange>> {
    text(umbr::gitview::files(std::path::Path::new(&repo), &id))
}

#[tauri::command(async)]
fn git_diff(repo: String, id: String, path: String) -> Answer<String> {
    text(umbr::gitview::diff(std::path::Path::new(&repo), &id, &path))
}

#[tauri::command(async)]
fn saved_layout() -> Option<data::SavedLayout> {
    data::saved_layout()
}

#[tauri::command(async)]
fn restore_plan(path: String, shared: State<'_, Shared>) -> Answer<data::RestorePlan> {
    let plan = text(data::restore_plan(&path))?;
    text(lock(&shared)?.claim(std::path::Path::new(&path)))?;
    Ok(plan)
}

#[tauri::command(async)]
fn discard_layout(path: String) {
    umbr::workspace::discard(std::path::Path::new(&path));
}

#[tauri::command(async)]
fn open_pane(spec: OpenSpec, app: AppHandle, shared: State<'_, Shared>) -> Answer<PaneInfo> {
    text(host::open(&app, shared.inner(), spec))
}

#[tauri::command(async)]
fn hand_off(key: u32, to: String, new_key: u32, cols: u16, rows: u16, conflict: String, app: AppHandle, shared: State<'_, Shared>) -> Answer<(PaneInfo, usize)> {
    text(host::hand_off(&app, shared.inner(), key, to, new_key, cols, rows, &conflict))
}

// Input and resizing stay on one thread, so keystrokes keep their order.

#[tauri::command]
fn write_pane(key: u32, data: String, typed: bool, shared: State<'_, Shared>) -> Answer<()> {
    lock(&shared)?.write(key, &data, typed);
    Ok(())
}

#[tauri::command]
fn resize_pane(key: u32, cols: u16, rows: u16, shared: State<'_, Shared>) -> Answer<()> {
    lock(&shared)?.resize(key, cols, rows);
    Ok(())
}

#[tauri::command(async)]
fn worktree_status(key: u32, shared: State<'_, Shared>) -> Answer<Option<(String, usize, usize)>> {
    Ok(lock(&shared)?.worktree_status(key))
}

#[tauri::command(async)]
fn close_pane(key: u32, remove_worktree: bool, shared: State<'_, Shared>) -> Answer<Option<String>> {
    Ok(lock(&shared)?.close(key, remove_worktree))
}

#[tauri::command(async)]
fn tick(view: View, shared: State<'_, Shared>) -> Answer<Tick> {
    Ok(lock(&shared)?.tick(view))
}

#[tauri::command(async)]
fn shut_down(view: View, shared: State<'_, Shared>) -> Answer<()> {
    lock(&shared)?.shut_down(Some(view));
    Ok(())
}

/// `--dir <folder>`, else the folder the app was started in; a start from the
/// system folder (a shortcut without a working directory) means home.
fn start_folder(args: &[String]) -> PathBuf {
    let given = args.iter().position(|a| a == "--dir").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let here = given.or_else(|| std::env::current_dir().ok()).filter(|d| d.is_dir());
    let system = |d: &PathBuf| d.to_string_lossy().to_lowercase().contains("\\windows\\system32");
    here.filter(|d| !system(d))
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Hooks and the statusline run whichever umbr program started the agent,
    // and that may be this one.
    match args.first().map(String::as_str) {
        Some("session-track") => return umbr::workspace::track_from_stdin(),
        Some("statusline") => return umbr::statusline::main(),
        _ => {}
    }
    let cwd = start_folder(&args);
    // New panes and project lookups work from this folder.
    let _ = std::env::set_current_dir(&cwd);
    let shared: Shared = Arc::new(Mutex::new(Host::new(cwd)));

    let nudges = shared.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(mut host) = nudges.lock() {
            host.send_due_nudges();
        }
    });

    let on_exit = shared.clone();
    tauri::Builder::default()
        .manage(shared)
        .manage(editing::Editing::default())
        .manage(visual::Running::default())
        .manage(visual::Checking::default())
        .invoke_handler(tauri::generate_handler![
            about, accounts, agents, add_account, copy_session, handoff_compare, handoff_targets, folders, folder_sessions, all_sessions, session_dir, transcript, complete_dir, repo,
            saved_layout, rename_session, clone_session, delete_session, remove_account, account_folders, notify_mode, set_notify_mode, memory_files, read_memory, write_memory, prompt_tree, tree_stamp, branch_session, git_overview, git_files, git_diff, restore_plan, discard_layout, open_pane, hand_off, write_pane, resize_pane, worktree_status, close_pane, tick, shut_down,
            editing::editor_open, editing::editor_close, editing::editor_match, editing::editor_block, editing::editor_edit, editing::editor_delete_info,
            editing::editor_delete, editing::editor_cut_info, editing::editor_cut, editing::editor_fork, editing::editor_undo, editing::editor_save,
            editing::sync_items, editing::sync_accounts,
            visual::map_scan, visual::map_changes, visual::docs_plan, visual::docs_write, visual::rules_report, visual::rules_put, visual::rules_delete,
            visual::rules_review, visual::rules_approve, visual::rules_run, visual::rules_running, visual::rules_cancel,
            visual::flows_list, visual::flows_create, visual::flows_save, visual::flows_review, visual::flows_layout, visual::map_order,
            visual::models_tools, visual::models_install, visual::models_check, visual::models_running, visual::models_cancel
        ])
        .build(tauri::generate_context!())
        .expect("could not start the window")
        .run(move |app, event| {
            // However the app ends, no pane's program is left running.
            if matches!(event, tauri::RunEvent::Exit) {
                // Nor a rule's test or a model check: give them a moment to end.
                let tested = app.state::<visual::Running>().stop();
                if app.state::<visual::Checking>().stop() || tested {
                    std::thread::sleep(Duration::from_millis(1500));
                }
                if let Ok(mut host) = on_exit.lock() {
                    host.shut_down(None);
                }
            }
        });
}
