//! Copying a Claude Code session to another account.
//!
//! A session is more than its transcript; all of it goes along (see
//! `sessiondata`).

use crate::paths;
use crate::sessiondata::{self, Part};
use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};

/// How a session the target account already holds compares with the one being
/// copied. Sessions only ever grow by appended messages, each with its own
/// `uuid`, so the message ids say which one is ahead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Relation {
    Same,
    /// The target's copy is a start of the source: the source has `extra` more.
    SourceNewer { extra: usize },
    /// The source is a start of the target's copy: the target has `extra` more.
    TargetNewer { extra: usize },
    /// Both go on from a common start (`common` messages) in their own ways.
    Diverged { common: usize, source_extra: usize, target_extra: usize },
    /// They share no message at all.
    Unrelated,
}

/// A session of the same id that the target account already holds.
#[derive(Clone, Debug)]
pub struct Existing {
    pub relation: Relation,
    pub target: PathBuf,
}

impl Existing {
    /// One line on how the two compare, for whoever has to choose; `to` is the
    /// target account.
    pub fn describe(&self, to: &str) -> String {
        let more = |n: usize| if n == 1 { "1 message".to_string() } else { format!("{n} messages") };
        match &self.relation {
            Relation::Same => format!("'{to}' already has this session, the same as it is here."),
            Relation::SourceNewer { extra } => format!("'{to}' has an older copy of this session: this one is {} ahead.", more(*extra)),
            Relation::TargetNewer { extra } => format!("'{to}' has a newer copy of this session: it is {} ahead of this one.", more(*extra)),
            Relation::Diverged { common, source_extra, target_extra } => {
                format!("Both went on separately after {}: {} only here, {} only in '{to}'.", more(*common), more(*source_extra), more(*target_extra))
            }
            Relation::Unrelated => format!("'{to}' has a different session under the same id."),
        }
    }
}

/// What to do when the target account already has the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// Stop with an error.
    Refuse,
    /// Put the copy in the place of the existing one. What it held is kept
    /// until the copy is done with, and put back if the copy is taken back.
    Replace,
    /// Keep the existing one and copy under a new id.
    CopyAsNew,
}

/// The ids of a transcript's messages, in order.
fn message_ids(file: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(file)?;
    Ok(text
        .lines()
        .filter(|l| l.contains("\"uuid\""))
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v.get("uuid").and_then(|u| u.as_str()).map(str::to_string))
        .collect())
}

fn relate(source: &[String], target: &[String]) -> Relation {
    let common = source.iter().zip(target).take_while(|(a, b)| a == b).count();
    match (common == source.len(), common == target.len()) {
        (true, true) => Relation::Same,
        (false, true) => Relation::SourceNewer { extra: source.len() - common },
        (true, false) => Relation::TargetNewer { extra: target.len() - common },
        (false, false) if common == 0 => Relation::Unrelated,
        (false, false) => Relation::Diverged { common, source_extra: source.len() - common, target_extra: target.len() - common },
    }
}

/// Whether `to` already holds session `id` of `from`, and how it compares.
pub fn compare(from: &str, to: &str, session_id: &str) -> Result<Option<Existing>> {
    let from_dir = paths::profile_dir(from);
    let source = crate::session::find_in_profile_dir(&from_dir, session_id).ok_or_else(|| anyhow!("Session {session_id} was not found in profile '{from}'."))?;
    let target = paths::profile_dir(to).join(source.strip_prefix(&from_dir)?);
    if !target.exists() {
        return Ok(None);
    }
    Ok(Some(Existing { relation: relate(&message_ids(&source)?, &message_ids(&target)?), target }))
}

/// What a replaced session held, moved aside so it can be put back. Dropped
/// without being put back, it is deleted: the copy that replaced it is final.
#[derive(Default)]
struct Backed {
    /// (where it was, where it is now)
    moved: Vec<(PathBuf, PathBuf)>,
}

