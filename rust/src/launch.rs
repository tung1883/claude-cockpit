use crate::agent::{self, Agent};
use crate::workspace::{self, Start};
use crate::{notes, paths, plugin, session, ui};
use anyhow::Result;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

struct Target {
    command: PathBuf,
    prefix: Vec<PathBuf>,
    shell: bool,
}

/// What a running Claude Code session puts in the environment of the programs
/// it starts, to tell them whose they are. umbr may have been started by one
/// (from its shell); what umbr then starts is not part of that session, and
/// must not get its id or the token for messaging it. Settings a person might
/// set themselves, such as `CLAUDE_CODE_NO_FLICKER` or `NO_COLOR`, are left.
pub(crate) const SESSION_MARKERS: [&str; 12] = [
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "AI_AGENT",
];

fn drop_markers(cmd: &mut portable_pty::CommandBuilder) {
    for name in SESSION_MARKERS {
        cmd.env_remove(name);
    }
}

/// `drop_markers` for a program that takes over the terminal.
pub(crate) fn without_markers(cmd: &mut Command) -> &mut Command {
    for name in SESSION_MARKERS {
        cmd.env_remove(name);
    }
    cmd
}

/// Same resolved Claude binary as `launch()`, but as a `portable_pty`
/// CommandBuilder instead of a `std::process::Command` — for panels.rs,
/// which needs a PTY-attached child rather than one that simply inherits
/// this process's own stdio. Composes the system prompts the same way
/// `launch()` does (the per-session one only when resuming); returns the temp
/// file's path alongside so the caller can delete it when the pane closes.
/// `track` is where the session reports its id (see `workspace.rs`).
pub fn claude_pty_command(profile: &str, cwd: &Path, start: &Start, track: &Path) -> (portable_pty::CommandBuilder, Option<PathBuf>) {
    let mut cmd = pty_builder(claude_target());
    let resumed = match start {
        Start::Resume(id) => {
            cmd.arg("--resume");
            cmd.arg(id);
            Some(id.as_str())
        }
        Start::Fresh(id) => {
            cmd.arg("--session-id");
            cmd.arg(id);
            None
        }
        Start::Shell => None,
    };
    let sysprompt = write_system_prompt_file(profile, cwd, resumed);
    if let Some(path) = &sysprompt {
        cmd.arg("--append-system-prompt-file");
        cmd.arg(path);
    }
    if let Some(dir) = plugin::dir() {
        cmd.arg("--plugin-dir");
        cmd.arg(dir);
    }
    cmd.cwd(cwd);
    cmd.env("CLAUDE_CONFIG_DIR", paths::profile_dir(profile));
    // Tells the notify hook scripts that umbr raises its own notifications
    // for this pane (see notify.rs), so they stay quiet.
    cmd.env("UMBR_PANES", "1");
    // The names from before the rename too: hooks installed earlier look for them.
    cmd.env("CPIT_PANES", "1");
    cmd.env(workspace::TRACK_ENV, track);
    cmd.env("CPIT_TRACK_FILE", track);
    cmd.env_remove(crate::open::HOME_PANE_ENV);
    cmd.env_remove("CPIT_HOME_PANE");
    let settings = std::fs::read_to_string(paths::profile_dir(profile).join("settings.json")).ok();
    let chosen = std::env::var_os("CLAUDE_CODE_NO_FLICKER").is_some() || std::env::var_os("SSH_CONNECTION").is_some();
    if !chosen && wants_fullscreen(settings.as_deref()) {
        cmd.env("CLAUDE_CODE_NO_FLICKER", "1");
    }
    (cmd, sysprompt)
}

fn pty_builder(target: &Target) -> portable_pty::CommandBuilder {
    let mut cmd = bare_pty_builder(target);
    drop_markers(&mut cmd);
    cmd
}

fn bare_pty_builder(target: &Target) -> portable_pty::CommandBuilder {
    if target.shell {
        let mut c = portable_pty::CommandBuilder::new("cmd");
        c.arg("/C");
        c.arg(&target.command);
        c
    } else {
        let mut c = portable_pty::CommandBuilder::new(&target.command);
        for p in &target.prefix {
            c.arg(p);
        }
        c
    }
}

