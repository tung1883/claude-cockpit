# Cockpit desktop app

A window for cpit: the same accounts, sessions, saved layouts and handoff as the
terminal app, with panes drawn by xterm.js. It is built with Tauri and shares
the Rust code in `../rust`.

## Build and run (Windows)

```powershell
cd gui\src-tauri
cargo build --release
.\target\release\cockpit-gui.exe --dir C:\path\to\a\project
```

Without `--dir` it starts in the folder you run it from, or your home folder
when started from a shortcut. Keep `WebView2Loader.dll` next to the program
(the build puts it there). It needs the WebView2 runtime, which current Windows
has.

This is set up for the GNU Rust toolchain. GNU ld 2.40 crashes while linking
Tauri, so `.cargo/config.toml` uses `lld`, which ships with MinGW-w64 builds
such as WinLibs.

## Agents

| | Claude Code | Codex | Pi |
|---|---|---|---|
| Panes, new and resumed sessions | yes | yes | written, not run: Pi was not installed |
| Session list and preview | yes | yes | yes (read from real session files) |
| Usage and limit alert | yes (cpit's statusline) | yes (from its session files) | no |
| Working / asks-you status | yes | no | no |
| Hand off to another account | yes | no | no |

Each account has its own data folder, passed to the agent as
`CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `PI_CODING_AGENT_DIR`. A Codex or Pi
account can instead use the login you already have; cpit reads that folder
where it is and never deletes it.

From the terminal: `cpit add <name> --agent codex [--home <existing folder>]`.

Codex and Pi choose their own session ids. cpit learns a new one from the
session file that appears in the pane's folder, so two new panes of the same
account started in the same folder at the same moment could be matched the wrong
way round.

An older cpit does not know about agents: if it saves the account list, Codex
and Pi accounts turn into Claude accounts.

## In the window

- `Ctrl+Shift+N` new pane, `Ctrl+Shift+K` search. `Ctrl+K` is left to the agent.
- `Ctrl+C` copies when text is selected, else interrupts. `Ctrl+V` pastes.
  In an agent that uses the mouse, hold `Shift` while dragging to select.
- `Shift+Enter` starts a new line in an agent's prompt.
- Up to six panes are tiled; the others wait in the rail above.
- Closing the window stops the panes and saves the layout, which the app (or
  `cpit`) offers to restore. There is no background server.

## Screens

| Screen | What it does | Limits |
|---|---|---|
| Sessions | Read, resume and hand off; for Claude Code also rename, clone and delete | A session open in a pane cannot be deleted |
| Branches | Graph, diffs of commits and uncommitted work, warnings about branches that would conflict or touch the same file | Read-only. The trial merge covers committed work only. Git content filters such as git-lfs still run, as with `git status` |
| Prompt tree | A Claude Code session's prompts and where they fork, with the files edited and commands run for each | Read-only. It cannot resume an older branch. Edits made by shell commands or sub-agents are not counted. A passing test says nothing about what the test covers |
| Memory & notes | Edit `CLAUDE.md` or `AGENTS.md`, cpit's system prompts and Claude's memory files (`Ctrl+S` saves) | Refuses to save over a file that changed since it was opened |
| Settings | Desktop notifications, the dock and wallpaper, removing accounts | Removing asks for the account's name, and keeps a folder cpit did not make |

Not in the app yet: transcript editing and account sync. Use `cpit` for those.

## Testing without touching your accounts

Set `CPIT_DATA_DIR` to an empty folder: cpit and the app then keep everything
there. `CLAUDE_BIN`, `CODEX_BIN` and `PI_BIN` name stand-in programs.

## Third-party files

- `ui/vendor`: xterm.js 5.5.0 and its fit add-on 0.10.0 (MIT, see
  `xterm.LICENSE`).
- `ui/fonts.css`: Hanken Grotesk and JetBrains Mono (SIL Open Font License 1.1).
