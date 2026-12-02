use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// An environment variable umbr reads: `UMBR_<name>`, else the names it had
/// before (`CPIT_<name>`, `CLAUDE_COCKPIT_<name>`), so a setting made earlier
/// keeps working. Empty counts as unset.
pub fn env(name: &str) -> Option<OsString> {
    ["UMBR_", "CPIT_", "CLAUDE_COCKPIT_"].iter().find_map(|prefix| std::env::var_os(format!("{prefix}{name}")).filter(|v| !v.is_empty()))
}

/// What umbr keeps beside a project's code: `.umbr/` in its root. A project
/// that still has the `.cockpit/` folder it was kept in before the rename has
/// it moved, whole, the first time umbr looks.
pub fn adopt_project_dir(root: &Path) {
    let (old, new) = (root.join(".cockpit"), root.join(".umbr"));
    let is_folder = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if is_folder(&old) && std::fs::symlink_metadata(&new).is_err() {
        let _ = std::fs::rename(old, new);
    }
}

/// umbr's system prompt for an account or a project, in its folder: the file
/// of that name, or the one it had before the rename while that is what is
/// there.
pub fn system_prompt_in(dir: &Path) -> PathBuf {
    existing(dir, ".umbr-system-prompt.md", &[".cockpit-system-prompt.md"])
}

/// Where `dir` keeps what umbr calls `current`: that, if it is there, else
/// the first of the `older` names that is (data from before the rename), else
/// `current`, which is where it is written.
pub fn existing(dir: &Path, current: &str, older: &[&str]) -> PathBuf {
    let new = dir.join(current);
    if new.exists() {
        return new;
    }
    older.iter().map(|name| dir.join(name)).find(|p| p.exists()).unwrap_or(new)
}

/// `~/.umbr`. Data from before the app was renamed stays where it is:
/// while there is no `~/.umbr`, an existing `~/.tayson`, `~/.claude-cockpit`
/// or `~/.claude-multi-cockpit` is used instead, the newest name first.
/// `UMBR_DATA_DIR` (once `CPIT_DATA_DIR`) points umbr somewhere else, such as
/// a throwaway folder.
pub fn root() -> PathBuf {
    if let Some(dir) = env("DATA_DIR") {
        return PathBuf::from(dir);
    }
    let home = dirs::home_dir().expect("home directory not found");
    root_in(&home)
}

fn root_in(home: &std::path::Path) -> PathBuf {
    let new = home.join(".umbr");
    if new.exists() {
        return new;
    }
    [".tayson", ".claude-cockpit", ".claude-multi-cockpit"].iter().map(|old| home.join(old)).find(|old| old.exists()).unwrap_or(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_from_before_the_rename_stays_where_it_is() {
        let home = std::env::temp_dir().join(format!("tayson-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(root_in(&home), home.join(".umbr"), "a fresh install");
        std::fs::create_dir(home.join(".claude-multi-cockpit")).unwrap();
        assert_eq!(root_in(&home), home.join(".claude-multi-cockpit"));
        std::fs::create_dir(home.join(".claude-cockpit")).unwrap();
        assert_eq!(root_in(&home), home.join(".claude-cockpit"));
        std::fs::create_dir(home.join(".tayson")).unwrap();
        assert_eq!(root_in(&home), home.join(".tayson"));
        std::fs::create_dir(home.join(".umbr")).unwrap();
        assert_eq!(root_in(&home), home.join(".umbr"));
        let _ = std::fs::remove_dir_all(&home);
    }
    #[test]
    fn names_from_before_the_rename_are_still_found_and_a_project_folder_moves() {
        let dir = std::env::temp_dir().join(format!("umbr-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Nothing there: the new name, which is where it is written.
        assert_eq!(existing(&dir, "a.json", &["old.json"]), dir.join("a.json"));
        std::fs::write(dir.join("old.json"), "x").unwrap();
        assert_eq!(existing(&dir, "a.json", &["old.json"]), dir.join("old.json"));
        std::fs::write(dir.join("a.json"), "x").unwrap();
        assert_eq!(existing(&dir, "a.json", &["old.json"]), dir.join("a.json"), "the new name wins");
        // The prompt kept in an account or project.
        assert_eq!(system_prompt_in(&dir), dir.join(".umbr-system-prompt.md"));
        std::fs::write(dir.join(".cockpit-system-prompt.md"), "mine").unwrap();
        assert_eq!(system_prompt_in(&dir), dir.join(".cockpit-system-prompt.md"));

        // `.cockpit/` moves to `.umbr/` with what is in it, once.
        std::fs::create_dir_all(dir.join(".cockpit")).unwrap();
        std::fs::write(dir.join(".cockpit").join("rules.json"), "{}").unwrap();
        adopt_project_dir(&dir);
        assert!(!dir.join(".cockpit").exists());
        assert_eq!(std::fs::read_to_string(dir.join(".umbr").join("rules.json")).unwrap(), "{}");
        // With both, neither is touched.
        std::fs::create_dir_all(dir.join(".cockpit")).unwrap();
        std::fs::write(dir.join(".cockpit").join("other.json"), "{}").unwrap();
        adopt_project_dir(&dir);
        assert!(dir.join(".cockpit").join("other.json").is_file() && !dir.join(".umbr").join("other.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_setting_made_under_an_older_name_still_counts() {
        // Names no other test uses, so the tests can run side by side.
        std::env::set_var("CPIT_RENAME_CHECK_A", "old");
        assert_eq!(env("RENAME_CHECK_A").unwrap(), "old");
        std::env::set_var("CLAUDE_COCKPIT_RENAME_CHECK_B", "older");
        assert_eq!(env("RENAME_CHECK_B").unwrap(), "older");
        std::env::set_var("UMBR_RENAME_CHECK_A", "new");
        assert_eq!(env("RENAME_CHECK_A").unwrap(), "new", "the new name wins");
        std::env::set_var("UMBR_RENAME_CHECK_C", "");
        assert!(env("RENAME_CHECK_C").is_none(), "empty is unset");
    }
}

pub fn profiles_file() -> PathBuf {
    root().join("profiles.json")
}

pub fn profiles_dir() -> PathBuf {
    root().join("profiles")
}

pub fn profile_dir(name: &str) -> PathBuf {
    root().join("profiles").join(name)
}
