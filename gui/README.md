# Tayson desktop app

A window for tayson: the same accounts, sessions, saved layouts and handoff as the
terminal app, with panes drawn by xterm.js. It is built with Tauri and shares
the Rust code in `../rust`.

## Install (Windows)

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install-desktop.ps1
```

This builds the installer (`cargo tauri build`, which needs `cargo install
tauri-cli`), installs it for your user in `%LOCALAPPDATA%\Tayson` without
asking for admin rights, and opens the app. It is listed in Windows' installed
apps with an uninstaller, and in the Start menu.

Run the same command to update. The installer closes a running Tayson first,
so its panes stop; when it opens again it offers to restore them, and each
agent continues its session. `-SkipBuild` installs the installer built last
time. The installer alone is
`gui\src-tauri\target\release\bundle\nsis\Tayson_<version>_x64-setup.exe`.

## Build and run without installing

```powershell
cd gui\src-tauri
cargo build --release
.\target\release\tayson-gui.exe --dir C:\path\to\a\project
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
| Usage and limit alert | yes (tayson's statusline) | yes (from its session files) | no |
| Working / asks-you status | yes | no | no |
| Hand off to another account | yes | no | no |
| Prompt tree | yes | yes (older formats: prompts only) | written, not run |
| Branch from an older prompt | yes | yes | written, not run |

Each account has its own data folder, passed to the agent as
`CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `PI_CODING_AGENT_DIR`. A Codex or Pi
account can instead use the login you already have; tayson reads that folder
where it is and never deletes it.

From the terminal: `tayson add <name> --agent codex [--home <existing folder>]`.

Codex and Pi choose their own session ids. tayson learns a new one from the
session file that appears in the pane's folder, so two new panes of the same
account started in the same folder at the same moment could be matched the wrong
way round.

An older tayson does not know about agents: if it saves the account list, Codex
and Pi accounts turn into Claude accounts.

## In the window

- Panes do not get the variables that mark a running Claude Code session, even
  if the app was started from one. `NO_COLOR` is passed on like any setting.
- Codex fails to start when its account folder's path is too long for its
  background server's socket (about 64 characters); such panes run with
  `--no-daemon`.
- `Ctrl+Shift+N` new pane, `Ctrl+Shift+K` search. `Ctrl+K` is left to the agent.
- `Ctrl+C` copies when text is selected, else interrupts. `Ctrl+V` pastes.
  In an agent that uses the mouse, hold `Shift` while dragging to select.
- `Shift+Enter` starts a new line in an agent's prompt.
- Up to six panes are tiled; the others wait in the rail above.
- Closing the window stops the panes and saves the layout, which the app (or
  `tayson`) offers to restore. There is no background server.

## Screens

| Screen | What it does | Limits |
|---|---|---|
| Sessions | Read, resume and hand off; for Claude Code also rename, clone and delete | A session open in a pane cannot be deleted |
| Branches | Graph, diffs of commits and uncommitted work, warnings about branches that would conflict or touch the same file | Read-only. The trial merge covers committed work only. Git content filters such as git-lfs still run, as with `git status` |
| Map | The repository's modules and references, what each worktree changed and which panes work there, loops, and for a module the prompts that recorded edits to it and the rules about it. Areas can be dragged into an order, kept in `.cockpit/map.json` | Read-only. Rust, Python, Java, Go, C, C++ and Zig are parsed (their tests left out); JavaScript is matched by text. Calls through traits, interfaces or values, and what is decided while the code runs, are not seen. Only edits made with an edit tool are tied to prompts |
| Docs | `docs/architecture`: which pages no longer match the code, what an update changes, and the diagrams. Writes only when asked, only what was shown | The app draws its own diagrams; GitHub lays out the Mermaid its own way. "Up to date" is about diagrams, not your text |
| Rules | Rules in `.cockpit/rules.json` linked to code, flagged when it changes here or in another worktree, with their tests | A test runs only once its exact command is approved here; one at a time, stopped after 15 minutes or when the app closes. A pass shows only what the command checks. See "Map, docs and rules" in the main README |
| Processes | State and sequence diagrams from `docs/architecture/flows`, the code each step names, and a request to copy to an agent that drafts one. States, steps and participants are added, renamed, linked and deleted in place, which edits the page; states can be dragged (kept in `.cockpit/layout.json`) and participants reordered. Marked reviewed by you, flagged when the linked code or the diagram changes. A page's Quint model can be checked from its Model tab, with the steps to a failure shown | The app draws a part of Mermaid and lists the lines it leaves out. “Reviewed” is your word, not a proof. Checking needs Node and Java; it asks before installing Quint, runs one check at a time and stops after 10 minutes |
| Prompt tree | A graph of a session's prompts and the branches made from them, with the files edited and commands run for each. Updates while the agent works. **Branch from here** continues from an older prompt | See below |
| Memory & notes | Edit `CLAUDE.md` or `AGENTS.md`, tayson's system prompts and Claude's memory files (`Ctrl+S` saves) | Refuses to save over a file that changed since it was opened |
| Transcript editor (from Sessions) | Claude Code only: search, edit a block's text or JSON, delete blocks with their tool results, end a session after a turn (here or as a fork), undo | Nothing is written until **Save**, which keeps a backup. Saving is refused if the file changed since it was opened or the session is open in a pane of this app; close it everywhere else yourself |
| Settings | Desktop notifications, the dock and wallpaper, removing accounts | Removing asks for the account's name, and keeps a folder tayson did not make. **Copy to…** copies plugins, skills and MCP servers to another Claude Code account: skills and MCP servers with the same name are replaced, chosen plugins are added to the ones it has (refused if a marketplace name stands for two different places), and an account with open panes is refused |

Not in the app: the terminal editor's pins. Use `tayson` for those.

## Branching from an older prompt

**Continue after** makes a new session holding the history up to the end of the
chosen prompt. **Ask it again** keeps only what came before it and copies the
prompt, to paste and change. The session branched from is only read.

- Only the conversation goes back. Files on disk stay as they are.
- A Claude Code branch, fork or clone gets its own copy of the file history, so
  Claude's code rewind works in it for the prompts it holds. It also gets the
  saved tool outputs and sub-agent transcripts it names (a clone gets all of
  them, and the task list), so the original can be deleted.
- A small `*.cpit-branch.json` beside the new session records where it came
  from, which is how both appear in one graph. Branches made by the agent itself
  (`--fork-session`, `codex fork`) are not linked.
- In Codex, a prompt typed while it was already working shares a turn and
  cannot be split off.
- Checked with Claude Code 2.1.332 and Codex 0.172.0 against a stand-in model
  server, both non-interactively and in live panes: a resumed branch sent the
  history up to the chosen prompt and nothing after it.
- The branch format follows what those versions write, which can change.
- Edits made by shell commands or sub-agents are not counted. A passing test
  says nothing about what the test covers.

## Testing without touching your accounts

Set `CPIT_DATA_DIR` to an empty folder: tayson and the app then keep everything
there. `CLAUDE_BIN`, `CODEX_BIN` and `PI_BIN` name stand-in programs.

## Third-party files

- `ui/vendor`: xterm.js 5.5.0 and its fit add-on 0.10.0 (MIT, see
  `xterm.LICENSE`).
- `ui/fonts.css`: Hanken Grotesk and JetBrains Mono (SIL Open Font License 1.1).
