//! What a Claude Code session keeps outside its transcript, and taking it along
//! when the session is copied: cloned, branched or forked in the same account,
//! or handed to another.
//!
//! - `projects/<project>/<id>/`: sub-agent transcripts and long tool outputs,
//!   which the transcript names by full path
//! - `file-history/<id>/`: what code rewind restores files from
//! - `tasks/<id>/`: the task list
//! - `projects/<project>/<id>.system-prompt.md`: tayson's prompt for the session
//!
//! A copy with these does not lean on the original, which can be deleted. A
//! copy that fails, or whose next step fails, is taken back: what it made goes,
//! and what was there before it stays.

use std::io;
use std::path::{Path, PathBuf};

/// How much of the session a copy holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// All of it: everything goes along.
    Whole,
    /// Cut at an earlier point: only what the kept lines name goes along, and
    /// not the task list, which is as it stands now rather than at the cut.
    Cut,
}

/// The account folder of a transcript at
/// `<account>/projects/<project>/<id>.jsonl`.
fn account_of(transcript: &Path) -> Option<&Path> {
    let projects = transcript.parent().and_then(Path::parent)?;
    (projects.file_name()? == "projects").then(|| projects.parent()).flatten()
}

/// The ways a transcript can write a session's old folder, each with the same
/// way of writing the new one.
struct Moved(Vec<(String, String)>);

impl Moved {
    fn new(old: &Path, new: &Path) -> Moved {
        // With the system's own separators, which is how Claude writes paths,
        // however these two were put together.
        let (old, new): (PathBuf, PathBuf) = (old.components().collect(), new.components().collect());
        let (old, new) = (old.to_string_lossy().into_owned(), new.to_string_lossy().into_owned());
        // As text inside JSON, once and twice over (JSON held in a string), and
        // with forward slashes. The longest first, as one can contain another.
        let escaped = |s: &str| serde_json::to_string(s).map_or_else(|_| s.to_string(), |q| q[1..q.len() - 1].to_string());
        let slashes = |s: &str| s.replace('\\', "/");
        let mut pairs = vec![(escaped(&escaped(&old)), escaped(&escaped(&new))), (escaped(&old), escaped(&new)), (slashes(&old), slashes(&new))];
        pairs.dedup();
        Moved(pairs)
    }

    fn apply(&self, mut text: String) -> String {
        for (old, new) in &self.0 {
            if text.contains(old.as_str()) {
                text = text.replace(old.as_str(), new);
            }
        }
        text
    }
}

/// Every file under `dir`, as paths relative to it.
fn files_under(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(dir.join(&folder))? {
            let entry = entry?;
            let at = folder.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                folders.push(at);
            } else if entry.file_type()?.is_file() {
                found.push(at);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// What a transcript calls a file kept beside it: a sub-agent's files go by the
/// sub-agent's id, a saved output by its file name.
fn called(file: &Path) -> String {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.strip_prefix("agent-") {
        Some(rest) if file.starts_with("subagents") => rest.split('.').next().unwrap_or_default().to_string(),
        _ => name,
    }
}

/// The files beside a transcript that `text` names, and those that they name.
fn named_in(dir: &Path, files: Vec<PathBuf>, text: &str) -> io::Result<Vec<PathBuf>> {
    let (mut taken, mut left) = (Vec::new(), files);
    let mut unread = vec![text.to_string()];
    while let Some(text) = unread.pop() {
        let (named, rest): (Vec<PathBuf>, Vec<PathBuf>) = left.into_iter().partition(|f| {
            let name = called(f);
            !name.is_empty() && text.contains(&name)
        });
        left = rest;
        for file in &named {
            if file.extension().is_some_and(|e| e == "jsonl") {
                unread.push(String::from_utf8_lossy(&std::fs::read(dir.join(file))?).into_owned());
            }
        }
        taken.extend(named);
    }
    Ok(taken)
}

/// The files and folders a copy made that were not there before it. Undoing
/// removes those and nothing else: a file that was there and got written over
/// stays, as does a folder that is not empty.
#[derive(Debug, Default)]
pub struct Made {
    files: Vec<PathBuf>,
    /// The outermost first.
    folders: Vec<PathBuf>,
}

impl Made {
    /// Makes `dir` with whatever folders above it are missing.
    fn folder(&mut self, dir: &Path) -> io::Result<()> {
        let mut missing = Vec::new();
        let mut at = Some(dir);
        while let Some(d) = at.filter(|d| !d.as_os_str().is_empty() && std::fs::symlink_metadata(d).is_err()) {
            missing.push(d.to_path_buf());
            at = d.parent();
        }
        // Noted first: a folder made before a failure is still this copy's.
        self.folders.extend(missing.into_iter().rev());
        std::fs::create_dir_all(dir)
    }

    /// Writes `file` with `write`, after making its folder.
    fn put(&mut self, file: &Path, write: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            self.folder(dir)?;
        }
        if std::fs::symlink_metadata(file).is_err() {
            self.files.push(file.to_path_buf());
        }
        write()
    }

    /// A copy of the folder `from` at `to`, byte for byte.
    fn tree(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        self.folder(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                self.tree(&entry.path(), &target)?;
            } else {
                self.put(&target, || {
                    // A copy over one marked read-only, as code rewind leaves them.
                    if let Ok(meta) = std::fs::metadata(&target) {
                        let mut permissions = meta.permissions();
                        if permissions.readonly() {
                            #[allow(clippy::permissions_set_readonly_false)]
                            permissions.set_readonly(false);
                            std::fs::set_permissions(&target, permissions)?;
                        }
                    }
                    std::fs::copy(entry.path(), &target).map(drop)
                })?;
            }
        }
        Ok(())
    }

    /// Writes the copy's transcript at `file`, last, so a copy that is there
    /// is a whole one. If that fails, the whole copy is undone.
    pub fn write_transcript(mut self, file: &Path, text: &str) -> io::Result<Made> {
        if std::fs::symlink_metadata(file).is_ok() {
            self.undo();
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} already exists", file.display())));
        }
        let partial = file.with_extension("jsonl.partial");
        let written = self.put(&partial, || std::fs::write(&partial, text)).and_then(|()| std::fs::rename(&partial, file));
        self.files.retain(|f| f != &partial);
        match written {
            Ok(()) => {
                self.files.push(file.to_path_buf());
                Ok(self)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&partial);
                self.undo();
                Err(e)
            }
        }
    }

    /// Takes the copy back.
    pub fn undo(self) {
        for file in self.files.iter().rev() {
            let _ = std::fs::remove_file(file);
            crate::sessions::forget(file);
        }
        // The innermost first; one that is not empty was not only ours.
        for folder in self.folders.iter().rev() {
            let _ = std::fs::remove_dir(folder);
        }
        crate::layout::invalidate_stats();
    }
}

