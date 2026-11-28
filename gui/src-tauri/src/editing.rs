//! Commands for the transcript editor and for copying plugins, skills and MCP
//! servers between accounts. The editing itself is cpit's own (`transcript`).
//!
//! One session is open at a time. Each open gets a number, which every later
//! command hands back: a page that has moved on cannot change another session.

use crate::host::Shared;
use claude_cockpit::agent::{self, Agent};
use claude_cockpit::transcript::{Block, CutInfo, DeleteInfo, Editor, View};
use claude_cockpit::{session, sync};
use serde::Serialize;
use std::sync::Mutex;
use tauri::State;

type Answer<T> = Result<T, String>;
type Key = (usize, usize);

#[derive(Default)]
pub struct Editing(Mutex<Option<Open>>);

struct Open {
    token: u64,
    account: String,
    id: String,
    editor: Editor,
}

/// Runs `f` on the session opened as `token`.
fn with<T>(editing: &State<'_, Editing>, token: u64, f: impl FnOnce(&mut Open) -> Answer<T>) -> Answer<T> {
    let mut slot = editing.0.lock().map_err(|_| "the editor is unavailable".to_string())?;
    match slot.as_mut().filter(|open| open.token == token) {
        Some(open) => f(open),
        None => Err("that session is no longer open in the editor".to_string()),
    }
}

#[derive(Serialize)]
pub struct Opened {
    token: u64,
    view: View,
}

#[tauri::command(async)]
pub fn editor_open(account: String, id: String, editing: State<'_, Editing>) -> Answer<Opened> {
    if agent::of(&account) != Agent::Claude {
        return Err("only Claude Code sessions can be edited".to_string());
    }
    let file = session::session_file_path(&account, &id).ok_or("that session is gone")?;
    let editor = Editor::open(&file, &id).map_err(|e| format!("cannot open the session: {e}"))?;
    let view = editor.view();
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let token = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *editing.0.lock().map_err(|_| "the editor is unavailable".to_string())? = Some(Open { token, account, id, editor });
    Ok(Opened { token, view })
}

#[tauri::command(async)]
pub fn editor_close(token: u64, editing: State<'_, Editing>) {
    if let Ok(mut slot) = editing.0.lock() {
        if slot.as_ref().is_some_and(|open| open.token == token) {
            *slot = None;
        }
    }
}

#[tauri::command(async)]
pub fn editor_match(token: u64, filter: String, editing: State<'_, Editing>) -> Answer<Vec<usize>> {
    with(&editing, token, |open| Ok(open.editor.matching(&filter)))
}

#[tauri::command(async)]
pub fn editor_block(token: u64, key: Key, whole: bool, editing: State<'_, Editing>) -> Answer<Block> {
    with(&editing, token, |open| open.editor.block(key, whole))
}

#[tauri::command(async)]
pub fn editor_edit(token: u64, key: Key, body: String, whole: bool, editing: State<'_, Editing>) -> Answer<View> {
    with(&editing, token, |open| open.editor.edit(key, &body, whole).map(|()| open.editor.view()))
}

#[tauri::command(async)]
pub fn editor_delete_info(token: u64, keys: Vec<Key>, editing: State<'_, Editing>) -> Answer<DeleteInfo> {
    with(&editing, token, |open| open.editor.delete_info(&keys))
}

#[tauri::command(async)]
pub fn editor_delete(token: u64, keys: Vec<Key>, editing: State<'_, Editing>) -> Answer<View> {
    with(&editing, token, |open| open.editor.delete(&keys).map(|()| open.editor.view()))
}

#[tauri::command(async)]
pub fn editor_cut_info(token: u64, turn: usize, editing: State<'_, Editing>) -> Answer<CutInfo> {
    with(&editing, token, |open| Ok(open.editor.cut_info(turn)))
}

#[tauri::command(async)]
pub fn editor_cut(token: u64, turn: usize, editing: State<'_, Editing>) -> Answer<View> {
    with(&editing, token, |open| open.editor.cut(turn).map(|()| open.editor.view()))
}

#[tauri::command(async)]
pub fn editor_fork(token: u64, turn: usize, editing: State<'_, Editing>) -> Answer<String> {
    with(&editing, token, |open| open.editor.fork(turn).map_err(|e| format!("fork failed: {e}")))
}

#[tauri::command(async)]
pub fn editor_undo(token: u64, editing: State<'_, Editing>) -> Answer<View> {
    with(&editing, token, |open| open.editor.undo().map(|()| open.editor.view()))
}

#[derive(Serialize)]
pub struct Saved {
    backup: String,
    view: View,
}

#[tauri::command(async)]
pub fn editor_save(token: u64, editing: State<'_, Editing>, shared: State<'_, Shared>) -> Answer<Saved> {
    with(&editing, token, |open| {
        // Held while saving, so no pane can open it in between.
        let host = shared.lock().map_err(|_| "the pane list is unavailable".to_string())?;
        if let Some(place) = host.in_use(&open.account, Some(&open.id)) {
            return Err(format!("this session is open in {place}, which would write over your changes. Close it there first, or fork instead."));
        }
        let backup = open.editor.save()?;
        Ok(Saved { backup, view: open.editor.view() })
    })
}

// ------------------------------------------------------------------- syncing

#[derive(Serialize)]
pub struct Items {
    plugins: Vec<String>,
    skills: Vec<String>,
    mcp: Vec<String>,
}

fn claude_account(name: &str) -> Answer<()> {
    claude_cockpit::profiles::get_profile(name).map_err(|e| e.to_string())?;
    if agent::of(name) != Agent::Claude {
        return Err("only Claude Code accounts can be synced".to_string());
    }
    Ok(())
}

/// What `account` has that can be copied to another.
#[tauri::command(async)]
pub fn sync_items(account: String) -> Answer<Items> {
    claude_account(&account)?;
    let found = sync::profile_inventory(&account);
    Ok(Items { plugins: found.plugins, skills: found.skills, mcp: found.mcp })
}

/// Copies the chosen items; an empty list of a kind leaves that kind alone.
#[tauri::command(async)]
pub fn sync_accounts(from: String, to: String, plugins: Vec<String>, skills: Vec<String>, mcp: Vec<String>, shared: State<'_, Shared>) -> Answer<()> {
    claude_account(&from)?;
    claude_account(&to)?;
    let host = shared.lock().map_err(|_| "the pane list is unavailable".to_string())?;
    if let Some(place) = host.in_use(&to, None) {
        return Err(format!("{to} has panes open in {place}; close them first, as Claude Code writes the same settings"));
    }
    let chosen = |names: Vec<String>| (!names.is_empty()).then_some(sync::Selection::Some(names));
    let spec = sync::SyncSpec { plugins: chosen(plugins), skills: chosen(skills), mcp: chosen(mcp) };
    sync::sync_profiles(&from, &to, spec).map_err(|e| e.to_string())
}
