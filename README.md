# Umbr

A small, local companion for Claude Code, Codex and Pi. The name is from the
umbra, the darkest part of the moon's shadow, where a total eclipse happens; the
logo is the eclipse's "diamond ring", the dark moon with one last bead of light.
The sources are in `gui/src-tauri/icons/source/`.

- `CLAUDE_CONFIG_DIR` account isolation from `claude-multi`;
- explicit transcript handoff between profiles;
- a compact two-line statusline inspired by Claudefy;
- no API proxy, telemetry, credential parsing, or dependency install.

## Install

Requirements: Rust and Claude Code already installed.

The desktop app installs separately: see [gui/README.md](gui/README.md).

```powershell
cargo install --path rust --bin umbr --bin ub
umbr add personal
umbr add work
```

After profiles are created, the command is simply:

```powershell
umbr   # or the short name: ub
```

Umbr keeps its data in `~/.umbr`. A copy installed under an earlier name keeps
using its folder (`~/.tayson` or `~/.claude-cockpit`) where it is, for as long
as there is no `~/.umbr`; `scripts/migrate-data-dir.ps1` moves it there.

What was named after the earlier names is read as before and written under the
new name:

| Before | Now |
|---|---|
| `CPIT_*`, `CLAUDE_COCKPIT_*` settings | `UMBR_*` (the old names still work) |
| `.cockpit/` in a repository | `.umbr/` (moved the first time umbr looks) |
| `.cockpit-system-prompt.md`, `.cockpit-quota.json` | `.umbr-system-prompt.md`, `.umbr-quota.json` |
| `<!-- cockpit:begin ... -->`, `cockpit:model`, `cockpit:flow-reviewed` in pages | `umbr:` (a page keeps its old markers until umbr rewrites it) |
| `*.cpit-branch.json` | `*.umbr-branch.json` |
| `# ccpit` in `.gitignore`, `ccpit:path` in the master notes | `# umbr`, `umbr:path` |

It opens a colored account picker and launches Claude with the selected isolated
profile. The picker is a loop: when you exit Claude (`/exit`, or Ctrl+C twice)
you return to the main screen instead of the shell, so switching accounts never
means retyping the command. Press `q` or `Esc` in the menu to leave entirely.

Navigate with Up/Down (or `k`/`j`), `Enter` to launch, `→` to inspect the
selected account, `a` to add an account, `i` to import an existing login, `d` to
delete the selected profile (type its name to confirm), `s` to sync, `r` to
refresh the session counts, `q`/`Esc` to quit.

`→` opens a read-only detail view: account identity (email, plan, org, token
expiry), activity and storage (startups, session count and size, disk usage),
and a list of every plugin, skill, and MCP server with its on-disk size and a
rough token estimate. `Enter` on any of those opens a per-item screen — version,
install date, commit, markdown/instruction size, contents for a plugin;
description and files for a skill; type and command for an MCP server. Token
figures are estimates (instruction bytes ÷ 4), not live tool budgets.

To reuse an account you are already logged into on this machine, import its
config instead of logging in again — this keeps its sessions, plugins, skills,
and settings:

```powershell
ub import main            # copies ~/.claude + ~/.claude.json into profile "main"
ub import main <dir>      # or copy from a specific config dir
```

Close any running Claude Code before importing so the copy is consistent.

Delete a profile from the command line with an explicit confirmation flag:

```powershell
ub delete main --yes
```

### Sharing plugins, skills, and MCP servers between profiles

Profiles are isolated, but you can copy this state from one into another with
`sync` (menu key `s`, or the command):

```powershell
ub sync main work            # copy plugins + skills + MCP servers
ub sync main work plugins    # just one of: plugins | skills | mcp | all
```

In the menu, `s` on a profile opens the sync flow: pick the target account, then
tick which kinds to copy. Press `→` on a kind to open its individual items
(specific plugins / skills / MCP servers) and pick a subset; `→ Go` runs it.

It is additive — nothing in the target is removed. Plugin enablement is merged
into `settings.json` (`enabledPlugins`, `extraKnownMarketplaces`), skills are
copied per-directory, MCP servers are merged by name into `settings.json` and
`.claude.json`. Restart Claude Code in the target profile afterward.

### Do profiles share anything?

No — each profile is a separate `CLAUDE_CONFIG_DIR`, so **user memory
(`<profile>/CLAUDE.md` and `<profile>/memory/`), credentials, sessions,
plugins, skills, MCP servers, and settings are per-profile**. Importing copies
them once; they diverge afterward.

The only shared state is whatever lives inside a project you open — a repo's
own `./CLAUDE.md` and `./.claude/` are read from the working directory, not the
config dir, so every profile sees the same project-level memory when working in
that repo.