/// The command for a pane of `account`, whatever its agent, plus the temp
/// system-prompt file to delete when the pane closes (Claude only).
pub fn agent_pty_command(account: &str, cwd: &Path, start: &Start, track: &Path) -> Result<(portable_pty::CommandBuilder, Option<PathBuf>)> {
    let kind = agent::of(account);
    if kind == Agent::Claude {
        return Ok(claude_pty_command(account, cwd, start, track));
    }
    let mut cmd = pty_builder(&other_target(kind)?);
    for arg in kind.start_args(&agent::home(account)) {
        cmd.arg(arg);
    }
    if let Start::Resume(id) = start {
        for arg in agent::resume_args(account, id) {
            cmd.arg(arg);
        }
    }
    cmd.cwd(cwd);
    cmd.env(kind.home_env(), agent::home(account));
    cmd.env("UMBR_PANES", "1");
    cmd.env("CPIT_PANES", "1");
    cmd.env_remove(workspace::TRACK_ENV);
    cmd.env_remove(crate::open::HOME_PANE_ENV);
    Ok((cmd, None))
}

/// Whether a pane should force Claude's fullscreen renderer: unless the
/// profile's settings ask for the classic one. Left to itself, Claude turns
/// fullscreen off for good after two launches are killed while starting (as
/// closing a pane or umbr does), and the classic renderer has no scrolling in
/// the transcript view and no "jump to bottom".
fn wants_fullscreen(settings: Option<&str>) -> bool {
    let tui = settings.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()).and_then(|v| v.get("tui")?.as_str().map(str::to_string));
    tui.as_deref() != Some("default")
}

/// Whether the agent's program can be found.
pub fn installed(kind: Agent) -> bool {
    match kind {
        Agent::Claude => std::env::var_os("CLAUDE_BIN").is_some() || which::which("claude").is_ok(),
        other => other_target(other).is_ok(),
    }
}

/// How to start Codex or Pi; an error saying so when it is not installed.
/// `CODEX_BIN` / `PI_BIN` name the program when it is somewhere unusual.
fn other_target(kind: Agent) -> Result<Target> {
    let env = format!("{}_BIN", kind.id().to_uppercase());
    if let Ok(bin) = std::env::var(&env) {
        let lower = bin.to_lowercase();
        return Ok(Target { command: PathBuf::from(&bin), prefix: vec![], shell: lower.ends_with(".cmd") || lower.ends_with(".bat") });
    }
    resolve_shim(kind.id()).ok_or_else(|| anyhow::anyhow!("{} is not installed (no `{}` on PATH). Install it, or set {env}.", kind.title(), kind.id()))
}

/// The program behind `name` on PATH. On Windows an npm `.cmd` shim is looked
/// through to the `.exe` or script it runs, so Ctrl+C does not end up at
/// cmd.exe's "Terminate batch job (Y/N)?".
fn resolve_shim(name: &str) -> Option<Target> {
    if !cfg!(windows) {
        return which::which(name).ok().map(|command| Target { command, prefix: vec![], shell: false });
    }
    let marker_re = Regex::new(r#"(?i)%[~a-z0-9]*dp0%[\\/]?([^"'\s]+?\.(?:exe|js))"#).unwrap();
    for found in which::which_all(name).into_iter().flatten() {
        let ext = found.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if ext == "exe" {
            return Some(Target { command: found, prefix: vec![], shell: false });
        }
        if !matches!(ext.as_str(), "cmd" | "bat" | "ps1") {
            continue;
        }
        let dir = found.parent().unwrap_or(Path::new("."));
        let text = std::fs::read_to_string(&found).unwrap_or_default();
        // The script it runs is the last thing the shim names.
        let script = marker_re.captures_iter(&text).map(|c| dir.join(&c[1])).filter(|p| p.exists() && !p.ends_with("node.exe")).last();
        if let Some(hit) = script {
            if hit.extension().is_some_and(|e| e.eq_ignore_ascii_case("js")) {
                let node = which::which("node").unwrap_or_else(|_| PathBuf::from("node"));
                return Some(Target { command: node, prefix: vec![hit], shell: false });
            }
            return Some(Target { command: hit, prefix: vec![], shell: false });
        }
        return Some(Target { command: found, prefix: vec![], shell: true });
    }
    None
}

/// PTY command for a plain interactive shell in `cwd` (same shell choice as
/// `open_shell`), for hosting in a split pane.
pub fn shell_pty_command(cwd: &Path) -> portable_pty::CommandBuilder {
    let program = if cfg!(windows) {
        if which::which("pwsh").is_ok() {
            "pwsh".to_string()
        } else if which::which("powershell").is_ok() {
            "powershell".to_string()
        } else {
            std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into())
        }
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
    };
    let mut cmd = portable_pty::CommandBuilder::new(program);
    drop_markers(&mut cmd);
    cmd.cwd(cwd);
    // Inherited when umbr itself runs inside a pane; not this pane's.
    cmd.env_remove(workspace::TRACK_ENV);
    cmd.env_remove(crate::open::HOME_PANE_ENV);
    cmd
}

