//! Copying a Claude Code session to another account.
//!
//! A session is more than its transcript. Beside it Claude keeps sub-agent
//! conversations and long tool outputs (`projects/<project>/<id>/`), and under
//! `file-history/<id>/` the copies its code rewind restores from; cpit may keep
//! a system prompt for the session. All of it goes along. The transcript names
//! saved outputs by their full path, so those paths are changed to the copies.

use crate::paths;
use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};

/// Copies a session to another profile and returns (source, target, thinking
/// blocks stripped). Thinking signatures are bound to the account that made
/// them, so the copy goes out without them or the other account rejects it
/// ("thinking from another organization").
pub fn copy_session(from: &str, to: &str, session_id: &str) -> Result<(PathBuf, PathBuf, usize)> {
    let from_dir = paths::profile_dir(from);
    let source = crate::session::find_in_profile_dir(&from_dir, session_id).ok_or_else(|| anyhow!("Session {session_id} was not found in profile '{from}'."))?;
    let (target, stripped) = copy_between(&from_dir, &paths::profile_dir(to), &source, session_id)?;
    crate::layout::invalidate_stats();
    Ok((source, target, stripped))
}

fn copy_between(from: &Path, to: &Path, source: &Path, id: &str) -> Result<(PathBuf, usize)> {
    let target = to.join(source.strip_prefix(from)?);
    if target.exists() {
        bail!("Target session already exists: {}", target.display());
    }
    let (beside, new_beside) = (source.with_extension(""), target.with_extension(""));
    let moved = Moved::new(&beside, &new_beside);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }

    // Everything else first: the transcript is what makes the copy exist, so
    // one that failed part way can be tried again.
    let mut stripped = 0;
    if beside.is_dir() {
        stripped += copy_beside(&beside, &new_beside, &moved)?;
    }
    let history = from.join("file-history").join(id);
    if history.is_dir() {
        // Copies of the person's files: byte for byte.
        crate::sync::copy_dir_recursive(&history, &to.join("file-history").join(id))?;
    }
    let prompt = crate::session::system_prompt_sidecar(source);
    if prompt.is_file() {
        std::fs::copy(&prompt, crate::session::system_prompt_sidecar(&target))?;
    }
    stripped += copy_transcript(source, &target, &moved)?;
    Ok((target, stripped))
}

/// The session's folder beside the transcript: sub-agent transcripts get the
/// same treatment as the main one, and everything else (what tools printed,
/// what describes a sub-agent) is copied as it is.
fn copy_beside(from: &Path, to: &Path, moved: &Moved) -> Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut stripped = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (old, new) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            stripped += copy_beside(&old, &new, moved)?;
        } else if old.extension().is_some_and(|e| e == "jsonl") {
            stripped += copy_transcript(&old, &new, moved)?;
        } else {
            std::fs::copy(&old, &new)?;
        }
    }
    Ok(stripped)
}

fn copy_transcript(from: &Path, to: &Path, moved: &Moved) -> Result<usize> {
    let text = std::fs::read_to_string(from)?;
    let (text, stripped) = crate::transcript::strip_thinking(&text);
    std::fs::write(to, moved.apply(text))?;
    Ok(stripped)
}

/// The ways a transcript can write the session's old folder, each with the same
/// way of writing the new one.
struct Moved(Vec<(String, String)>);

impl Moved {
    fn new(old: &Path, new: &Path) -> Moved {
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
        let (target, stripped) = copy_between(&from, &to, &source, "s").unwrap();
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
        assert!(copy_between(&from, &to, &source, "s").is_err(), "never over a session that is there");
        let _ = std::fs::remove_dir_all(&root);
    }
}
