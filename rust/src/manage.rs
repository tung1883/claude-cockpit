//! Changes the app can make to what cpit keeps: renaming, cloning and deleting
//! sessions, and editing the instruction and memory files agents read.
//!
//! A file to edit is named by an id from `memory_files`, never by a path, and
//! is saved only if it is still what was read: an agent may be writing its
//! memory while it is open in the editor.

use crate::agent::{self, Agent};
use crate::{session, sessions};
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The largest file the editor opens or saves.
const MAX_BYTES: usize = 1_000_000;
/// The version of a file that does not exist yet.
const MISSING: &str = "missing";

fn claude_session(account: &str, id: &str) -> Result<PathBuf> {
    if agent::of(account) != Agent::Claude {
        bail!("only Claude Code sessions can be changed; other agents keep their own index of them");
    }
    session::session_file_path(account, id).ok_or_else(|| anyhow!("that session is gone"))
}

/// Sets a session's title, as Claude does: one more line in its transcript.
/// An empty title goes back to the automatic one.
pub fn rename_session(account: &str, id: &str, title: &str) -> Result<()> {
    let file = claude_session(account, id)?;
    let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
    let entry = serde_json::json!({ "type": "custom-title", "customTitle": title });
    let ends_with_newline = std::fs::read(&file)?.last().map_or(true, |&b| b == b'\n');
    let mut f = std::fs::OpenOptions::new().append(true).open(&file)?;
    writeln!(f, "{}{entry}", if ends_with_newline { "" } else { "\n" })?;
    Ok(())
}

/// A copy of a session under a new id.
pub fn clone_session(account: &str, id: &str) -> Result<String> {
    let file = claude_session(account, id)?;
    let new = uuid::Uuid::new_v4().to_string();
    std::fs::copy(&file, file.with_file_name(format!("{new}.jsonl")))?;
    crate::layout::invalidate_stats();
    Ok(new)
}

/// Deletes a session and what belongs to it. There is no undo.
pub fn delete_session(account: &str, id: &str) -> Result<()> {
    let file = claude_session(account, id)?;
    let modified = std::fs::metadata(&file)?.modified()?;
    let target = session::SessionFile { id: id.to_string(), file, modified };
    session::delete_session(&agent::home(account), &target)?;
    sessions::forget(&target.file);
    Ok(())
}

#[derive(Serialize, Debug, Clone)]
pub struct MemoryFile {
    pub id: String,
    /// "Account" (every project of this account), "Project" (the repository,
    /// shared by every account) or "Memory" (what Claude wrote for itself).
    pub group: &'static str,
    pub label: String,
    pub path: String,
    pub exists: bool,
}

/// The folder Claude Code keeps a project's data under: its path with every
/// other character turned into a dash.
fn project_key(root: &Path) -> String {
    root.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn plain_memory_name(name: &str) -> bool {
    name.ends_with(".md") && !name.starts_with('.') && !name.contains("..") && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn entry(id: &str, group: &'static str, label: &str, path: PathBuf) -> MemoryFile {
    MemoryFile { id: id.to_string(), group, label: label.to_string(), exists: path.is_file(), path: path.display().to_string() }
}

/// The files that shape what `account` is told when it works in `dir`.
fn files_in(kind: Agent, home: &Path, root: &Path) -> Vec<MemoryFile> {
    let instructions = if kind == Agent::Claude { "CLAUDE.md" } else { "AGENTS.md" };
    let mut out = vec![entry("account:instructions", "Account", instructions, home.join(instructions))];
    if kind == Agent::Claude {
        out.push(entry("account:prompt", "Account", "System prompt (cpit)", home.join(".cockpit-system-prompt.md")));
    }
    out.push(entry("project:instructions", "Project", instructions, root.join(instructions)));
    if kind == Agent::Claude {
        out.push(entry("project:prompt", "Project", "System prompt (cpit)", root.join(".cockpit-system-prompt.md")));
        let memory = home.join("projects").join(project_key(root)).join("memory");
        let mut names: Vec<String> = std::fs::read_dir(&memory)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| plain_memory_name(n))
            .collect();
        // The index first.
        names.sort_by_key(|n| (n != "MEMORY.md", n.to_lowercase()));
        out.extend(names.iter().map(|n| entry(&format!("memory:{n}"), "Memory", n, memory.join(n))));
    }
    out
}

pub fn memory_files(account: &str, dir: &Path) -> Result<Vec<MemoryFile>> {
    crate::profiles::get_profile(account)?;
    if !dir.is_dir() {
        bail!("folder {} does not exist", dir.display());
    }
    Ok(files_in(agent::of(account), &agent::home(account), &crate::notes::project_root(dir)))
}

fn version(bytes: &[u8]) -> String {
    Sha1::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Serialize, Debug)]