/// PTY command for umbr's own main screen as a pane. It asks for panes by
/// writing to `requests` (see `open.rs`).
pub(crate) fn home_pty_command(cwd: &Path, requests: &Path) -> Result<portable_pty::CommandBuilder> {
    let mut cmd = portable_pty::CommandBuilder::new(std::env::current_exe()?);
    drop_markers(&mut cmd);
    cmd.cwd(cwd);
    cmd.env_remove(workspace::TRACK_ENV);
    cmd.env(crate::open::HOME_PANE_ENV, requests);
    cmd.env("CPIT_HOME_PANE", requests);
    Ok(cmd)
}

/// The three umbr-managed system-prompt levels, coarse to fine:
/// profile-wide, then the project Claude starts in (`dir`), then (only when
/// resuming) this specific session. Composed into one string, in that order.
fn compose_system_prompt(profile: &str, dir: &Path, resume_session_id: Option<&str>) -> Vec<String> {
    let mut pieces = Vec::new();
    if let Some(text) = nonempty_content(&paths::system_prompt_in(&paths::profile_dir(profile))) {
        pieces.push(text);
    }
    pieces.extend(project_prompt(dir));
    if let Some(session_id) = resume_session_id {
        if let Some(session_path) = session::session_file_path(profile, session_id) {
            if let Some(text) = nonempty_content(&session::system_prompt_sidecar(&session_path)) {
                pieces.push(text);
            }
        }
    }
    pieces
}

/// The system prompt of the project `dir` is in, if it has one.
fn project_prompt(dir: &Path) -> Option<String> {
    nonempty_content(&paths::system_prompt_in(&notes::project_root(dir)))
}

/// Writes the composed system prompt to a unique temp file (or None if there
/// is nothing to append). The caller owns cleanup. Unique per call so
/// several panes launching at once don't clobber each other's file.
pub(crate) fn write_system_prompt_file(profile: &str, dir: &Path, resume_session_id: Option<&str>) -> Option<PathBuf> {
    let pieces = compose_system_prompt(profile, dir, resume_session_id);
    if pieces.is_empty() {
        return None;
    }
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = paths::root().join(format!(".launch-system-prompt-{}-{}.md", std::process::id(), seq));
    std::fs::write(&path, pieces.join("\n\n")).ok().map(|_| path)
}

/// Resolve how to start Claude. On Windows we avoid the `claude.cmd` shim so
/// Ctrl+C inside Claude does not drop to cmd.exe's "Terminate batch job
/// (Y/N)?" prompt — we run the real .exe (or `node cli.js`) that the shim
/// points at.
fn claude_target() -> &'static Target {
    static TARGET: OnceLock<Target> = OnceLock::new();
    TARGET.get_or_init(|| {
        if let Ok(bin) = std::env::var("CLAUDE_BIN") {
            let shell = bin.to_lowercase().ends_with(".cmd") || bin.to_lowercase().ends_with(".bat");
            return Target { command: PathBuf::from(bin), prefix: vec![], shell };
        }
        if !cfg!(windows) {
            return Target { command: PathBuf::from("claude"), prefix: vec![], shell: false };
        }

        let marker_re = Regex::new(r#"(?i)%[~a-z0-9]*dp0%[\\/]?([^"'\s]+?\.(?:exe|js))"#).unwrap();
        for shim in which::which_all("claude").into_iter().flatten() {
            let dir = shim.parent().unwrap_or(Path::new(".")).to_path_buf();
            let mut guesses: Vec<PathBuf> = Vec::new();
            let ext = shim.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if matches!(ext.as_str(), "cmd" | "bat" | "ps1") {
                if let Ok(text) = std::fs::read_to_string(&shim) {
                    if let Some(caps) = marker_re.captures(&text) {
                        guesses.push(dir.join(&caps[1]));
                    }
                }
            }
            guesses.push(dir.join("node_modules/@anthropic-ai/claude-code/bin/claude.exe"));
            guesses.push(dir.join("node_modules/@anthropic-ai/claude-code/cli.js"));
            if let Some(hit) = guesses.into_iter().find(|p| p.exists()) {
                if hit.extension().and_then(|e| e.to_str()).unwrap_or("").eq_ignore_ascii_case("js") {
                    let node = which::which("node").unwrap_or_else(|_| PathBuf::from("node"));
                    return Target { command: node, prefix: vec![hit], shell: false };
                }
                return Target { command: hit, prefix: vec![], shell: false };
            }
        }
        Target { command: PathBuf::from("claude.cmd"), prefix: vec![], shell: true }
    })
}