impl Backed {
    /// Moves aside what the target account holds of session `id`, whose
    /// transcript is `target` in `account`.
    fn move_aside(account: &Path, target: &Path, id: &str) -> Result<Backed> {
        let mut backed = Backed::default();
        let places = [
            target.to_path_buf(),
            target.with_extension(""),
            crate::session::system_prompt_sidecar(target),
            account.join("file-history").join(id),
            account.join("tasks").join(id),
        ];
        for place in places {
            if std::fs::symlink_metadata(&place).is_err() {
                continue;
            }
            let mut aside = place.clone().into_os_string();
            aside.push(".cpit-bak");
            let aside = PathBuf::from(aside);
            if std::fs::symlink_metadata(&aside).is_ok() {
                backed.restore();
                bail!("{} is left from an earlier hand-off; delete it if nothing is under way", aside.display());
            }
            if let Err(e) = std::fs::rename(&place, &aside) {
                backed.restore();
                return Err(e.into());
            }
            backed.moved.push((place, aside));
        }
        Ok(backed)
    }

    /// Puts everything back where it was.
    fn restore(&mut self) {
        for (place, aside) in self.moved.drain(..).rev() {
            let _ = std::fs::rename(aside, place);
        }
    }
}

impl Drop for Backed {
    fn drop(&mut self) {
        for (_, aside) in self.moved.drain(..) {
            let _ = if aside.is_dir() { std::fs::remove_dir_all(&aside) } else { std::fs::remove_file(&aside) };
        }
    }
}

/// A session copied into another account. Until it is dropped, no other copy
/// of the session into that account can start.
pub struct Copied {
    /// The copy's transcript.
    pub target: PathBuf,
    /// The copy's session id: the original's, unless it was copied as new.
    pub id: String,
    /// Thinking blocks taken out on the way.
    pub stripped: usize,
    made: sessiondata::Made,
    backed: Backed,
    _lock: Lock,
}

