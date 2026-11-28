//! Copying a Claude Code session to another account.
//!
//! A session is more than its transcript; all of it goes along (see
//! `sessiondata`).

use crate::paths;
use crate::sessiondata::{self, Part};
use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};

/// Copies a session to another profile. Thinking signatures are bound to the account that made
/// them, so the copy goes out without them or the other account rejects it
/// ("thinking from another organization").
/// A session copied into another account. Until it is dropped, no other copy
/// of the session into that account can start.
pub struct Copied {
    /// The copy's transcript.
    pub target: PathBuf,
    /// Thinking blocks taken out on the way.
    pub stripped: usize,
    made: sessiondata::Made,
    _lock: Lock,
}

impl Copied {
    /// Takes the copy back, for when what was to follow it fails. What the
    /// account held before stays.
    pub fn undo(self) {
        self.made.undo();
    }
}

/// Held while a session is copied into an account and its pane starts. Two
/// copies at once could each note the same missing file as their own, and one
/// that failed would then take back a file the other needs (found by model
/// checking: docs/models/handoff.qnt). The app's commands run in the
/// background, and the app and the terminal can hand off at the same time.
struct Lock(PathBuf);

impl Lock {
    fn take(account: &Path, id: &str) -> Result<Lock> {
        std::fs::create_dir_all(account)?;
        let path = account.join(format!(".cpit-copying-{id}"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => Ok(Lock(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                bail!("Another hand-off of this session into that account is under way. If none is, delete {}", path.display())
            }
            Err(e) => Err(e.into()),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn copy_session(from: &str, to: &str, session_id: &str) -> Result<Copied> {
    let from_dir = paths::profile_dir(from);
    let source = crate::session::find_in_profile_dir(&from_dir, session_id).ok_or_else(|| anyhow!("Session {session_id} was not found in profile '{from}'."))?;
    let copied = copy_between(&from_dir, &paths::profile_dir(to), &source, session_id)?;
    crate::layout::invalidate_stats();
    Ok(copied)
}

fn copy_between(from: &Path, to: &Path, source: &Path, id: &str) -> Result<Copied> {
    debug_assert!(source.file_stem().is_some_and(|stem| stem == id));
    let target = to.join(source.strip_prefix(from)?);
    // First, so the check below cannot go stale while this copy runs.
    let lock = Lock::take(to, id)?;
    if target.exists() {
        bail!("Target session already exists: {}", target.display());
    }
    // Sub-agent transcripts hold thinking too.
    let mut stripped = 0;
    let mut strip = |text: String| {
        let (text, count) = crate::transcript::strip_thinking(&text);
        stripped += count;
        text
    };
    let text = strip(std::fs::read_to_string(source)?);
    let (text, made) = sessiondata::bring_along(source, &target, text, Part::Whole, &mut strip)?;
    // Last, as it is what makes the copy exist. If it fails, the rest goes too,
    // so it can be tried again.
    let made = made.write_transcript(&target, &text)?;
    Ok(Copied { target, stripped, made, _lock: lock })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn a_handoff_takes_the_whole_session_and_points_it_at_the_copies() {
        let root = std::env::temp_dir().join(format!("cockpit-handoff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, to) = (root.join("alpha"), root.join("beta"));
        let source = from.join("projects").join("p").join("s.jsonl");
        let beside = source.with_extension("");
        let output = beside.join("tool-results").join("out.txt");
        let thought = json!({"type":"assistant","uuid":"a","parentUuid":null,"message":{"role":"assistant","content":[{"type":"thinking","thinking":"x","signature":"S"},{"type":"text","text":"hi"}]}});
        let named = json!({"type":"user","uuid":"b","parentUuid":"a","toolUseResult":{"persistedOutputPath":output},"nested":json!({"path":output}).to_string(),"message":{"role":"user","content":format!("saved to: {}", output.display())},"memory":from.join("projects").join("p").join("memory")});
        for (file, text) in [
            (source.clone(), format!("{thought}\n{named}\n")),
            (beside.join("subagents").join("agent-1.jsonl"), format!("{thought}\n{named}\n")),
            (beside.join("subagents").join("agent-1.meta.json"), "{}".to_string()),
            (output.clone(), format!("printed {}", beside.display())),
            (from.join("file-history").join("s").join("f@v1"), "version one".to_string()),
            (crate::session::system_prompt_sidecar(&source), "be brief".to_string()),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let copied = copy_between(&from, &to, &source, "s").unwrap();
        let (target, stripped) = (copied.target.clone(), copied.stripped);
        assert_eq!(stripped, 2, "the main one and the sub-agent's");
        let new_beside = target.with_extension("");
        let new_output = new_beside.join("tool-results").join("out.txt");
        for file in [target.clone(), new_beside.join("subagents").join("agent-1.jsonl")] {
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(!text.contains("signature"));
            let line: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
            assert_eq!(line["toolUseResult"]["persistedOutputPath"], json!(new_output));
            assert_eq!(line["message"]["content"], json!(format!("saved to: {}", new_output.display())));
            let nested: Value = serde_json::from_str(line["nested"].as_str().unwrap()).unwrap();
            assert_eq!(nested["path"], json!(new_output));
            // Only the session's own folder moved: nothing else was copied.
            assert_eq!(line["memory"], json!(from.join("projects").join("p").join("memory")));
        }
        // What a tool printed is its output, left as it was.
        assert_eq!(std::fs::read_to_string(&new_output).unwrap(), format!("printed {}", beside.display()));
        assert!(new_beside.join("subagents").join("agent-1.meta.json").is_file());
        assert_eq!(std::fs::read_to_string(to.join("file-history").join("s").join("f@v1")).unwrap(), "version one");
        assert_eq!(std::fs::read_to_string(crate::session::system_prompt_sidecar(&target)).unwrap(), "be brief");
        // While the copy is held, another is refused before it writes anything.
        let busy = copy_between(&from, &to, &source, "s").err().unwrap().to_string();
        assert!(busy.contains("under way"), "{busy}");
        assert!(target.is_file(), "and that refusal leaves it alone");
        // When the pane for it cannot start, the copy goes; the original stays.
        copied.undo();
        assert!(!to.exists() || std::fs::read_dir(&to).unwrap().next().is_none(), "nothing is left in the other account, the lock neither");
        // Done with, a copy lets the next one run; with the session there, it is refused.
        drop(copy_between(&from, &to, &source, "s").unwrap());
        let there = copy_between(&from, &to, &source, "s").err().unwrap().to_string();
        assert!(there.contains("already exists"), "{there}");
        assert!(!to.join(".cpit-copying-s").exists());
        assert!(source.is_file() && from.join("file-history").join("s").join("f@v1").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