Non-interactive dashboard and operational views are also available:

```powershell
umbr dashboard
umbr sessions work
umbr open work
umbr sessions --all
```

Adding an account creates its isolated profile; authenticate it with `/login` when Claude opens.

Use `handoff` (or `h` on the main screen) to continue a transcript under another account. Umbr also does this on its own: the statusline hook caches the last quota reading it saw for a profile, and after Claude exits with that profile at its 5h/7d cap, the main screen copies the just-run session to whichever other profile has the most headroom and offers to resume it there. With plain Claude, stdio is inherited straight through to the terminal, so this happens right after that process exits. umbr's panes check while Claude runs (see Auto-handoff).

Each profile has its own credentials, sessions, plugins, and settings under:

```text
%USERPROFILE%\.umbr\profiles\<name>
```

Authenticate each one independently:

```powershell
umbr login personal
# inside Claude: /login

umbr login work
# inside Claude: /login
```

Run them in separate terminals:

```powershell
umbr run personal
umbr run work
```

Every profile gets umbr's statusline automatically — `add` and `import`
both wire it into that profile's `settings.json` (on import, only if the
imported config doesn't already have a `statusLine` of its own). To (re)install
it by hand, e.g. after editing settings.json directly:

```powershell
umbr install-statusline work
```

This backs up an existing `settings.json`, adds Claude Code's `statusLine` command, and uses the profile-specific status renderer. Restart Claude Code after installing it.

## Session handoff

Profiles intentionally do not share sessions. To continue a session under another account:

```powershell
umbr handoff <session-id> personal work
umbr run work --resume <session-id>
```

Or from inside the cockpit: press `h` on a profile, pick the session, then pick the target profile — it offers to launch the resumed session right there.

The handoff copies the session locally: the transcript (without thinking blocks, which only work on the account that made them), its sub-agent transcripts and saved tool outputs, the file history that code rewind uses, and any session system prompt. Paths to saved outputs are changed to the copies. The next Claude turn will resend that history as context, so the copy itself costs no tokens but the resumed turn does consume context/quota.

### Auto-handoff

umbr's statusline hook writes `.umbr-quota.json` into each profile's config dir on every render, recording the last-seen 5h/7d usage percentages (it can only see this while Claude is running and calling the statusline command — it has no visibility into a running Claude process otherwise). When you exit Claude and that cache says the profile you were just in hit ≥95% on either window, the main screen picks whichever other profile has the lowest cached usage, copies the session you were just running to it, and asks whether to resume it there immediately. A window whose reset time has passed no longer counts.

That is how plain Claude works. In umbr's panes the cache is checked every few seconds instead: a pane whose account hits the limit is marked `limit` and announced once. `Ctrl+\` then `o` hands the focused pane's session to another account and resumes it in the same place; it works on any Claude pane, at any time. It refuses if the target account already has a copy of that session.

## Transcript editor (umbr)

Open a session from the sessions browser to edit it block by block.

- `/` searches the full text of every block, `n` / `N` move between matches, `f`
  filters. `v` reads a whole block and opens at the match.
- `o` opens the outline: one line per prompt, slash command or `!` command, with
  the number of tool calls and edited files, plus compactions, notices and pinned
  parts. `Enter` jumps there.

## Table of contents in a live session (umbr)

Sessions started by umbr load a small Claude Code plugin. Type `/toc` for a pane
listing your prompts, slash commands and `!` commands, each with its tool and
edited-file counts, and a preview of the selected one.

- `↑` / `↓` move, starting at the newest and going round at either end. `Enter` opens the detail: the prompt,
  everything Claude replied to it and the edited files. There `↑` / `↓` scroll,
  `Enter` scrolls the conversation to the prompt and `Esc` goes back.
- `s` searches prompts and edited file names; `Enter` goes to the matches, and
  `s` there clears the filter.
- `Esc` closes the pane. To search the whole conversation, use Claude Code's own
  `Ctrl+O` then `/`.
- Jumping needs Claude Code's fullscreen mode; otherwise the detail says why it
  could not. The pane docks beside the chat from 110 columns, else it sits
  above the prompt without the preview.
- After a compaction only the later prompts are listed. The transcript editor's
  outline (`o`) has all of them.
- It needs a Claude Code version with plugin hooks modules. Set
  `UMBR_NO_PLUGIN=1` to start without it.

## Agents and the desktop app

An account is for Claude Code, Codex or Pi:
`umbr add <name> --agent codex [--home <existing folder>]`. Handoff and
transcript editing are Claude Code only. The desktop app, and what each agent
supports, are described in [gui/README.md](gui/README.md).

## Map, docs and rules (umbr)

Run these inside a git repository. None of them uses AI.

