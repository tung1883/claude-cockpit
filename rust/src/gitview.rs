//! Read-only views of a repository: its branches and worktrees as a graph, what
//! a commit or an uncommitted worktree changed, and which branches would
//! conflict.
//!
//! Agents may be working in the same repository, and the repository may not be
//! trusted, so every command here:
//! - takes no optional locks, so an agent's own git command never fails
//!   because of a look from here;
//! - turns off the programs a repository's configuration can name for a look
//!   like this (external diff, text conversion, file-system monitor, hooks).
//!   Not content filters such as git-lfs: git runs those to tell whether a
//!   file changed, as `git status` does;
//! - is given commits only as checked hex ids, and paths only after `--`.

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Commits drawn, newest first.
const MAX_COMMITS: usize = 150;
/// Branches checked against each other for conflicts.
const MAX_HEADS: usize = 8;
/// The most diff text one file shows.
const MAX_DIFF_BYTES: usize = 300_000;
const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

fn git(dir: &Path) -> Command {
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

fn run(dir: &Path, args: &[&str]) -> Result<Output> {
    git(dir).args(args).output().map_err(|e| anyhow!("could not run git: {e}"))
}

pub(crate) fn stdout(dir: &Path, args: &[&str]) -> Result<String> {
    let out = run(dir, args)?;
    if !out.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn native(path: &str) -> PathBuf {
    Path::new(path).components().collect()
}

fn is_commit_id(id: &str) -> bool {
    (4..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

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

/// One row of the graph: a commit, or a worktree's uncommitted changes.
#[derive(Serialize, Clone, Debug)]
pub struct Row {
    /// A commit id, or "wt:<index into worktrees>".
    pub id: String,
    pub parents: Vec<String>,
    pub short: String,
    pub subject: String,
    pub author: String,
    /// Seconds since 1970; 0 for uncommitted changes.
    pub time: u64,
    /// Branches pointing here.
    pub refs: Vec<String>,
    pub lane: usize,
}

#[derive(Serialize, Debug)]
pub struct Conflict {
    pub first: String,
    pub second: String,
    pub files: Vec<String>,
}

/// Two worktrees changing one file, committed or not, since they diverged.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Overlap {
    pub file: String,
    pub branches: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct Overview {
    pub repo: String,
    pub base: String,
    pub worktrees: Vec<Worktree>,
    pub rows: Vec<Row>,
    pub lanes: usize,
    pub conflicts: Vec<Conflict>,
    pub overlaps: Vec<Overlap>,
    /// Whether this git can try a merge without touching any checkout.
    pub can_try_merge: bool,
}

/// `git worktree list --porcelain`.
fn parse_worktrees(text: &str) -> Vec<Worktree> {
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

/// Paths from `git status --porcelain -z`.
fn parse_status(text: &str) -> Vec<String> {
    let mut parts = text.split('\0');
    let mut out = Vec::new();
    while let Some(entry) = parts.next() {
        let (Some(code), Some(path)) = (entry.get(..2), entry.get(3..)) else { continue };
        out.push(path.to_string());
        // A rename or copy is followed by the old path.
        if code.starts_with(['R', 'C']) {
            parts.next();
        }
    }
    out
}

const LOG_FORMAT: &str = "--pretty=format:%H%x1f%P%x1f%h%x1f%s%x1f%an%x1f%ct%x1e";

fn parse_log(text: &str) -> Vec<Row> {
    text.split('\x1e')
        .filter_map(|record| {
            let f: Vec<&str> = record.trim_start_matches(['\r', '\n']).split('\x1f').collect();
            let [id, parents, short, subject, author, time] = f[..] else { return None };
            Some(Row {
                id: id.to_string(),
                parents: parents.split_whitespace().map(str::to_string).collect(),
                short: short.to_string(),
                subject: subject.to_string(),
                author: author.to_string(),
                time: time.trim().parse().unwrap_or(0),
                refs: Vec::new(),
                lane: 0,
            })
        })
        .collect()
}

/// Gives every row a lane, for rows listed children before parents: a commit
/// takes the lane waiting for it, and passes it on to its first parent.
/// `trunk` (the base branch's commit) gets the first lane, so it is the left
/// line. Returns the number of lanes used.
fn assign_lanes(rows: &mut [Row], trunk: Option<&str>) -> usize {
    let mut waiting: Vec<Option<String>> = trunk.filter(|t| rows.iter().any(|r| r.id == *t)).map(|t| vec![Some(t.to_string())]).unwrap_or_default();
    let mut width = waiting.len();
    for row in rows.iter_mut() {
        let lane = match waiting.iter().position(|w| w.as_deref() == Some(row.id.as_str())) {
            Some(lane) => lane,
            None => free_lane(&mut waiting),
        };
        // Other lanes that were waiting for this commit end here.
        for w in waiting.iter_mut() {
            if w.as_deref() == Some(row.id.as_str()) {
                *w = None;
            }
        }
        row.lane = lane;
        width = width.max(lane + 1);
        for (i, parent) in row.parents.iter().enumerate() {
            let known = waiting.iter().any(|w| w.as_deref() == Some(parent.as_str()));
            if i == 0 {
                // Even if another lane awaits it too: the branch keeps its own
                // line until the two meet at the parent.
                waiting[lane] = Some(parent.clone());
            } else if !known {
                let extra = free_lane(&mut waiting);
                waiting[extra] = Some(parent.clone());
                width = width.max(extra + 1);
            }
        }
    }
    width
}

fn free_lane(waiting: &mut Vec<Option<String>>) -> usize {
    waiting.iter().position(Option::is_none).unwrap_or_else(|| {
        waiting.push(None);
        waiting.len() - 1
    })
}

/// Names of the local branches, and the commit each points to.
fn branches(repo: &Path) -> Result<Vec<(String, String)>> {
    let text = stdout(repo, &["for-each-ref", "--sort=-committerdate", "--format=%(refname:short)%1f%(objectname)", "refs/heads"])?;
    Ok(text.lines().filter_map(|l| l.split_once('\x1f')).map(|(n, id)| (n.to_string(), id.trim().to_string())).collect())
}

/// The branch others are compared against: `main` or `master` when there is
/// one, else what the main checkout is on.
fn base_branch(local: &[(String, String)], worktrees: &[Worktree]) -> String {
    for name in ["main", "master"] {
        if local.iter().any(|(n, _)| n == name) {
            return name.to_string();
        }
    }
    worktrees.first().and_then(|w| w.branch.clone()).unwrap_or_else(|| "HEAD".to_string())
}

/// Files two commits would conflict in if merged; None when this git cannot
/// try. Only committed work is merged.
fn try_merge(repo: &Path, a: &str, b: &str) -> Option<Vec<String>> {
    let out = run(repo, &["merge-tree", "--write-tree", "--name-only", "--no-messages", a, b]).ok()?;
    match out.status.code() {
        Some(0) => Some(Vec::new()),
        // The first line is the merged tree; the conflicted files follow.
        Some(1) => Some(String::from_utf8_lossy(&out.stdout).lines().skip(1).take_while(|l| !l.is_empty()).map(str::to_string).collect()),
        _ => None,
    }
}

/// What `head` changed since it left `base`.
fn changed_since(repo: &Path, base: &str, head: &str) -> BTreeSet<String> {
    let range = format!("{base}...{head}");
    stdout(repo, &["diff", "--name-only", "--no-renames", "--no-ext-diff", "--no-textconv", "-z", &range, "--"])
        .map(|t| t.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// The checkouts of the repository at `repo`, and the branch their work is
/// measured from.
pub(crate) fn worktrees_and_base(repo: &Path) -> Result<(String, Vec<Worktree>)> {
    let worktrees = parse_worktrees(&stdout(repo, &["worktree", "list", "--porcelain"])?);
    let local = branches(repo)?;
    Ok((base_branch(&local, &worktrees), worktrees))
}

pub fn overview(dir: &Path) -> Result<Overview> {
    let repo = crate::worktree::repo_root(dir).ok_or_else(|| anyhow!("{} is not in a git repository", dir.display()))?;
    let mut worktrees = parse_worktrees(&stdout(&repo, &["worktree", "list", "--porcelain"])?);
    for w in &mut worktrees {
        let path = PathBuf::from(&w.path);
        if path.is_dir() {
            w.changed = stdout(&path, &["status", "--porcelain", "-z", "--untracked-files=all"]).map(|t| parse_status(&t)).unwrap_or_default();
        }
    }
    let local = branches(&repo)?;
    let base = base_branch(&local, &worktrees);

    // Everything reachable from a branch or a checkout (which may be detached).
    let limit = format!("--max-count={MAX_COMMITS}");
    let mut args = vec!["log", "--date-order", "--no-show-signature", &limit, LOG_FORMAT, "--branches"];
    let heads: Vec<String> = worktrees.iter().map(|w| w.head.clone()).filter(|h| is_commit_id(h)).collect();
    args.extend(heads.iter().map(String::as_str));
    args.push("--");
    // A repository with no commit yet has nothing to list.
    let mut commits = if local.is_empty() && heads.iter().all(|h| h.bytes().all(|b| b == b'0')) { Vec::new() } else { parse_log(&stdout(&repo, &args)?) };
    for row in &mut commits {
        row.refs = local.iter().filter(|(_, id)| *id == row.id).map(|(n, _)| n.clone()).collect();
    }

    // Uncommitted changes come first, each on top of its checkout's commit.
    let mut rows: Vec<Row> = worktrees
        .iter()
        .enumerate()
        .filter(|(_, w)| !w.changed.is_empty())
        .map(|(i, w)| Row {
            id: format!("wt:{i}"),
            parents: vec![w.head.clone()],
            short: String::new(),
            subject: "Uncommitted changes".to_string(),
            author: String::new(),
            time: 0,
            refs: w.branch.iter().cloned().collect(),
            lane: 0,
        })
        .collect();
    rows.extend(commits);
    let trunk = local.iter().find(|(n, _)| *n == base).map(|(_, id)| id.as_str());
    let lanes = assign_lanes(&mut rows, trunk);

    // Branches with work of their own: checked out, or ahead of the base.
    let unmerged: BTreeSet<String> = stdout(&repo, &["for-each-ref", "--format=%(refname:short)", &format!("--no-merged={base}"), "refs/heads"])
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let mut candidates: Vec<(String, String)> = local.iter().filter(|(n, _)| *n != base && unmerged.contains(n)).take(MAX_HEADS).cloned().collect();
    if let Some(entry) = local.iter().find(|(n, _)| *n == base) {
        candidates.insert(0, entry.clone());
    }
    let mut conflicts = Vec::new();
    let mut can_try_merge = true;
    'pairs: for (i, (a, a_id)) in candidates.iter().enumerate() {
        for (b, b_id) in &candidates[i + 1..] {
            match try_merge(&repo, a_id, b_id) {
                Some(files) if files.is_empty() => {}
                Some(files) => conflicts.push(Conflict { first: a.clone(), second: b.clone(), files }),
                None => {
                    can_try_merge = false;
                    break 'pairs;
                }
            }
        }
    }

    // The same file changed in two checkouts, whether or not it is committed.
    let mut touched: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for w in &worktrees {
        let name = w.branch.clone().unwrap_or_else(|| w.head.chars().take(7).collect());
        let mut files: BTreeSet<String> = w.changed.iter().cloned().collect();
        if w.branch.as_deref() != Some(base.as_str()) && is_commit_id(&w.head) {
            if let Some((_, base_id)) = local.iter().find(|(n, _)| *n == base) {
                files.extend(changed_since(&repo, base_id, &w.head));
            }
        }
        for file in files {
            touched.entry(file).or_default().insert(name.clone());
        }
    }
    let overlaps = touched.into_iter().filter(|(_, b)| b.len() > 1).map(|(file, b)| Overlap { file, branches: b.into_iter().collect() }).collect();

    Ok(Overview { repo: repo.display().to_string(), base, worktrees, rows, lanes, conflicts, overlaps, can_try_merge })
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// None for a binary file.
    pub added: Option<u64>,
    pub removed: Option<u64>,
    pub untracked: bool,
}

fn parse_numstat(text: &str) -> Vec<FileChange> {
    text.split('\0')
        .filter_map(|entry| {
            let mut f = entry.trim_start_matches(['\r', '\n']).splitn(3, '\t');
            let (added, removed, path) = (f.next()?, f.next()?, f.next()?);
            Some(FileChange { path: path.to_string(), added: added.parse().ok(), removed: removed.parse().ok(), untracked: false })
        })
        .collect()
}

/// What a row of the graph is compared with, checked against the repository.
enum Target {
    /// A commit and its first parent (None for the first commit).
    Commit(String, Option<String>),
    /// A checkout's uncommitted changes.
    Uncommitted(PathBuf),
}

fn target(repo: &Path, id: &str) -> Result<Target> {
    if let Some(index) = id.strip_prefix("wt:") {
        let list = parse_worktrees(&stdout(repo, &["worktree", "list", "--porcelain"])?);
        let w = index.parse::<usize>().ok().and_then(|i| list.get(i)).ok_or_else(|| anyhow!("that worktree is gone"))?;
        return Ok(Target::Uncommitted(PathBuf::from(&w.path)));
    }
    if !is_commit_id(id) {
        bail!("not a commit id");
    }
    let line = stdout(repo, &["rev-list", "--parents", "--max-count=1", id, "--"])?;
    let mut ids = line.split_whitespace().map(str::to_string);
    let commit = ids.next().ok_or_else(|| anyhow!("unknown commit"))?;
    Ok(Target::Commit(commit, ids.next()))
}

const DIFF_SAFE: [&str; 4] = ["--no-ext-diff", "--no-textconv", "--no-renames", "--no-color"];

fn untracked(dir: &Path) -> Result<Vec<String>> {
    Ok(stdout(dir, &["ls-files", "--others", "--exclude-standard", "-z", "--"])?.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// The files a row changed.
pub fn files(repo: &Path, id: &str) -> Result<Vec<FileChange>> {
    match target(repo, id)? {
        Target::Commit(commit, parent) => {
            let mut args = vec!["diff-tree", "-r", "--numstat", "-z", "--no-commit-id"];
            args.extend(DIFF_SAFE);
            match &parent {
                Some(parent) => args.extend([parent.as_str(), commit.as_str()]),
                None => args.extend(["--root", commit.as_str()]),
            }
            args.push("--");
            Ok(parse_numstat(&stdout(repo, &args)?))
        }
        Target::Uncommitted(dir) => {
            let mut args = vec!["diff", "--numstat", "-z"];
            args.extend(DIFF_SAFE);
            args.extend(["HEAD", "--"]);
            let mut changes = parse_numstat(&stdout(&dir, &args)?);
            for path in untracked(&dir)? {
                let added = std::fs::read(dir.join(&path)).ok().filter(|b| !b.contains(&0)).map(|b| b.iter().filter(|&&c| c == b'\n').count() as u64);
                changes.push(FileChange { path, added, removed: Some(0), untracked: true });
            }
            Ok(changes)
        }
    }
}

fn cut(mut text: String) -> String {
    if text.len() > MAX_DIFF_BYTES {
        let end = (0..=MAX_DIFF_BYTES).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
        text.truncate(end);
        text.push_str("\n@@ cut: the rest of this diff is not shown @@\n");
    }
    text
}

/// The diff of one file of a row, as unified diff text.
pub fn diff(repo: &Path, id: &str, path: &str) -> Result<String> {
    let literal = format!(":(literal){path}");
    let patch = |dir: &Path, range: &[&str]| {
        let mut args = vec!["diff"];
        args.extend(DIFF_SAFE);
        args.extend(range);
        args.extend(["--", &literal]);
        stdout(dir, &args)
    };
    let text = match target(repo, id)? {
        Target::Commit(commit, Some(parent)) => patch(repo, &[&parent, &commit])?,
        Target::Commit(commit, None) => {
            let mut args = vec!["diff-tree", "-r", "-p", "--root", "--no-commit-id"];
            args.extend(DIFF_SAFE);
            args.extend([commit.as_str(), "--", &literal]);
            stdout(repo, &args)?
        }
        Target::Uncommitted(dir) => {
            // Only a file git itself lists as new is read directly, so the
            // page cannot ask for anything else on disk.
            if untracked(&dir)?.iter().any(|p| p == path) {
                let bytes = std::fs::read(dir.join(path))?;
                if bytes.contains(&0) {
                    "Binary file (new, not yet tracked)".to_string()
                } else {
                    let body: String = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_DIFF_BYTES + 1)]).lines().map(|l| format!("+{l}\n")).collect();
                    format!("@@ new file, not yet tracked @@\n{body}")
                }
            } else {
                patch(&dir, &["HEAD"])?
            }
        }
    };
    Ok(cut(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, parents: &[&str]) -> Row {
        Row { id: id.into(), parents: parents.iter().map(|p| p.to_string()).collect(), short: String::new(), subject: String::new(), author: String::new(), time: 0, refs: Vec::new(), lane: 9 }
    }

    #[test]
    fn branches_keep_their_own_lane_until_they_meet() {
        // two branches off c, then d merged with a side commit
        let mut rows = [row("a", &["c"]), row("b", &["c"]), row("c", &["d"]), row("d", &["e", "s"]), row("s", &["e"]), row("e", &[])];
        let width = assign_lanes(&mut rows, None);
        assert_eq!(rows.iter().map(|r| r.lane).collect::<Vec<_>>(), [0, 1, 0, 0, 1, 0]);
        assert_eq!(width, 2);
        // The base branch keeps the left lane though another is listed first.
        let mut rows = [row("feature", &["root"]), row("main", &["root"]), row("root", &[])];
        assert_eq!(assign_lanes(&mut rows, Some("main")), 2);
        assert_eq!(rows.iter().map(|r| r.lane).collect::<Vec<_>>(), [1, 0, 0], "they meet on the left line");
    }

    #[test]
    fn git_output_is_parsed() {
        let list = parse_worktrees("worktree C:/r\nHEAD abc\nbranch refs/heads/main\n\nworktree C:/r/w\nHEAD def\ndetached\n\nworktree C:/gone\nHEAD 111\nprunable gitdir\n");
        assert_eq!(list.len(), 2);
        assert!(list[0].main && list[0].branch.as_deref() == Some("main"));
        assert_eq!((list[1].branch.as_deref(), list[1].head.as_str()), (None, "def"));
        assert_eq!(parse_status(" M a b.rs\0R  new.rs\0old.rs\0?? n\0"), ["a b.rs", "new.rs", "n"]);
        let log = parse_log("aaaa\x1fbbbb cccc\x1faa\x1fSubject | here\x1fMe\x1f5\x1e\nbbbb\x1f\x1fbb\x1froot\x1fMe\x1f4\x1e");
        assert_eq!((log.len(), log[0].parents.len(), log[1].parents.len()), (2, 2, 0));
        assert_eq!(log[0].subject, "Subject | here");
        let stat = parse_numstat("3\t1\ta.rs\0-\t-\timg.png\0");
        assert_eq!((stat[0].added, stat[0].removed, stat[1].added), (Some(3), Some(1), None));
        assert!(is_commit_id("abc123") && !is_commit_id("--output=x") && !is_commit_id("HEAD"));
    }

    /// A real repository: two branches that change the same line, a worktree
    /// with uncommitted work, and configuration that would run a program if
    /// any command here let it.
    #[test]
    fn a_repository_with_conflicting_branches_is_described() {
        let root = std::env::temp_dir().join(format!("cockpit-gitview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let sh = |dir: &Path, args: &[&str]| {
            let ok = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
            assert!(ok.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ok.stderr));
        };
        let write = |dir: &Path, name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        sh(&root, &["init", "-q", "-b", "main"]);
        sh(&root, &["config", "user.email", "t@example.invalid"]);
        sh(&root, &["config", "user.name", "T"]);
        sh(&root, &["config", "core.autocrlf", "false"]);
        write(&root, "f.txt", "one\n");
        write(&root, ".gitignore", "wt/\n");
        sh(&root, &["add", "."]);
        sh(&root, &["commit", "-qm", "start"]);
        sh(&root, &["worktree", "add", "-q", "wt/a", "-b", "feat-a"]);
        let a = root.join("wt/a");
        write(&a, "f.txt", "from a\n");
        sh(&a, &["commit", "-qam", "a changes f"]);
        write(&a, "new file.txt", "x\ny\n");
        write(&root, "f.txt", "from main\n");
        sh(&root, &["commit", "-qam", "main changes f"]);
        // Anything the repository's configuration names must not run.
        let marker = root.join("ran.txt");
        let script = format!("echo ran > \"{}\"", marker.display().to_string().replace('\\', "/"));
        sh(&root, &["config", "diff.external", &script]);
        sh(&root, &["config", "core.fsmonitor", &script]);

        let view = overview(&a).unwrap();
        assert_eq!(view.base, "main");
        assert_eq!(view.worktrees.len(), 2);
        assert_eq!(view.worktrees[1].changed, ["new file.txt"]);
        assert_eq!(view.rows[0].id, "wt:1");
        assert_eq!(view.rows.len(), 4);
        if view.can_try_merge {
            assert_eq!(view.conflicts.len(), 1);
            assert_eq!(view.conflicts[0].files, ["f.txt"]);
        }
        let repo = PathBuf::from(&view.repo);
        let tip = view.rows.iter().find(|r| r.subject == "a changes f").unwrap();
        assert_eq!(files(&repo, &tip.id).unwrap().len(), 1);
        assert!(diff(&repo, &tip.id, "f.txt").unwrap().contains("+from a"));
        let first = view.rows.iter().find(|r| r.subject == "start").unwrap();
        assert!(diff(&repo, &first.id, "f.txt").unwrap().contains("+one"));
        let new = files(&repo, "wt:1").unwrap();
        assert_eq!((new[0].path.as_str(), new[0].added, new[0].untracked), ("new file.txt", Some(2), true));
        assert!(diff(&repo, "wt:1", "new file.txt").unwrap().contains("+y"));
        // A path that is not part of the change is not read from disk.
        std::fs::write(root.join("../cockpit-gitview-secret.txt"), "secret").unwrap();
        assert!(!diff(&repo, "wt:1", "../../cockpit-gitview-secret.txt").unwrap_or_default().contains("secret"));
        assert!(diff(&repo, "--output=x", "f.txt").is_err());
        assert!(!marker.exists(), "the repository's configuration ran a program");
        let _ = std::fs::remove_file(root.join("../cockpit-gitview-secret.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
