//! Running git on a repository that may not be trusted, while others may be working in it. Every
//! command here takes no optional locks, and turns off the programs a repository's configuration can
//! name for a look like this (external diff, file-system monitor, hooks).

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// A `git` command for the folder `dir`, hardened as the module describes.
pub fn command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir);
    cmd.args(["-c", "core.fsmonitor=false", "-c", "core.quotePath=false", "-c"]).arg(format!("core.hooksPath={NULL_DEVICE}"));
    cmd.env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0").env_remove("GIT_EXTERNAL_DIFF").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// What a git command printed; an error holding what it complained of if it failed.
pub fn stdout(dir: &Path, args: &[&str]) -> Result<String> {
    let out = command(dir).args(args).output().map_err(|e| anyhow!("could not run git: {e}"))?;
    if !out.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// git prints forward slashes also on Windows; this rebuilds a path with the platform's separators.
fn native(path: &str) -> PathBuf {
    Path::new(path).components().collect()
}

/// One checkout of a repository.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub path: String,
    /// None when detached.
    pub branch: Option<String>,
    pub head: String,
    pub main: bool,
    /// Files changed, staged or untracked.
    pub changed: Vec<String>,
}

/// `git worktree list --porcelain`.
pub fn parse_worktrees(text: &str) -> Vec<Worktree> {
    let mut out = Vec::new();
    for block in text.replace('\r', "").split("\n\n") {
        let field = |name: &str| block.lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().to_string());
        let Some(path) = field("worktree ") else { continue };
        if block.lines().any(|l| l == "bare" || l.starts_with("prunable")) {
            continue;
        }
        out.push(Worktree {
            path: native(&path).display().to_string(),
            branch: field("branch ").map(|b| b.strip_prefix("refs/heads/").unwrap_or(&b).to_string()),
            head: field("HEAD ").unwrap_or_default(),
            main: out.is_empty(),
            changed: Vec::new(),
        });
    }
    out
}

/// The main checkout of the repository `dir` belongs to (also when `dir` is inside one of its
/// worktrees), or `None` outside a git repository.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let line = |args: &[&str]| stdout(dir, args).ok().map(|t| native(t.trim()));
    if let Some(common) = line(&["rev-parse", "--path-format=absolute", "--git-common-dir"]) {
        if common.file_name().is_some_and(|n| n == ".git") {
            return common.parent().map(Path::to_path_buf);
        }
    }
    line(&["rev-parse", "--show-toplevel"])
}

/// Names of the local branches, and the commit each points to.
pub fn branches(repo: &Path) -> Result<Vec<(String, String)>> {
    let text = stdout(repo, &["for-each-ref", "--sort=-committerdate", "--format=%(refname:short)%1f%(objectname)", "refs/heads"])?;
    Ok(text.lines().filter_map(|l| l.split_once('\x1f')).map(|(n, id)| (n.to_string(), id.trim().to_string())).collect())
}

/// The branch others are compared against: `main` or `master` when there is
/// one, else what the main checkout is on.
pub fn base_branch(local: &[(String, String)], worktrees: &[Worktree]) -> String {
    for name in ["main", "master"] {
        if local.iter().any(|(n, _)| n == name) {
            return name.to_string();
        }
    }
    worktrees.first().and_then(|w| w.branch.clone()).unwrap_or_else(|| "HEAD".to_string())
}

/// The checkouts of the repository at `repo`, and the branch their work is
/// measured from.
pub fn worktrees_and_base(repo: &Path) -> Result<(String, Vec<Worktree>)> {
    let worktrees = parse_worktrees(&stdout(repo, &["worktree", "list", "--porcelain"])?);
    let local = branches(repo)?;
    Ok((base_branch(&local, &worktrees), worktrees))
}
