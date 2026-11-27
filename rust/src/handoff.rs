//! Copying a Claude Code session to another account.
//!
//! A session is more than its transcript; all of it goes along (see
//! `sessiondata`).

use crate::paths;
use crate::sessiondata::{self, Part};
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
    debug_assert!(source.file_stem().is_some_and(|stem| stem == id));
    let target = to.join(source.strip_prefix(from)?);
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
    let text = sessiondata::bring_along(source, &target, text, Part::Whole, &mut strip)?;
    // Last, as it is what makes the copy exist: one that failed part way can be
    // tried again.
    std::fs::write(&target, text)?;
    Ok((target, stripped))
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
