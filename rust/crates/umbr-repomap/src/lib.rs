//! Maps a git repository for people who need to see its shape: modules and what refers to what, types,
//! generated architecture pages, processes written as Mermaid diagrams, rules about behaviour linked to
//! code, and Quint models.
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! let root = umbr_repomap::repomap::root_of(std::path::Path::new("."))?;
//! let map = umbr_repomap::repomap::scan(&root)?;
//! for module in &map.modules {
//!     println!("{} refers to {} others", module.id, module.uses.len());
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Running commands
//!
//! A rule can carry a test command, which comes with the repository and is not to be trusted:
//! [`rules::run`] runs it only after [`rules::approve`] recorded that exact command on this computer.
//! Show a person the command before approving it.

use std::path::PathBuf;

pub mod archdocs;
pub mod flows;
pub mod git;
pub mod models;
pub mod repomap;
pub mod rules;
mod treesit;

/// What the library needs to know about the program using it.
#[derive(Clone, Debug)]
pub struct Host {
    /// Where this computer keeps approvals, run history, model checks and installed tools.
    pub data_dir: PathBuf,
    /// Environment variables not passed on to the commands that are run.
    pub drop_env: Vec<String>,
}