/// Spawn Claude with the profile's isolated config dir, inheriting stdio, and
/// wait for it to exit. Ctrl+C is handled once, globally, at process startup
/// (see main.rs) — nothing special needs to happen here for it.
/// Reads a file if it exists and has actual content, else None.
fn nonempty_content(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    if text.trim().is_empty() { None } else { Some(text) }
}

/// Whether these arguments start a session. A subcommand (`mcp list`) gets no
/// plugin flag.
fn takes_plugin(args: &[String]) -> bool {
    args.first().map_or(true, |a| a.starts_with('-'))
}

pub fn launch(profile: &str, args: &[String]) -> Result<i32> {
    launch_in(profile, args, None)
}

/// Like `launch`, but runs Claude with `cwd` as its working directory (the
/// cockpit's own folder when `None`).
pub fn launch_in(profile: &str, args: &[String], cwd: Option<&Path>) -> Result<i32> {
    let kind = agent::of(profile);
    if kind != Agent::Claude {
        let target = other_target(kind)?;
        let mut cmd = if target.shell {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(&target.command);
            c
        } else {
            let mut c = Command::new(&target.command);
            c.args(&target.prefix);
            c
        };
        without_markers(&mut cmd).args(kind.start_args(&agent::home(profile))).args(args).env(kind.home_env(), agent::home(profile)).env_remove(workspace::TRACK_ENV).env_remove(crate::open::HOME_PANE_ENV);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        return Ok(cmd.status().map(|s| s.code().unwrap_or(0))?);
    }
    let target = claude_target();
    let mut full_args = args.to_vec();
    // Umbr-managed, persisted system-prompt levels (see the Memory action
    // and the session action menu) — Claude Code itself has no concept of any
    // of this surviving between launches, only the --append-system-prompt*
    // flags for one invocation. Composed into a single file and appended,
    // since the flag only takes one path.
    let resume_id = args.iter().position(|a| a == "--resume").and_then(|i| args.get(i + 1)).map(|s| s.as_str());
    let start_dir = match cwd {
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let combined_path = write_system_prompt_file(profile, &start_dir, resume_id);
    if let Some(path) = &combined_path {
        full_args.push("--append-system-prompt-file".to_string());
        full_args.push(path.to_string_lossy().to_string());
    }
    if takes_plugin(args) {
        if let Some(dir) = plugin::dir() {
            full_args.push("--plugin-dir".to_string());
            full_args.push(dir.to_string_lossy().to_string());
        }
    }
    let mut cmd = if target.shell {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(&target.command);
        c.args(&full_args);
        c
    } else {
        let mut c = Command::new(&target.command);
        c.args(&target.prefix).args(&full_args);
        c
    };
    without_markers(&mut cmd).env("CLAUDE_CONFIG_DIR", paths::profile_dir(profile));
    // Not a pane: it must not report into one umbr may be running inside.
    cmd.env_remove(workspace::TRACK_ENV);
    cmd.env_remove(crate::open::HOME_PANE_ENV);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let result = cmd.status();
    if let Some(path) = &combined_path {
        let _ = std::fs::remove_file(path);
    }
    match result {
        Ok(status) => Ok(status.code().unwrap_or(0)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "{}",
                ui::color::red(&format!("Claude CLI not found ({}). Install Claude Code or set CLAUDE_BIN to its full path.", target.command.display()))
            );
            Ok(1)
        }
        Err(error) => {
            eprintln!("{}", ui::color::red(&format!("Could not launch Claude CLI: {error}")));
            Ok(1)
        }
    }
}