/// Brings along what belongs to the session in `from` for a copy whose
/// transcript will be at `to`, in the same account or another. `text` is the
/// copy's transcript; it is returned with its paths pointing at the copies, to
/// be written with `Made::write_transcript`. `clean` is applied to each
/// sub-agent transcript. If anything fails, what was made is taken back.
pub fn bring_along(from: &Path, to: &Path, text: String, part: Part, clean: impl FnMut(String) -> String) -> io::Result<(String, Made)> {
    let mut made = Made::default();
    match copy_beside(from, to, text, part, clean, &mut made) {
        Ok(text) => Ok((text, made)),
        Err(e) => {
            made.undo();
            Err(e)
        }
    }
}

fn copy_beside(from: &Path, to: &Path, text: String, part: Part, mut clean: impl FnMut(String) -> String, made: &mut Made) -> io::Result<String> {
    let (beside, new_beside) = (from.with_extension(""), to.with_extension(""));
    let moved = Moved::new(&beside, &new_beside);
    if let Some(dir) = to.parent() {
        made.folder(dir)?;
    }
    if beside.is_dir() {
        let mut files = files_under(&beside)?;
        if part == Part::Cut {
            files = named_in(&beside, files, &text)?;
        }
        for file in files {
            let (old, new) = (beside.join(&file), new_beside.join(&file));
            if old.extension().is_some_and(|e| e == "jsonl") {
                let body = moved.apply(clean(std::fs::read_to_string(&old)?));
                made.put(&new, || std::fs::write(&new, body))?;
            } else {
                // What a tool printed, and the like: as it was.
                made.put(&new, || std::fs::copy(&old, &new).map(drop))?;
            }
        }
    }
    if let (Some(account), Some(new_account), Some(old), Some(new)) = (account_of(from), account_of(to), from.file_stem(), to.file_stem()) {
        let kinds: &[&str] = if part == Part::Whole { &["file-history", "tasks"] } else { &["file-history"] };
        for kind in kinds {
            let source = account.join(kind).join(old);
            if source.is_dir() {
                // Among them copies of the person's files: byte for byte.
                made.tree(&source, &new_account.join(kind).join(new))?;
            }
        }
    }
    let prompt = crate::session::system_prompt_sidecar(from);
    if prompt.is_file() {
        let copy = crate::session::system_prompt_sidecar(to);
        made.put(&copy, || std::fs::copy(&prompt, &copy).map(drop))?;
    }
    Ok(moved.apply(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(file: PathBuf, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn paths_are_found_however_the_session_was_located() {
        let moved = Moved::new(Path::new(r"C:\a/projects\p/old"), Path::new(r"C:\a/projects\p/new"));
        let line = serde_json::json!({"path": r"C:\a\projects\p\old\tool-results\x.txt"}).to_string();
        assert_eq!(moved.apply(line), serde_json::json!({"path": r"C:\a\projects\p\new\tool-results\x.txt"}).to_string());
    }

    #[test]
    fn a_cut_copy_takes_only_what_it_names_and_a_whole_one_everything() {
        let account = std::env::temp_dir().join(format!("cockpit-data-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&account);
        let project = account.join("projects").join("p");
        let from = project.join("old.jsonl");
        let beside = project.join("old");
        // The kept lines name sub-agent aaa; its transcript names an output.
        put(beside.join("subagents/agent-aaa.jsonl"), "see inner.txt");
        put(beside.join("subagents/agent-aaa.meta.json"), "{}");
        put(beside.join("subagents/agent-bbb.jsonl"), "from after the cut");
        put(beside.join("tool-results/inner.txt"), "printed");
        put(beside.join("tool-results/kept.txt"), "printed");
        put(beside.join("tool-results/later.txt"), "from after the cut");
        put(account.join("tasks/old/1.json"), "{}");
        put(account.join("file-history/old/f@v1"), "before");
        put(project.join("old.system-prompt.md"), "be brief");
        let saved = beside.join("tool-results").join("kept.txt");
        let text = format!("{{\"agentId\":\"aaa\",\"path\":{}}}", serde_json::to_string(&saved).unwrap());

        let cut = project.join("cut.jsonl");
        let (out, _) = bring_along(&from, &cut, text.clone(), Part::Cut, |t| t).unwrap();
        let line: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(line["path"], serde_json::json!(project.join("cut").join("tool-results").join("kept.txt")));
        let got: Vec<String> = files_under(&project.join("cut")).unwrap().iter().map(|f| f.to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(got, ["subagents/agent-aaa.jsonl", "subagents/agent-aaa.meta.json", "tool-results/inner.txt", "tool-results/kept.txt"]);
        assert!(account.join("file-history/cut/f@v1").is_file() && !account.join("tasks/cut").exists());
        assert!(project.join("cut.system-prompt.md").is_file());
        assert!(!cut.exists(), "the transcript is the caller's to write, last");

        let whole = project.join("whole.jsonl");
        bring_along(&from, &whole, text, Part::Whole, |t| t).unwrap();
        assert_eq!(files_under(&project.join("whole")).unwrap().len(), 6);
        assert!(account.join("tasks/whole/1.json").is_file());
        let _ = std::fs::remove_dir_all(&account);
    }

    /// Every file under `dir`, with forward slashes.
    fn all(dir: &Path) -> Vec<String> {
        files_under(dir).map(|f| f.iter().map(|f| f.to_string_lossy().replace('\\', "/")).collect()).unwrap_or_default()
    }

    #[test]
    fn a_copy_that_fails_or_is_undone_leaves_only_what_was_there() {
        let root = std::env::temp_dir().join(format!("cockpit-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let from = root.join("a/projects/p/s.jsonl");
        let to = root.join("b/projects/p/s.jsonl");
        put(from.with_extension("").join("subagents/agent-1.jsonl"), "{}");
        put(from.with_extension("").join("tool-results/out.txt"), "printed");
        put(root.join("a/file-history/s/f@v1"), "v1");
        put(root.join("a/tasks/s/1.json"), "{}");
        put(root.join("a/projects/p/s.system-prompt.md"), "be brief");
        // Already in the other account: a task list with its own file, and
        // something else in the project folder.
        put(root.join("b/tasks/s/0.json"), "theirs");
        put(root.join("b/projects/p/other.jsonl"), "theirs");
        let before = all(&root.join("b"));

        // The last thing to copy has a folder in its place.
        std::fs::create_dir_all(root.join("b/projects/p/s.system-prompt.md")).unwrap();
        assert!(bring_along(&from, &to, String::new(), Part::Whole, |t| t).is_err());
        assert_eq!(all(&root.join("b")), before);
        assert!(!root.join("b/file-history").exists() && !to.with_extension("").exists(), "folders it made are gone");
        std::fs::remove_dir(root.join("b/projects/p/s.system-prompt.md")).unwrap();

        // A whole copy, then the step after it fails.
        let (text, made) = bring_along(&from, &to, "x".to_string(), Part::Whole, |t| t).unwrap();
        let made = made.write_transcript(&to, &text).unwrap();
        assert!(to.is_file() && root.join("b/tasks/s/1.json").is_file() && root.join("b/file-history/s/f@v1").is_file());
        made.undo();
        assert_eq!(all(&root.join("b")), before);
        assert_eq!(std::fs::read_to_string(root.join("b/tasks/s/0.json")).unwrap(), "theirs");
        assert_eq!(all(&root.join("a")).len(), 5, "the original is untouched");

        // A transcript that is there already is not written over.
        put(to.clone(), "theirs");
        let (text, made) = bring_along(&from, &to, "x".to_string(), Part::Whole, |t| t).unwrap();
        assert!(made.write_transcript(&to, &text).is_err());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "theirs");
        assert!(!root.join("b/file-history").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