```
umbr map                 modules, areas and dependency loops
umbr docs check          are the pages in docs/architecture current? exit 1 if not
umbr docs write          write or update them
umbr rules check         what needs a look: exit 1 if anything does
umbr rules run <id>      run a rule's test
```

- **Map.** Each Rust, Python, Java, Go, C, C++, Zig or JavaScript/TypeScript
  file is a module. All but JavaScript and TypeScript are parsed, and their
  tests left out; JavaScript is matched by text. A Go file refers to the files
  that declare the names it uses; a C or C++ file to the headers it includes;
  a Zig file to the files it imports. To group modules your way, add
  `.umbr/map.json`: `{"areas":[{"name":"…","paths":["src/x/","src/y.rs"]}]}`.
  Dragging areas in the desktop app keeps their order there too, as `"order"`.
- **Docs.** A package diagram and each area's modules and public types, as
  Markdown with Mermaid. Only the text between `umbr:begin` and
  `umbr:end` is replaced.
- **Rules.** `.umbr/rules.json` holds what must hold, the code it is about
  (a file, or in Rust, Python, Java, Go, C, C++ or Zig one function, type or method) and an optional test command. A
  rule is flagged when that code changes, ignoring comments and layout, here or
  in another worktree's own work. A test runs only after you approve that exact
  command on this computer, because the file comes with the repository. Results
  are kept on this computer with the commit and a hash of the code they ran on.

A flag does not mean a rule is broken, and a passing test shows only what the
command checks.

**Processes.** Pages in `docs/architecture/flows/` hold Mermaid state or
sequence diagrams that you write, or ask an agent to draft. A comment above a
step links the code that does it:

```
%% code: rust/src/handoff.rs#copy_between
checking --> refused : target already has it
```

In the desktop app's Processes screen, states, steps and participants can be
added, renamed, linked to code and deleted, which edits the page's Mermaid.
Dragging a participant changes their order in the page. Dragging a state
changes only where umbr draws it, kept in `.umbr/layout.json`; GitHub lays
diagrams out its own way.

A page is a draft until a person marks it reviewed, which only the desktop
app's Processes screen does. `umbr docs check` then reports it when the linked
code or the diagram changes, and when a link leads nowhere. Nothing checks that
a diagram is right, and steps without a link are not watched.