pub struct Opened {
    pub text: String,
    /// What was read, to be handed back when saving.
    pub version: String,
}

fn read_file(path: &Path) -> Result<Opened> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Opened { text: String::new(), version: MISSING.to_string() }),
        Err(e) => return Err(e.into()),
    };
    if bytes.len() > MAX_BYTES {
        bail!("{} is too large to edit here", path.display());
    }
    let version = version(&bytes);
    let text = String::from_utf8(bytes).map_err(|_| anyhow!("{} is not text", path.display()))?;
    Ok(Opened { text, version })
}

/// Saves `text` over the file read as `expected`, whole or not at all. Line
/// endings stay as the file had them. Returns the new version.
fn write_file(path: &Path, text: &str, expected: &str) -> Result<String> {
    if text.len() > MAX_BYTES {
        bail!("too large to save");
    }
    let current = match std::fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let found = current.as_deref().map_or_else(|| MISSING.to_string(), version);
    if found != expected {
        bail!("the file changed on disk since you opened it, so it was not overwritten. Reload to see the new text.");
    }
    let crlf = current.as_deref().is_some_and(|b| b.windows(2).any(|w| w == b"\r\n"));
    let unix = text.replace("\r\n", "\n");
    let body = if crlf { unix.replace('\n', "\r\n") } else { unix };
    let parent = path.parent().ok_or_else(|| anyhow!("that file has no folder"))?;
    std::fs::create_dir_all(parent)?;
    let partial = parent.join(format!(".cockpit-save-{}", uuid::Uuid::new_v4().simple()));
    std::fs::write(&partial, &body)?;
    if let Err(e) = std::fs::rename(&partial, path) {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    Ok(version(body.as_bytes()))
}

fn path_of(account: &str, dir: &Path, id: &str) -> Result<PathBuf> {
    let listed = memory_files(account, dir)?.into_iter().find(|f| f.id == id);
    listed.map(|f| PathBuf::from(f.path)).ok_or_else(|| anyhow!("no such file"))
}

pub fn read_memory(account: &str, dir: &Path, id: &str) -> Result<Opened> {
    read_file(&path_of(account, dir, id)?)
}

pub fn write_memory(account: &str, dir: &Path, id: &str, text: &str, expected: &str) -> Result<String> {
    write_file(&path_of(account, dir, id)?, text, expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cockpit-manage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_save_never_overwrites_a_change_made_meanwhile() {
        let dir = temp("save");
        let file = dir.join("new/CLAUDE.md");
        let opened = read_file(&file).unwrap();
        assert_eq!((opened.text.as_str(), opened.version.as_str()), ("", MISSING));
        let v1 = write_file(&file, "one\n", &opened.version).unwrap();
        // Someone else writes it.
        std::fs::write(&file, "theirs\n").unwrap();
        assert!(write_file(&file, "mine\n", &v1).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
        // Deleted meanwhile counts as changed too; creating over it does not.
        let read = read_file(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(write_file(&file, "mine\n", &read.version).is_err());
        assert!(!file.exists());
        assert_eq!(std::fs::read_dir(dir.join("new")).unwrap().count(), 0, "no partial files left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn line_endings_are_kept_and_binary_files_refused() {
        let dir = temp("crlf");
        let file = dir.join("a.md");
        std::fs::write(&file, "a\r\nb\r\n").unwrap();
        let opened = read_file(&file).unwrap();
        let v = write_file(&file, "a\nB\n", &opened.version).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"a\r\nB\r\n");
        assert_eq!(read_file(&file).unwrap().version, v);
        std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_file(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_listed_files_can_be_named() {
        let dir = temp("list");
        let (home, root) = (dir.join("home"), dir.join("repo"));
        let memory = home.join("projects").join(project_key(&root)).join("memory");
        std::fs::create_dir_all(&memory).unwrap();
        for name in ["zebra.md", "MEMORY.md", ".hidden.md", "notes.txt"] {
            std::fs::write(memory.join(name), "x").unwrap();
        }
        let ids: Vec<String> = files_in(Agent::Claude, &home, &root).into_iter().map(|f| f.id).collect();
        assert_eq!(ids, ["account:instructions", "account:prompt", "project:instructions", "project:prompt", "memory:MEMORY.md", "memory:zebra.md"]);
        let codex: Vec<String> = files_in(Agent::Codex, &home, &root).into_iter().map(|f| f.label).collect();
        assert_eq!(codex, ["AGENTS.md", "AGENTS.md"]);
        assert!(!plain_memory_name("../x.md") && !plain_memory_name("a/b.md") && plain_memory_name("a-b_c.md"));
        assert_eq!(project_key(Path::new("C:\\Users\\me\\my_app.v2")), "C--Users-me-my-app-v2");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