impl Copied {
    /// Takes the copy back, for when what was to follow it fails. What the
    /// account held before stays, or is put back.
    pub fn undo(mut self) {
        self.made.undo();
        self.backed.restore();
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

/// Copies a session to another profile. Thinking signatures are bound to the
/// account that made them, so the copy goes out without them or the other
/// account rejects it ("thinking from another organization"). Refused when the
/// account has the session already.
pub fn copy_session(from: &str, to: &str, session_id: &str) -> Result<Copied> {
    copy_session_with(from, to, session_id, Conflict::Refuse)
}

/// `copy_session`, with `conflict` for when the account has the session.
pub fn copy_session_with(from: &str, to: &str, session_id: &str, conflict: Conflict) -> Result<Copied> {
    let from_dir = paths::profile_dir(from);
    let source = crate::session::find_in_profile_dir(&from_dir, session_id).ok_or_else(|| anyhow!("Session {session_id} was not found in profile '{from}'."))?;
    let copied = copy_between(&from_dir, &paths::profile_dir(to), &source, session_id, conflict)?;
    crate::layout::invalidate_stats();
    Ok(copied)
}

fn copy_between(from: &Path, to: &Path, source: &Path, id: &str, conflict: Conflict) -> Result<Copied> {
    debug_assert!(source.file_stem().is_some_and(|stem| stem == id));
    let relative = source.strip_prefix(from)?;
    let (id, target) = if conflict == Conflict::CopyAsNew {
        let fresh = uuid::Uuid::new_v4().to_string();
        let target = to.join(relative).with_file_name(format!("{fresh}.jsonl"));
        (fresh, target)
    } else {
        (id.to_string(), to.join(relative))
    };
    // First, so the check below cannot go stale while this copy runs.
    let lock = Lock::take(to, &id)?;
    let mut backed = Backed::default();
    if target.exists() {
        if conflict != Conflict::Replace {
            bail!("Target session already exists: {}", target.display());
        }
        backed = Backed::move_aside(to, &target, &id)?;
    }
    let made = (|| -> Result<(sessiondata::Made, usize)> {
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
        Ok((made, stripped))
    })();
    match made {
        Ok((made, stripped)) => Ok(Copied { target, id, stripped, made, backed, _lock: lock }),
        Err(e) => {
            backed.restore();
            Err(e)
        }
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
        let copied = copy_between(&from, &to, &source, "s", Conflict::Refuse).unwrap();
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
        let busy = copy_between(&from, &to, &source, "s", Conflict::Refuse).err().unwrap().to_string();
        assert!(busy.contains("under way"), "{busy}");
        assert!(target.is_file(), "and that refusal leaves it alone");
        // When the pane for it cannot start, the copy goes; the original stays.
        copied.undo();
        assert!(!to.exists() || std::fs::read_dir(&to).unwrap().next().is_none(), "nothing is left in the other account, the lock neither");
        // Done with, a copy lets the next one run; with the session there, it is refused.
        drop(copy_between(&from, &to, &source, "s", Conflict::Refuse).unwrap());
        let there = copy_between(&from, &to, &source, "s", Conflict::Refuse).err().unwrap().to_string();
        assert!(there.contains("already exists"), "{there}");
        assert!(!to.join(".cpit-copying-s").exists());
        assert!(source.is_file() && from.join("file-history").join("s").join("f@v1").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn two_copies_of_a_session_are_compared_by_their_messages() {
        let ab = ids(&["a", "b"]);
        assert_eq!(relate(&ab, &ab), Relation::Same);
        assert_eq!(relate(&ids(&["a", "b", "c"]), &ab), Relation::SourceNewer { extra: 1 });
        assert_eq!(relate(&ab, &ids(&["a", "b", "c", "d"])), Relation::TargetNewer { extra: 2 });
        assert_eq!(relate(&ids(&["a", "x"]), &ids(&["a", "y", "z"])), Relation::Diverged { common: 1, source_extra: 1, target_extra: 2 });
        assert_eq!(relate(&ids(&["x"]), &ids(&["y"])), Relation::Unrelated);
        assert_eq!(relate(&ab, &[]), Relation::SourceNewer { extra: 2 });
    }

    fn write_session(file: &Path, uuids: &[&str]) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text: String = uuids.iter().map(|u| format!("{}
", serde_json::json!({"type":"user","uuid":u,"message":{"role":"user","content":u}}))).collect();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn a_session_the_account_has_is_replaced_or_copied_as_new_and_a_failed_replace_is_taken_back() {
        let root = std::env::temp_dir().join(format!("cockpit-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, to) = (root.join("alpha"), root.join("beta"));
        let source = from.join("projects").join("p").join("s.jsonl");
        let held = to.join("projects").join("p").join("s.jsonl");
        write_session(&source, &["a", "b", "c"]);
        write_session(&held, &["a", "b"]);
        std::fs::create_dir_all(to.join("file-history").join("s")).unwrap();
        std::fs::write(to.join("file-history").join("s").join("f@v1"), "theirs").unwrap();
        let before = std::fs::read(&held).unwrap();

        // Neither refused nor replaced: the default leaves it alone.
        assert!(copy_between(&from, &to, &source, "s", Conflict::Refuse).is_err());
        assert_eq!(std::fs::read(&held).unwrap(), before);

        // Replaced, then taken back: what the account held is put back as it was.
        let copied = copy_between(&from, &to, &source, "s", Conflict::Replace).unwrap();
        assert_eq!(message_ids(&held).unwrap(), ids(&["a", "b", "c"]));
        copied.undo();
        assert_eq!(std::fs::read(&held).unwrap(), before);
        assert_eq!(std::fs::read_to_string(to.join("file-history").join("s").join("f@v1")).unwrap(), "theirs");
        assert!(!to.join("projects").join("p").join("s.jsonl.cpit-bak").exists());

        // Replaced and kept: nothing is left aside.
        drop(copy_between(&from, &to, &source, "s", Conflict::Replace).unwrap());
        assert_eq!(message_ids(&held).unwrap(), ids(&["a", "b", "c"]));
        assert!(!to.join("projects").join("p").join("s.jsonl.cpit-bak").exists());
        assert!(!to.join("file-history").join("s.cpit-bak").exists());

        // Copied as new: the existing one stays, the copy has its own id.
        write_session(&held, &["a", "b", "z"]);
        let copied = copy_between(&from, &to, &source, "s", Conflict::CopyAsNew).unwrap();
        assert_ne!(copied.id, "s");
        assert_eq!(copied.target.file_stem().unwrap().to_string_lossy(), copied.id);
        assert_eq!(message_ids(&held).unwrap(), ids(&["a", "b", "z"]));
        assert_eq!(message_ids(&copied.target).unwrap(), ids(&["a", "b", "c"]));
        let _ = std::fs::remove_dir_all(&root);
    }
}