**Models.** A process page can name a [Quint](https://quint-lang.org) model of
itself, in a comment GitHub does not show:

```
<!-- umbr:model docs/models/handoff.qnt main=locked invariant=safe -->
```

The Processes screen's Model tab then has **Check model**, which tries every
reachable state of the model for one where the invariant is false, and shows
the steps to it if there is one. It needs Node and Java 17 or newer; the first
check asks before installing Quint into umbr's data folder, and Quint then
downloads its model checker into `~/.quint`. A result says which version of the
model it is about. A model describes the code: that it holds says nothing about
code it leaves out. See `docs/models/README.md`.

## The terminal app and the desktop app at once

They can run side by side. Each writes down which panes it is running, and
neither opens a session the other has open, edits or deletes it, or removes
a worktree a pane of the other works in; it says where the session is open
instead. A session started outside panes (umbr with session wrapping off) is
not written down, and versions before this one do not write down which panes
are running: all their panes count as running.

## Panes: opening (umbr)

With session wrapping on, everything that opens Claude (an account, resume, hand-off) opens a pane, beside the running ones if there are any.

- The add-pane picker (`p`, or `F7` in a split) has three columns: account,
  folder, session. `←` / `→` change column. `Enter` on an account or folder
  starts a new session; on a session it resumes it. `/` searches every
  account's sessions, `w` marks a folder for a new worktree.
- A session that is already open is focused instead of opened twice.
- `Ctrl+\` then `m` opens the main screen as a pane. What you open from it
  becomes another pane; `q` closes it. It is not saved with the layout.
- `Ctrl+B` (or `Ctrl+\` then `d`) goes to the full main screen and leaves the
  panes running.

## Panes: typing, mouse and folders (umbr)

- Pasting several lines into a pane arrives as one paste, not one submit per
  line.
- Ctrl+`←` / `→` move by a word; other modified movement keys reach the program
  too.
- Clicking in the focused pane reaches its program; clicking another pane only
  focuses it. Dragging selects and copies.
- Directory prompts show the folders under what you typed in a grid. `Tab` and
  Shift+`Tab` cycle through them (a lone match opens at once); `Enter` or a
  slash opens the one reached and `Esc` brings back what you typed. `Enter`
  again confirms. Ctrl+`Backspace` (or Alt+`↑`) goes up a folder. `↑` / `↓`
  enter the grid: there the arrows move, `Enter` opens and `Esc` returns to
  typing.

## Restoring panes (umbr)

umbr saves which panes are open: account, folder, worktree, layout and the
Claude session each is in (following `/clear` and `/resume`). At the next start
it asks whether to restore them; `o` on the home screen lists saved layouts
(`d` discards one).

- `Ctrl+Q`, closing the window, a crash or a reboot keep every pane. A pane you
  close (`F8`) or that exits normally (`/exit`) is dropped; one that fails stays.
- A pane whose folder, worktree or account is gone is skipped, with the reason.
- Only panes are saved, not sessions opened with session wrapping turned off.
- Following `/clear` and `/resume` uses a hook in umbr's plugin, so it is off
  with `UMBR_NO_PLUGIN=1`.

## Statusline

Claude Code statusline commands receive JSON on stdin. Configure the `statusLine` command in the profile’s `settings.json` to invoke `src/statusline.js`, for example on Windows:

```json
{
  "statusLine": {
    "type": "command",
    "command": "node C:/path/to/umbr/src/statusline.js"
  }
}
```

The output matches Claude's own UI vibe — one warm orange accent, everything
else quiet — with a leading `✻` mark and `·` separators:

```text
✻ my-project · main · 12± · 3d · Opus 4.7 · 01:33 GMT+7 46m
  ctx 84% · 5h 24% 06:33 · 7d 17% · $8.42 · +616 -215 · 164.3k
```

Meter percentages are green under 50%, yellow under 80%, red above.

It reads project, branch, changes, commit age, Node version, model, session timing, context, cost, quota fields, token counts, and Git diff stats when those fields are present. Unknown fields degrade to `--`; it never fails the Claude session because a status value is unavailable.

Set the clock timezone with `UMBR_TZ`, defaulting to `Asia/Bangkok`.

Color themes are selectable with `UMBR_THEME`: `default`, `ocean`, `dracula`, `nord`, or `mono`.

```powershell
$env:UMBR_THEME = 'dracula'
node src/cli.js run work
```

Set it before starting Claude so the statusline process inherits the theme. Set `NO_COLOR=1` to disable ANSI colors.

## Project notes: TODO.md / PLAN.md

Every project you launch Claude into through `ub` (any of `run`/`login`/`ub <profile>`/picking an account from the menu) automatically gets:

- a `TODO.md` and `PLAN.md` at the project root (the git top-level if it's a repo, else the directory you ran `ub` from) — created once, from an empty skeleton, and never overwritten if they already exist;
- a `.gitignore` entry for both, added inside a `# umbr` marker block so re-running never duplicates it. This happens whether or not the directory is a git repo. If either file was already tracked by git, umbr prints a note to `git rm --cached` it yourself rather than doing that automatically;
- live, two-way sync with one global master `TODO.md`/`PLAN.md` for as long as that Claude session runs: edit the project's file and it's mirrored into that project's section of the master file; edit the project's section in the master file and it flows back down. Each project gets one section in the master file, keyed by its path (`<!-- umbr:path=... -->`) so renaming a project's directory doesn't lose the link as long as the path itself is unchanged, and two projects with the same folder name never collide.

Conflict rule is last-write-wins: whichever side changed more recently (tracked by content hash, falling back to file mtime when neither side has prior sync history) overwrites the other. A reconciliation pass also runs once at the start and end of every session, to catch edits made while nothing was watching.

Master files default to `~/.umbr/TODO.md` and `.../PLAN.md`; point them elsewhere with `UMBR_NOTES_DIR`. Turn the whole feature off with `UMBR_NOTES=0`.

If notes syncing ever seems to hang, set `UMBR_NOTES_DEBUG=1` before reproducing it — every step (git calls, file ensure, reconcile, watch setup/teardown) gets a timestamped line in `~/.umbr/notes-debug.log`. The last line before it hangs is the call that never returned.

**View/edit from the main screen**: press `n`, pick a file, and `Enter` opens it in umbr's own small built-in text editor right there in the terminal — no notepad, no external process. Arrow keys to move, type to insert, `Backspace`/`Delete`, `Ctrl+S` to save without leaving, `Esc` to save and exit, `Ctrl+C` to bail without saving. Press `e` instead of `Enter` if you'd rather open it in `$VISUAL`/`$EDITOR` (falls back to `notepad`/`nano`). Either way, closing it triggers an immediate two-way sync before you're back at the menu. Sync from the command line without opening anything: `ub notes [dir]`.

```powershell
$env:UMBR_NOTES_DIR = 'C:\Users\you\notes'
$env:UMBR_NOTES = '0'   # disable entirely
```

## Design boundaries

This project does not mutate Claude's live credential files. Auto-handoff only ever copies a session transcript between profiles you already own once one hits its own usage cap — it never bypasses a limit, just moves the conversation to an account that has headroom. Use it only across accounts you own and in accordance with Anthropic's terms.
