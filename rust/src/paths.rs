use std::path::PathBuf;

/// `~/.umbr`. Data from before the app was renamed stays where it is:
/// while there is no `~/.umbr`, an existing `~/.tayson`, `~/.claude-cockpit`
/// or `~/.claude-multi-cockpit` is used instead, the newest name first.
/// `CPIT_DATA_DIR` points umbr somewhere else, such as a throwaway folder.
pub fn root() -> PathBuf {
    if let Some(dir) = std::env::var_os("CPIT_DATA_DIR").filter(|d| !d.is_empty()) {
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
    use super::root_in;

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