/// Open a file in the user's editor ($VISUAL / $EDITOR, else notepad/nano),
/// inheriting stdio, and wait for it to close. Handles a multi-word command
/// like "code --wait".
pub fn open_in_editor(file: &Path) -> Result<()> {
    let editor_cmd = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| if cfg!(windows) { "notepad".into() } else { "nano".into() });
    let parts = split_command(&editor_cmd);
    let (cmd, rest) = parts.split_first().map(|(c, r)| (c.clone(), r.to_vec())).unwrap_or((editor_cmd.clone(), vec![]));
    let mut command = Command::new(&cmd);
    command.args(&rest).arg(file);
    match command.status() {
        Ok(_) => Ok(()),
        Err(error) => {
            eprintln!("{}", ui::color::red(&format!("Could not open editor ({cmd}): {error}")));
            eprintln!("{}", ui::color::dim("Set $env:EDITOR to your preferred editor."));
            Ok(())
        }
    }
}

/// Drops into a real interactive shell in `cwd`, inheriting stdio, and
/// waits for it to exit. A side channel for things like git that never
/// touches Claude's process or transcript — the whole point of it existing
/// separately from Claude's own Bash tool.
pub fn open_shell(cwd: &Path) -> Result<()> {
    let mut cmd = if cfg!(windows) {
        // This platform's primary shell is PowerShell — prefer it over
        // dropping to cmd.exe when it's actually on PATH.
        if which::which("pwsh").is_ok() {
            Command::new("pwsh")
        } else if which::which("powershell").is_ok() {
            Command::new("powershell")
        } else {
            Command::new(std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()))
        }
    } else {
        Command::new(std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()))
    };
    without_markers(&mut cmd).current_dir(cwd);
    match cmd.status() {
        Ok(_) => Ok(()),
        Err(error) => {
            eprintln!("{}", ui::color::red(&format!("Could not launch a shell: {error}")));
            Ok(())
        }
    }
}

/// Splits "code --wait" into ["code", "--wait"], respecting simple double quotes.
fn split_command(s: &str) -> Vec<String> {
    let re = Regex::new(r#"[^\s"]+|"[^"]*""#).unwrap(); // matches launch.js's split-on-quoted-words
    re.find_iter(s).map(|m| m.as_str().trim_matches('"').to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_are_fullscreen_unless_settings_say_classic() {
        assert!(wants_fullscreen(None));
        assert!(wants_fullscreen(Some("{}")));
        assert!(wants_fullscreen(Some(r#"{"tui":"fullscreen"}"#)));
        assert!(!wants_fullscreen(Some(r#"{"tui":"default"}"#)));
    }

    #[test]
    fn the_project_prompt_comes_from_the_folder_given() {
        let root = std::env::temp_dir().join(format!("umbr-prompt-{}", std::process::id()));
        let deeper = root.join("src");
        std::fs::create_dir_all(&deeper).unwrap();
        assert!(Command::new("git").args(["init", "-q"]).current_dir(&root).status().unwrap().success());
        std::fs::write(root.join(".cockpit-system-prompt.md"), "theirs").unwrap(); // as it was named before the rename
        assert_eq!(project_prompt(&deeper).as_deref(), Some("theirs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn panes_do_not_belong_to_the_session_that_started_umbr() {
        for name in SESSION_MARKERS {
            std::env::set_var(name, "theirs");
        }
        std::env::set_var("NO_COLOR", "1");
        let target = Target { command: PathBuf::from("x"), prefix: vec![], shell: false };
        let panes = [pty_builder(&target), shell_pty_command(Path::new(".")), home_pty_command(Path::new("."), Path::new("r")).unwrap()];
        for cmd in panes {
            assert!(SESSION_MARKERS.iter().all(|name| cmd.get_env(name).is_none()));
            assert!(cmd.get_env("NO_COLOR").is_some(), "a person's own setting stays");
        }
        for name in SESSION_MARKERS {
            std::env::remove_var(name);
        }
        std::env::remove_var("NO_COLOR");
    }

    #[test]
    fn only_sessions_take_the_plugin() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(takes_plugin(&args(&[])));
        assert!(takes_plugin(&args(&["--resume", "x"])));
        assert!(!takes_plugin(&args(&["mcp", "list"])));
    }
}
