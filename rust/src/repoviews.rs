//! umbr's side of `umbr-repomap`: where its data lives, what its commands must not inherit, and the
//! move of a project's folder from the old name. The modules here keep the names and signatures the
//! rest of umbr and the desktop app use.

use umbr_repomap::Host;

fn host() -> Host {
    Host { data_dir: crate::paths::root(), drop_env: crate::launch::SESSION_MARKERS.iter().map(|m| m.to_string()).collect() }
}

pub use umbr_repomap::{archdocs, flows};

pub mod repomap {
    use anyhow::Result;
    use std::path::{Path, PathBuf};
    pub use umbr_repomap::repomap::*;

    /// Every view starts here, so a project folder under its old name is moved first.
    pub fn root_of(dir: &Path) -> Result<PathBuf> {
        let root = umbr_repomap::repomap::root_of(dir)?;
        crate::paths::adopt_project_dir(&root);
        Ok(root)
    }
}

pub mod rules {
    use anyhow::Result;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;
    pub use umbr_repomap::rules::*;

    pub fn report(root: &Path) -> Result<Report> {
        umbr_repomap::rules::report(&super::host(), root)
    }

    pub fn approve(root: &Path, id: &str, command: &str) -> Result<()> {
        umbr_repomap::rules::approve(&super::host(), root, id, command)
    }

    pub fn run(root: &Path, id: &str, timeout: Duration, cancel: &AtomicBool) -> Result<Evidence> {
        umbr_repomap::rules::run(&super::host(), root, id, timeout, cancel)
    }
}

pub mod models {
    use anyhow::Result;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;
    pub use umbr_repomap::models::*;

    pub fn tools() -> Tools {
        umbr_repomap::models::tools(&super::host())
    }

    pub fn install(cancel: &AtomicBool) -> Result<()> {
        umbr_repomap::models::install(&super::host(), cancel)
    }

    pub fn check(root: &Path, model: &ModelRef, timeout: Duration, cancel: &AtomicBool) -> Result<Check> {
        umbr_repomap::models::check(&super::host(), root, model, timeout, cancel)
    }

    pub fn status(root: &Path, models: &[ModelRef]) -> Vec<ModelStatus> {
        umbr_repomap::models::status(&super::host(), root, models)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn commands_from_a_repository_get_umbrs_data_folder_and_no_session_variables() {
        let host = super::host();
        assert_eq!(host.data_dir, crate::paths::root());
        assert!(crate::launch::SESSION_MARKERS.iter().all(|m| host.drop_env.iter().any(|d| d == m)));
    }
}
