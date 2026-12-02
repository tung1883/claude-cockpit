// Split-screen: N Claude sessions side by side in one cockpit-owned
// terminal, each backed by its own real PTY (portable-pty) whose ANSI
// output is parsed into an offscreen grid (vt100) and composited into its
// own column instead of the child owning the whole console.
//
// Why a PTY host on Windows has to answer "\x1b[6n" (Cursor Position
// Report request), and answer it in one write — see `process_output`:
// portable-pty always creates the pseudoconsole with INHERIT_CURSOR, which
// makes conhost send that query the moment the first child connects and
// then block *the child's console connect* (the child sits in
// KERNELBASE!ConsoleInitialize forever, and dies with STATUS_DLL_INIT_FAILED
// 0xC0000142 if the conhost is later killed) until a well-formed reply
// arrives. See PLAN.md for the full history of chasing this.
use crate::clipboard;
use crate::conpty;
use crate::agent::{self, Agent};
use crate::agent_data;
use crate::dirpick;
use crate::open::{self, OpenRequest};
use crate::pane_picker::{self, Choice, Column, Cursor, FolderRow};
use crate::sessions;
use crate::notify;
use crate::osc7501;
use crate::sidebar::{self, HasMeta, Mode, PaneMeta, Status, WorktreeInfo};
use crate::workspace::{self, SavedPane, Start};
use crate::{input::read_key, launch, layout, picker, profiles::Profile, quota, session, settings, ui, worktree};
use anyhow::Result;
use vt100::{MouseProtocolEncoding, MouseProtocolMode};
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use portable_pty::{native_pty_system, Child, MasterPty, PtySize};
use std::collections::{HashSet, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Pane {
    /// Everything the pane list and the mode rules need (see `sidebar.rs`).
    meta: PaneMeta,
    parser: Arc<Mutex<vt100::Parser>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    dirty: Arc<AtomicBool>,
    /// Bumped whenever what the pane shows changes (output, resize, scroll). The
    /// shared `dirty` flag only says "repaint something"; this says *which* pane
    /// changed, so a frame can reuse the rendered rows of the panes that did not.
    gen: Arc<AtomicU64>,
    rows_cache: Mutex<Option<RowCache>>,
    /// What the pane's program reported over OSC 7501; written by the reader
    /// thread, read by the UI loop (status badge, notifications).
    reported: Arc<Mutex<osc7501::Reports>>,
    /// Temp file holding this pane's composed system prompt (if any); removed
    /// when the pane is dropped. Killing the child stays explicit elsewhere.
    sysprompt_tmp: Option<std::path::PathBuf>,
    /// Whether this pane runs a coding agent (vs. a plain shell).
    claude: bool,
    /// Which agent, when it runs one.
    agent: Agent,
    /// When the pane started: how a Codex or Pi session it creates is found.
    started: std::time::SystemTime,
    /// The Claude session the pane was started with, and the file where the
    /// session reports its id when `/clear` or `/resume` changes it.
    session_id: Option<String>,
    track: Option<std::path::PathBuf>,
    /// Set for a main screen pane: the file it asks for panes in.
    home: Option<std::path::PathBuf>,
    /// When set, a Ctrl+L is due to be sent to this (Claude) pane — see
    /// `RESIZE_NUDGE`.
    nudge_at: Mutex<Option<std::time::Instant>>,
    /// When input was last forwarded to this pane (or when it was created).
    last_input: Mutex<std::time::Instant>,
    /// When this pane last raised a notification (rate limit, see `notify`).
    notified_at: Option<std::time::Instant>,
    /// Same for sub-agent notifications.
    sub_notified_at: Option<std::time::Instant>,
}

/// How long after a Claude pane's last resize it gets a Ctrl+L (screen
/// redraw). After a column resize the inner ConPTY and Claude disagree by one
/// column about where the prompt cursor is, so the first typed character lands
/// one cell left (over the space after `❯`) and later ones leave a gap; the
/// stray character then survives backspacing. Reproduced with a headless
/// probe (examples/probe.rs) at several widths; a Ctrl+L once the resize has
/// settled makes Claude redraw cleanly and the glitch does not occur.
pub const RESIZE_NUDGE: Duration = Duration::from_millis(800);

/// A Claude pane that has had no input for this long gets a Ctrl+L written in
/// front of the next keystroke. Left idle for several seconds, the inner
/// ConPTY re-syncs on the next input and writes the first typed character one
/// column too far left (`❯ab` instead of `❯ ab`, with the stray character
/// surviving backspace). Reproduced with bare `claude.exe` in a ConPTY and no
/// umbr involved: fine after a 4 s wait, broken after 9 s and 20 s; a Ctrl+L
/// immediately before the first key avoids it every time.
pub const IDLE_NUDGE: Duration = Duration::from_secs(3);

/// Writes `bytes` to the pane's PTY as one write, preceded by a Ctrl+L when
/// it is a Claude pane that has been idle past `IDLE_NUDGE` (see above).
fn send_to_pane(pane: &Pane, bytes: &[u8]) {
    // Typing returns a scrolled-back pane to the live screen.
    if let Ok(mut p) = pane.parser.lock() {
        if p.screen().scrollback() > 0 {
            p.set_scrollback(0);
            pane.gen.fetch_add(1, Ordering::Relaxed);
            pane.dirty.store(true, Ordering::Relaxed);
        }
    }
    let now = std::time::Instant::now();
    let idle = match pane.last_input.lock() {
        Ok(mut t) => {
            let idle = now.duration_since(*t) >= IDLE_NUDGE;
            *t = now;
            idle
        }
        Err(_) => false,
    };
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() + 1);
    if pane.claude_quirks() && idle && bytes != [0x0c] {
        out.push(0x0c);
    }
    out.extend_from_slice(bytes);
    if let Ok(mut w) = pane.writer.lock() {
        let _ = w.write_all(&out);
        let _ = w.flush();
    }
}

impl Pane {
    /// The workarounds for Claude Code's redraw glitches (see `IDLE_NUDGE`
    /// and `RESIZE_NUDGE`) are not applied to other programs.
    fn claude_quirks(&self) -> bool {
        self.claude && self.agent == Agent::Claude
    }

    /// What the saved layout keeps of this pane.
    fn saved(&self) -> SavedPane {
        SavedPane {
            profile: self.meta.profile.clone(),
            project: self.meta.project.clone(),
            shell: !self.claude,
            mode: self.meta.mode,
            session_id: self.track.as_deref().and_then(workspace::read_track).or_else(|| self.session_id.clone()),
            worktree: self.meta.worktree.clone(),
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        for path in [&self.sysprompt_tmp, &self.track, &self.home].into_iter().flatten() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl HasMeta for Pane {
    fn meta(&self) -> &PaneMeta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut PaneMeta {
        &mut self.meta
    }
}

const CURSOR_QUERY: &[u8] = b"\x1b[6n";
/// "What terminal are you?" (primary device attributes), in both spellings.
/// The bundled console (`conpty.rs`) asks it as a pane starts and holds the
/// child back for about 3 s when nobody answers.
const ATTRIBUTES_QUERIES: [&[u8]; 2] = [b"\x1b[c", b"\x1b[0c"];
/// A VT220 with ANSI color.
const ATTRIBUTES_REPLY: &[u8] = b"\x1b[?62;22c";
/// Output kept from one read to the next, to see a query split between them:
/// all but the last byte of the longest.
pub const CARRY: usize = 3;

/// Feeds one chunk of PTY output to the pane's screen and answers every
/// Cursor Position Report request ("\x1b[6n") in it with the cursor
/// position *at that point of the stream* — vt100 already tracks the
/// cursor while parsing, so the chunk is parsed up to each query, the
/// reply captured, and parsing resumed. `carry` holds the tail of the
/// previous chunk (already parsed), so a query split across two reads is
/// still seen exactly once.
///
/// The reply MUST go out as a single write. `write!` issues one pipe write
/// per format fragment ("\x1b[", "1", ";", "1", "R"), and conhost's input
/// state machine flushes a chunk that ends mid-sequence as literal keys
/// (bare Esc, '['...), so a fragmented reply is never recognised as the
/// CPR — and conhost keeps waiting, with the child's console connect
/// blocked behind it. That single detail is what made every earlier PTY
/// attempt in this repo look like a deep OS-level spawn failure.
///
/// Shares the one PTY writer with keystroke forwarding (portable_pty's
/// `take_writer` can only be called once per master), hence the mutex.
/// The parser lock is never held while writing to the PTY.
pub fn process_output(
    carry: &mut Vec<u8>,
    osc: &mut osc7501::Scanner,
    chunk: &[u8],
    parser: &Mutex<vt100::Parser>,
    writer: &Mutex<Box<dyn Write + Send>>,
    reported: &Mutex<osc7501::Reports>,
) {
    let mut scan = std::mem::take(carry);
    let carried = scan.len(); // everything before this index was seen last time
    let mut fed = carried; // everything before this index has been parsed
    scan.extend_from_slice(chunk);
    let mut replies: Vec<Vec<u8>> = Vec::new();
    if let Ok(mut p) = parser.lock() {
        let ends = scan.windows(CURSOR_QUERY.len()).enumerate().filter(|(_, w)| *w == CURSOR_QUERY).map(|(i, _)| i + CURSOR_QUERY.len());
        for end in ends {
            p.process(&scan[fed..end]);
            fed = end;
            let (row, col) = p.screen().cursor_position();
            replies.push(format!("\x1b[{};{}R", row + 1, col + 1).into_bytes());
        }
        p.process(&scan[fed..]);
    }
    // Claude Code only reports its status (OSC 7501) once the query has been
    // answered; the answer rides in the same write as any cursor replies.
    for ev in osc.feed(chunk) {
        if ev == osc7501::Event::Query {
            replies.push(osc7501::QUERY_REPLY.to_vec());
        } else if let Ok(mut r) = reported.lock() {
            r.apply(ev);
        }
    }
    // After the status reply: a program that asks several things ends with
    // this one and takes its answer to mean no more are coming. Only a query
    // that ends in this chunk counts, so none is answered twice.
    let attributes = (carried..scan.len()).filter(|&last| ATTRIBUTES_QUERIES.iter().any(|q| scan[..=last].ends_with(q)));
    replies.extend(attributes.map(|_| ATTRIBUTES_REPLY.to_vec()));
    // Keep only a partial tail.
    let keep = scan.len().min(CARRY);
    carry.extend_from_slice(&scan[scan.len() - keep..]);
    if replies.is_empty() {
        return;
    }
    if let Ok(mut w) = writer.lock() {
        for reply in &replies {
            let _ = w.write_all(reply);
        }
        let _ = w.flush();
    }
}

/// Starts the pane described by `t`, creating its worktree first when it has
/// one (the pane then runs in the worktree folder; its project stays the repo
/// so the pane list groups it with the repo's other panes).
fn spawn_target(t: &Target, cols: u16, rows: u16) -> Result<Pane> {
    if let Some(r) = &t.restore {
        let mut pane = match r.start {
            Start::Shell => spawn_shell_pane(&t.profile, &r.dir, cols, rows)?,
            _ => spawn_claude_pane(&t.profile, &r.dir, &r.start, cols, rows)?,
        };
        pane.meta.project = r.saved.project.clone();
        pane.meta.worktree = r.saved.worktree.clone();
        return Ok(pane);
    }
    let Some(spec) = &t.worktree else {
        return match &t.resume {
            Some(id) => spawn_claude_pane(&t.profile, &t.dir, &Start::Resume(id.clone()), cols, rows),
            None => spawn_pane(&t.profile, &t.dir, cols, rows),
        };
    };
    let repo = worktree::repo_root(&t.dir).ok_or_else(|| anyhow::anyhow!("{} is not in a git repository", t.dir.display()))?;
    let made = worktree::create(&repo, &spec.name, &spec.base)?;
    let mut pane = match spawn_pane(&t.profile, &made.path, cols, rows) {
        Ok(p) => p,
        Err(e) => {
            // Nothing started, so don't leave an unused worktree behind.
            let _ = worktree::remove(&repo, &made.path);
            return Err(e);
        }
    };
    pane.meta.project = repo.clone();
    pane.meta.worktree = Some(WorktreeInfo { name: spec.name.clone(), path: made.path, repo, branch: made.branch, base: spec.base.clone() });
    Ok(pane)
}

/// Asks for the worktree name and base for a new pane in `dir`'s repo. `queued`
/// holds the names already chosen for earlier queue entries. None = cancelled.
fn ask_worktree(profile: &str, dir: &std::path::Path, queued: &[String]) -> Result<Option<Target>> {
    let Some(repo) = worktree::repo_root(dir) else { return Ok(None) };
    let spec = prompt_worktree(&repo, queued)?;
    Ok(spec.map(|spec| Target { worktree: Some(spec), ..Target::plain(profile, dir.to_path_buf()) }))
}

/// The worktree name prompt: Name (typed), From (Tab switches between the
/// default base and the current branch) and the resulting folder. Esc cancels.
fn prompt_worktree(repo: &std::path::Path, queued: &[String]) -> Result<Option<WorktreeSpec>> {
    let default_base = worktree::default_base(repo);
    let current = worktree::current_branch(repo);
    let mut bases = vec![default_base.clone()];
    if current != "HEAD" && current != default_base {
        bases.push(current);
    }
    let mut base_i = 0usize;
    let mut taken: Vec<String> = queued.to_vec();
    taken.extend(worktree::existing_names(repo));
    let suggested = worktree::default_name(&taken, 2);
    let mut buf = String::new();
    let mut error = String::new();
    ui::show_cursor();
    let result = loop {
        let name = if buf.is_empty() { suggested.clone() } else { buf.clone() };
        let mut lines = vec![
            format!("{} {}", ui::color::orange(ui::glyph::back()), ui::color::bold("New worktree")),
            ui::color::dim(&format!("   repo  {}", repo.display())),
            String::new(),
            format!("   Name    {}{}", ui::color::cyan(&buf), if buf.is_empty() { ui::color::dim(&suggested) } else { String::new() }),
            format!("   From    {}{}", bases[base_i], if bases.len() > 1 { ui::color::dim("   (Tab: switch)") } else { String::new() }),
            format!("   Folder  {}", ui::color::dim(&worktree::worktree_path(repo, &name).display().to_string())),
            format!("   Branch  {}", ui::color::dim(&worktree::branch_name(&name))),
            String::new(),
            if error.is_empty() { ui::color::dim("   Enter create · Esc back") } else { ui::color::red(&format!("   {error}")) },
        ];
        lines.push(String::new());
        ui::repaint(&lines);
        let key = read_key()?;
        match key.code {
            KeyCode::Esc => break None,
            KeyCode::Tab => base_i = (base_i + 1) % bases.len(),
            KeyCode::Enter => {
                if queued.contains(&name) {
                    error = "that name is already used by a queued pane".to_string();
                } else if let Some(p) = worktree::name_problem(repo, &name) {
                    error = p;
                } else {
                    break Some(WorktreeSpec { name, base: bases[base_i].clone() });
                }
            }
            KeyCode::Backspace => {
                buf.pop();
                error.clear();
            }
            KeyCode::Char(c) if !key.ctrl && !key.alt => {
                buf.push(c);
                error.clear();
            }
            _ => {}
        }
    };
    ui::hide_cursor();
    Ok(result)
}

/// Starts a Claude session for `profile` in `project`. The pane comes back
/// hidden and unnumbered; `register` + `sidebar::set_mode` place it.
fn spawn_pane(profile: &str, project: &std::path::Path, cols: u16, rows: u16) -> Result<Pane> {
    spawn_claude_pane(profile, project, &Start::Fresh(uuid::Uuid::new_v4().to_string()), cols, rows)
}

/// A Claude pane that starts or resumes the session `start` names.
fn spawn_claude_pane(profile: &str, dir: &std::path::Path, start: &Start, cols: u16, rows: u16) -> Result<Pane> {
    let track = workspace::new_track_path();
    let kind = agent::of(profile);
    let (cmd, sysprompt_tmp) = launch::agent_pty_command(profile, dir, start, &track)?;
    let mut pane = spawn_pane_cmd(cmd, sysprompt_tmp, true, profile, dir, cols, rows)?;
    pane.agent = kind;
    pane.session_id = match start {
        Start::Resume(id) => Some(id.clone()),
        // Only Claude takes the id it is given for a new session.
        Start::Fresh(id) => (kind == Agent::Claude).then(|| id.clone()),
        Start::Shell => None,
    };
    pane.track = Some(track);
    Ok(pane)
}

/// umbr's main screen as a pane, listed under `profile`.
fn spawn_home_pane(profile: &str, cwd: &std::path::Path, cols: u16, rows: u16) -> Result<Pane> {
    let requests = workspace::new_track_path().with_extension("open");
    let mut pane = spawn_pane_cmd(launch::home_pty_command(cwd, &requests)?, None, false, profile, cwd, cols, rows)?;
    pane.home = Some(requests);
    Ok(pane)
}

/// Shows the main screen pane, starting one if there is none.
fn add_home_pane(panes: &mut Vec<Pane>, focus: &mut usize, cwd: &std::path::Path) -> Result<Option<String>> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    if let Some(i) = panes.iter().position(|p| p.home.is_some()) {
        return Ok(reveal(panes, focus, i, cols, rows));
    }
    if panes.len() >= MAX_TOTAL {
        return Ok(Some("pane limit reached".to_string()));
    }
    let profile = panes[*focus].meta.profile.clone();
    let (pc, pr) = spawn_geometry(panes, cols, rows);
    let pane = spawn_home_pane(&profile, cwd, pc, pr)?;
    Ok(show_new(panes, focus, pane, cols, rows))
}

/// Opens what the main screen pane asked for. Returns whether it asked, and a
/// message worth showing. A pane that fails to start leaves the rest running.
fn serve_home_pane(panes: &mut Vec<Pane>, focus: &mut usize, cwd: &std::path::Path) -> Option<Option<String>> {
    let request = panes.iter().filter_map(|p| p.home.as_deref()).find_map(open::take)?;
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let target = Target::requested(&request, cwd);
    Some(open_in(panes, focus, &target, cols, rows).unwrap_or_else(|e| Some(format!("{}: {e}", target.profile))))
}

/// A pane running a plain interactive shell instead of Claude, listed under
/// `profile` (the profile of the pane it was opened from).
fn spawn_shell_pane(profile: &str, cwd: &std::path::Path, cols: u16, rows: u16) -> Result<Pane> {
    spawn_pane_cmd(launch::shell_pty_command(cwd), None, false, profile, cwd, cols, rows)
}

fn spawn_pane_cmd(
    cmd: portable_pty::CommandBuilder,
    sysprompt_tmp: Option<std::path::PathBuf>,
    claude: bool,
    profile: &str,
    project: &std::path::Path,
    cols: u16,
    rows: u16,
) -> Result<Pane> {
    conpty::init();
    let pty_system = native_pty_system();
    let pair = pty_system.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
    let child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader()?;
    let writer: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(pair.master.take_writer()?));
    let parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 2000)));
    let dirty = Arc::new(AtomicBool::new(true));
    let parser_bg = parser.clone();
    let dirty_bg = dirty.clone();
    let gen = Arc::new(AtomicU64::new(0));
    let gen_bg = gen.clone();
    let reported = Arc::new(Mutex::new(osc7501::Reports::default()));
    let reported_bg = reported.clone();
    let writer_bg = writer.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut carry = Vec::with_capacity(CARRY);
        let mut osc = osc7501::Scanner::default();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    process_output(&mut carry, &mut osc, &buf[..n], &parser_bg, &writer_bg, &reported_bg);
                    gen_bg.fetch_add(1, Ordering::Relaxed);
                    dirty_bg.store(true, Ordering::Relaxed);
                }
            }
        }
    });
    let meta = PaneMeta {
        id: 0,
        profile: profile.to_string(),
        project: project.to_path_buf(),
        title: String::new(),
        shell: !claude,
        mode: Mode::Hidden,
        status: Status::Unknown,
        last_focus: 0,
        worktree: None,
        limited: false,
    };
    Ok(Pane { meta, parser, writer, master: pair.master, child, dirty, gen, rows_cache: Mutex::new(None), reported, sysprompt_tmp, claude, session_id: None, agent: Agent::Claude, started: std::time::SystemTime::now(), track: None, home: None, nudge_at: Mutex::new(None), last_input: Mutex::new(std::time::Instant::now()), notified_at: None, sub_notified_at: None })
}

/// Appends `;<sgr color params>` for one colour to an SGR sequence being built.
fn push_color(out: &mut String, c: vt100::Color, fg: bool) {
    use std::fmt::Write;
    let _ = match c {
        vt100::Color::Default => write!(out, ";{}", if fg { 39 } else { 49 }),
        vt100::Color::Idx(n) if n < 8 => write!(out, ";{}", if fg { 30 + n } else { 40 + n }),
        vt100::Color::Idx(n) if n < 16 => write!(out, ";{}", if fg { 90 + (n - 8) } else { 100 + (n - 8) }),
        vt100::Color::Idx(n) => write!(out, ";{};5;{n}", if fg { 38 } else { 48 }),
        vt100::Color::Rgb(r, g, b) => write!(out, ";{};2;{r};{g};{b}", if fg { 38 } else { 48 }),
    };
}

/// Everything about a cell that changes the SGR escape in front of it.
type CellStyle = (bool, bool, bool, bool, vt100::Color, vt100::Color);

/// One row of a pane as terminal text. This runs for every row of every pane on
/// every repaint (and Claude streaming output repaints constantly), so it works
/// on the cell's attributes directly and writes into one buffer: the old version
/// built a few temporary Strings per *cell* just to find out the style had not
/// changed.
fn render_row(screen: &vt100::Screen, row: u16, width: u16, selected: Option<(u16, u16)>) -> String {
    let mut out = String::with_capacity(width as usize + 32);
    // The style in effect; a new escape is emitted only when a cell's style
    // differs from the previous one, so a mostly-plain row costs a handful of
    // escapes instead of one per cell.
    let mut current: Option<CellStyle> = None;
    for col in 0..width {
        let Some(cell) = screen.cell(row, col) else {
            out.push(' ');
            continue;
        };
        // The right half of a double-width glyph: the terminal already
        // advances two columns for the glyph itself, so printing a filler
        // here would push the rest of the row (and every pane to its right)
        // one column out of place.
        if cell.is_wide_continuation() {
            continue;
        }
        // The mouse selection is drawn as reverse video (toggled, so already
        // inverse text stays visible).
        let inverse = cell.inverse() != selected.is_some_and(|(a, b)| col >= a && col <= b);
        let style: CellStyle = (cell.bold(), cell.italic(), cell.underline(), inverse, cell.fgcolor(), cell.bgcolor());
        if current != Some(style) {
            out.push_str("\x1b[0");
            if style.0 {
                out.push_str(";1");
            }
            if style.1 {
                out.push_str(";3");
            }
            if style.2 {
                out.push_str(";4");
            }
            if style.3 {
                out.push_str(";7");
            }
            push_color(&mut out, style.4, true);
            push_color(&mut out, style.5, false);
            out.push('m');
            current = Some(style);
        }
        if cell.has_contents() {
            out.push_str(&cell.contents());
        } else {
            out.push(' ');
        }
    }
    out.push_str("\x1b[0m");
    out
}

/// The movement and editing keys that carry their modifiers in the sequence
/// (Ctrl+Left is "move a word left"), as xterm sends them. None for other keys
/// and for these without a modifier.
fn modified_key(code: KeyCode, ctrl: bool, alt: bool, shift: bool) -> Option<Vec<u8>> {
    let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    if modifier == 1 {
        return None;
    }
    let (number, last) = match code {
        KeyCode::Up => (1, 'A'),
        KeyCode::Down => (1, 'B'),
        KeyCode::Right => (1, 'C'),
        KeyCode::Left => (1, 'D'),
        KeyCode::Home => (1, 'H'),
        KeyCode::End => (1, 'F'),
        KeyCode::Insert => (2, '~'),
        KeyCode::Delete => (3, '~'),
        KeyCode::PageUp => (5, '~'),
        KeyCode::PageDown => (6, '~'),
        _ => return None,
    };
    Some(format!("\x1b[{number};{modifier}{last}").into_bytes())
}

/// Translates a crossterm key press into the raw bytes a real terminal
/// would send a child process — normal typing, arrows, and Ctrl-letter
/// combos; exotic function keys aren't mapped and are silently dropped.
fn key_bytes(code: KeyCode, ctrl: bool, alt: bool, shift: bool) -> Option<Vec<u8>> {
    if let Some(bytes) = modified_key(code, ctrl, alt, shift) {
        return Some(bytes);
    }
    let base: Vec<u8> = match code {
        KeyCode::Char(c) if ctrl && c.is_ascii_alphabetic() => vec![(c.to_ascii_uppercase() as u8) & 0x1f],
        KeyCode::Char('@') if ctrl => vec![0],
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Enter => vec![b'\r'],
        // Ctrl+Backspace = delete the previous word. crossterm reports it as
        // Backspace with the CONTROL modifier (not a distinct byte), so map it
        // ourselves to Alt+Backspace (ESC DEL), readline's backward-kill-word,
        // which Claude Code honors. Plain Backspace stays a single DEL (0x7f).
        KeyCode::Backspace if ctrl => b"\x1b\x7f".to_vec(),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        KeyCode::Home => b"\x1b[H".to_vec(),
        KeyCode::End => b"\x1b[F".to_vec(),
        KeyCode::PageUp => b"\x1b[5~".to_vec(),
        KeyCode::PageDown => b"\x1b[6~".to_vec(),
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        KeyCode::Insert => b"\x1b[2~".to_vec(),
        _ => return None,
    };
    if alt {
        let mut out = vec![0x1b];
        out.extend(base);
        Some(out)
    } else {
        Some(base)
    }
}

/// How long to wait for a second key before treating one as typed on its own
/// (the delay this adds to typing).
const FIRST_GAP: Duration = Duration::from_millis(5);
/// Once keys are arriving together, how long a pause ends the piece. Longer, so
/// a large paste delivered in parts stays whole.
const PASTE_GAP: Duration = Duration::from_millis(40);

/// The character a key press stands for in pasted text; None for a key that is
/// not text. Line breaks come out as '\r'.
fn pasted_char(event: &Event) -> Option<char> {
    let Event::Key(k) = event else { return None };
    let (ctrl, alt) = (k.modifiers.contains(KeyModifiers::CONTROL), k.modifiers.contains(KeyModifiers::ALT));
    match k.code {
        KeyCode::Enter if !alt => Some('\r'),
        // A line feed arrives as Ctrl+J.
        KeyCode::Char('j' | '\n') if ctrl && !alt => Some('\r'),
        KeyCode::Tab if !ctrl && !alt => Some('\t'),
        // Ctrl with Alt is AltGr, which types characters on many layouts.
        KeyCode::Char(c) if ctrl == alt => Some(c),
        _ => None,
    }
}

/// Whether keys that arrived together are pasted text: there is a line break
/// with more text after it. A line typed quickly while the screen was busy ends
/// with its Enter, so it still submits.
fn is_paste(text: &str) -> bool {
    text.find('\r').is_some_and(|at| at + 1 < text.len())
}

/// Reads what follows `first` without a pause. Returns the events (with
/// `first`) and, if together they are a paste, its text.
fn read_burst(first: Event) -> Result<(Vec<Event>, Option<String>)> {
    let mut events = vec![first];
    let mut text: String = pasted_char(&events[0]).into_iter().collect();
    if text.is_empty() {
        return Ok((events, None));
    }
    while event::poll(if text.chars().count() < 2 { FIRST_GAP } else { PASTE_GAP })? {
        let next = event::read()?;
        if matches!(&next, Event::Key(k) if k.kind == KeyEventKind::Release) {
            continue;
        }
        let c = pasted_char(&next);
        events.push(next);
        // Anything else ends the text, and is handled after it.
        let Some(c) = c else { break };
        text.push(c);
    }
    let paste = is_paste(&text).then_some(text);
    Ok((events, paste))
}

/// What to write to a pane for pasted `text`. A program that asked for
/// bracketed paste is told where it starts and ends, so that line breaks in it
/// are not taken as Enter.
fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.as_bytes().to_vec()
    }
}

// Panes tile a grid. Within a grid row, panes are separated by SEP (" │ ",
// 3 cells); grid rows are separated by one horizontal rule line. Geometry
// and rendering must agree on both.
const SEP: &str = " │ ";
const SEP_COLS: u16 = 3;
/// Chrome lines that aren't pane cells: the header, the rule above the
/// footer, and the key-hint footer.
const CHROME_ROWS: u16 = 3;
/// Below these a pane is too small for Claude's UI to be usable; they bound
/// how many panes fit.
const MIN_PANE_COLS: u16 = 24;
const MIN_PANE_ROWS: u16 = 6;
/// Most panes drawn at once — more is unreadable and a 3x3 grid is the limit
/// of what tiles sensibly.
const MAX_SHOWN: usize = 9;
/// Most panes open at once (shown or in the list); each is a live session.
const MAX_TOTAL: usize = 64;
/// The pane list's width and the narrowest terminal that gets it beside the
/// grid; below that it is an overlay on `F2` instead.
const SIDEBAR_W: u16 = 34;
const SIDEBAR_MIN_COLS: u16 = 100;

/// Whether the user hid the pane list box (it is then only reachable as a
/// full-width overlay, like on a narrow terminal).
static SIDEBAR_HIDDEN: AtomicBool = AtomicBool::new(false);

fn side_width_for(cols: u16, hidden: bool) -> u16 {
    if hidden || cols < SIDEBAR_MIN_COLS {
        0
    } else {
        SIDEBAR_W
    }
}

fn side_width(cols: u16) -> u16 {
    side_width_for(cols, SIDEBAR_HIDDEN.load(Ordering::Relaxed))
}

/// (x offset, width) of the area the pane grid occupies.
fn grid_area(cols: u16) -> (u16, u16) {
    let s = side_width(cols);
    if s == 0 {
        (0, cols)
    } else {
        (s + 1, cols - s - 1)
    }
}

/// Grid shape (rows, cols) for `n` panes — as square as possible, filling
/// left-to-right, top-to-bottom. n=2 stays a single row of two (side by
/// side); n=3/4 → 2x2; n=5/6 → 2x3; up to 3x3.
fn grid_dims(n: usize) -> (usize, usize) {
    let n = n.max(1);
    let gcols = (n as f64).sqrt().ceil() as usize;
    let grows = n.div_ceil(gcols);
    (grows, gcols)
}

/// Per-pane PTY size (cols, rows) for `n` panes tiled across a grid area of
/// `cols`x`rows` terminal rows. Each grid row also spends one line on the
/// pane labels, and adjacent grid rows are split by a rule.
fn pane_geometry(cols: u16, rows: u16, n: usize) -> (u16, u16) {
    let (grows, gcols) = grid_dims(n);
    let sep_w = (gcols as u16 - 1) * SEP_COLS;
    let pane_cols = cols.saturating_sub(sep_w) / gcols as u16;
    let chrome = CHROME_ROWS + (grows as u16 - 1);
    let cell_h = rows.saturating_sub(chrome) / grows as u16;
    (pane_cols.max(10), cell_h.saturating_sub(1).max(3))
}

/// Whether `n` panes tile `cols`x`rows` while every pane stays usable.
fn panes_fit(cols: u16, rows: u16, n: usize) -> bool {
    let (grows, gcols) = grid_dims(n);
    let pane_cols = cols.saturating_sub((gcols as u16 - 1) * SEP_COLS) / gcols as u16;
    let cell_h = rows.saturating_sub(CHROME_ROWS + (grows as u16 - 1)) / grows as u16;
    pane_cols >= MIN_PANE_COLS && cell_h.saturating_sub(1) >= MIN_PANE_ROWS
}

/// Largest pane count that still tiles a `cols`x`rows` grid area usably,
/// capped at `MAX_SHOWN` (and always at least 1 so a solo session is possible).
fn max_panes_for(cols: u16, rows: u16) -> usize {
    let mut best = 1;
    for n in 2..=MAX_SHOWN {
        if panes_fit(cols, rows, n) {
            best = n;
        }
    }
    best
}

/// How many panes can be drawn at once on a `cols`x`rows` terminal (the grid
/// area excludes the pane list).
fn shown_cap(cols: u16, rows: u16) -> usize {
    let (_, w) = grid_area(cols);
    max_panes_for(w, rows)
}

/// Where the grid's cells sit for `n` drawn panes.
struct Layout {
    main_x: u16,
    grows: usize,
    gcols: usize,
    pane_cols: u16,
    pane_rows: u16,
}

fn make_layout(cols: u16, rows: u16, n: usize) -> Layout {
    let (main_x, gw) = grid_area(cols);
    let (grows, gcols) = grid_dims(n);
    let (pane_cols, pane_rows) = pane_geometry(gw, rows, n);
    Layout { main_x, grows, gcols, pane_cols, pane_rows }
}

/// Width of the queue box on the right of the pane picker.
const QUEUE_BOX_W: usize = 36;

/// The right-hand queue box, fully framed: one entry per queued pane
/// (profile + path), the next free slot, and a key hint. The frame turns
/// orange while the box has focus.
fn render_queue_box(queue: &[Target], drawn_cap: usize, focused: bool, sel: usize) -> Vec<String> {
    let frame = |t: &str| if focused { ui::color::orange(t) } else { ui::color::dim(t) };
    let inner = QUEUE_BOX_W - 4; // two border columns + a space of padding each side
    let row = |content: &str| format!("{} {} {}", frame("│"), layout::pad_to(content, inner), frame("│"));
    let hint = if focused { "↑/↓ · Enter dir · x remove" } else { "Tab → focus queue" };
    let mut out = vec![
        frame(&format!("┌{}┐", "─".repeat(QUEUE_BOX_W - 2))),
        row(&ui::color::orange_bold(&format!("Queue {}", queue.len()))),
        row(&ui::color::dim(hint)),
        row(&ui::color::dim(&if queue.len() > drawn_cap {
            format!("{drawn_cap} shown, {} in the list", queue.len() - drawn_cap)
        } else {
            format!("up to {drawn_cap} shown at once")
        })),
        row(""),
    ];
    for (i, t) in queue.iter().enumerate() {
        let on = focused && i == sel;
        let marker = if on { ui::color::orange(ui::glyph::pointer()) } else { " ".to_string() };
        let first = if i == 0 { ui::color::dim(" (first)") } else { String::new() };
        let title = format!("{} {}", i + 1, t.profile);
        let tag = t.worktree.as_ref().map(|w| ui::color::cyan(&format!(" wt:{}", w.name))).unwrap_or_default();
        out.push(row(&format!("{marker} {}{tag}{first}", if on { ui::color::orange_bold(&title) } else { title })));
        let path = t.dir.display().to_string();
        let max = inner - 2;
        let n = path.chars().count();
        let shown = if n > max { format!("…{}", path.chars().skip(n - (max - 1)).collect::<String>()) } else { path };
        out.push(row(&format!("  {}", ui::color::dim(&shown))));
    }
    if queue.len() < MAX_TOTAL {
        out.push(row(&format!("  {}", ui::color::dim(&format!("{} next…", queue.len() + 1)))));
    }
    out.push(frame(&format!("└{}┘", "─".repeat(QUEUE_BOX_W - 2))));
    out
}

/// A git worktree to create for a pane just before it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WorktreeSpec {
    name: String,
    /// Branch or ref the new worktree branch starts from.
    base: String,
}

/// One pane to launch: which profile, in which project directory, and
/// optionally in a fresh worktree of that project's repo. The worktree is
/// created when the pane starts, so dropping a queued entry leaves nothing behind.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    profile: String,
    dir: std::path::PathBuf,
    worktree: Option<WorktreeSpec>,
    /// The session to continue; a new one when None.
    resume: Option<String>,
    /// Set when reopening a saved pane; it then decides folder and session.
    restore: Option<workspace::Planned>,
}

impl Target {
    /// What `request` asks for; `cwd` is used when it names no folder.
    fn requested(request: &OpenRequest, cwd: &std::path::Path) -> Target {
        let dir = request.dir.clone().unwrap_or_else(|| cwd.to_path_buf());
        Target { resume: request.resume.clone(), ..Target::plain(&request.profile, dir) }
    }

    fn plain(profile: &str, dir: std::path::PathBuf) -> Target {
        Target { profile: profile.to_string(), dir, worktree: None, resume: None, restore: None }
    }
}

/// What picking a row in `pick_pane_target` resolves to.
enum PaneAdd {
    Start,
    Pick(Target),
}

/// What the picker's session column and `/` search turn into: a target that
/// resumes `session_id` for `profile` in `dir`, unless that can't be opened.
fn resume_target(profile: &str, session_id: &str, dir: std::path::PathBuf, queued: &[Target]) -> std::result::Result<Target, String> {
    if queued.iter().any(|t| t.profile == profile && t.resume.as_deref() == Some(session_id)) {
        return Err("that session is already queued".to_string());
    }
    if !dir.is_dir() {
        return Err(format!("folder {} is gone", dir.display()));
    }
    Ok(Target { resume: Some(session_id.to_string()), ..Target::plain(profile, dir) })
}

/// A folder path for the folder column: home shortened, separators uniform.
fn folder_label(path: &std::path::Path) -> String {
    sessions::short_path(&sessions::norm_path(&path.to_string_lossy()))
}

/// Picker for adding a pane, in three columns: the account, a folder (the one
/// cockpit was launched from, then the account's other projects, then Choose
/// path and New worktree) and a session there, new or existing. `/` searches
/// every account's sessions instead.
///
/// `queue` is `run_split`'s list of panes chosen so far: when `Some`, a
/// "Start" row appears above the columns, picks are pushed onto the queue (the
/// picker stays open until Start or the open-pane limit), and the queue is
/// shown — as a box on the right when the columns still fit beside it, else as
/// a header list — where Tab moves into it to re-path (Enter) or remove (x) a
/// pane. `None` is the mid-split "add a pane" picker (F7): one pick, returned
/// directly.
fn pick_pane_target(
    profiles: &[Profile],
    cwd: &std::path::Path,
    heading: &str,
    mut queue: Option<&mut Vec<Target>>,
) -> Result<Option<PaneAdd>> {
    let mut cursor = Cursor::default();
    // Fetched once per account, when it is first highlighted — grouped_sessions
    // scans every session file's cwd, not worth paying for the others.
    let mut projects: std::collections::HashMap<usize, Vec<session::SessionGroup>> = std::collections::HashMap::new();
    // Session column titles, read only for rows that have been on screen.
    let mut titles: std::collections::HashMap<std::path::PathBuf, String> = std::collections::HashMap::new();
    // Queue focus (Tab) and its highlighted pane.
    let mut focus_q = false;
    let mut qsel = 0usize;
    // Folders turned into worktree panes with `w` (account index + folder),
    // and a one-line message for the next frame.
    let mut marked: std::collections::HashSet<(usize, std::path::PathBuf)> = std::collections::HashSet::new();
    let mut note: Option<String> = None;
    // Computed once, not per frame: `account_stat` walks a whole directory.
    let stats: Vec<layout::Stat> = profiles.iter().map(|p| layout::account_stat(&p.name)).collect();
    let longest = profiles.iter().map(|p| p.name.chars().count()).max().unwrap_or(0);

    ui::hide_cursor();
    let result = loop {
        cursor.account = cursor.account.min(profiles.len().saturating_sub(1));
        let account = cursor.account;
        let groups = projects.entry(account).or_insert_with(|| session::grouped_sessions(&profiles[account].name));
        let rows = pane_picker::folder_rows(cwd, groups);
        cursor.folder = cursor.folder.min(rows.len() - 1);
        let session_rows = pane_picker::session_count(&rows[cursor.folder], groups);
        cursor.session = cursor.session.min(session_rows.saturating_sub(1));
        let queued = queue.as_deref().map_or(0, |q| q.len());
        cursor.on_start &= queued > 0;
        focus_q &= queued > 0;
        qsel = qsel.min(queued.saturating_sub(1));

        let (term_cols, term_rows) = crossterm::terminal::size().unwrap_or((80, 24));
        let (term_cols, term_rows) = (term_cols as usize, term_rows as usize);
        let drawn_cap = shown_cap(term_cols as u16, term_rows as u16);
        // The queue box only where the three columns still fit beside it.
        let show_box = queue.is_some() && term_cols >= pane_picker::MIN_COLUMNS_W + QUEUE_BOX_W + 4;
        let width = if show_box { term_cols - QUEUE_BOX_W - 4 } else { term_cols.saturating_sub(1) };

        let title = match queue.as_deref() {
            Some(q) => format!("Add pane {}", q.len() + 1),
            None => heading.to_string(),
        };
        let mut header = vec![ui::banner(), format!("{} {}", ui::color::orange(ui::glyph::back()), ui::color::bold(&title))];
        if let Some(q) = queue.as_deref().filter(|q| !show_box && !q.is_empty()) {
            header.push(ui::color::dim(&format!("   queued {} ({drawn_cap} shown at once)", q.len())));
            // A few around the selected one, so the columns keep their room.
            for i in dirpick::window(q.len(), if focus_q { qsel } else { q.len() - 1 }, 4) {
                let marker = if focus_q && i == qsel { ui::color::orange(ui::glyph::pointer()) } else { " ".to_string() };
                let tag = if q[i].resume.is_some() { ui::color::dim(" (resume)") } else { q[i].worktree.as_ref().map(|w| ui::color::cyan(&format!(" wt:{}", w.name))).unwrap_or_default() };
                header.push(format!("  {marker}{} {}{tag}  {}", ui::color::orange(&(i + 1).to_string()), q[i].profile, ui::color::dim(&pane_picker::clip_left(&folder_label(&q[i].dir), width.saturating_sub(30)))));
            }
        }
        header.push(match note.take() {
            Some(n) => ui::color::red(&format!("   {n}")),
            None => String::new(),
        });
        if queued > 0 {
            let label = if queued == 1 { "Start (solo session)".to_string() } else { format!("Start ({queued} panes)") };
            header.push(if cursor.on_start {
                format!(" {} {}", ui::color::orange(ui::glyph::pointer()), ui::color::orange_bold(&label))
            } else {
                format!("   {label}")
            });
            header.push(String::new());
        }
        let body_start = header.len();

        // Column title, then the hint rows below.
        let height = term_rows.saturating_sub(body_start + 5).max(3);
        let widths = pane_picker::widths(width, longest);
        let narrow = width < pane_picker::MIN_COLUMNS_W;
        let active = |c: Column| cursor.column == c && !cursor.on_start && !focus_q;
        let width_of = |i: usize| if narrow { width } else { widths[i] };
        let mut columns: Vec<Vec<String>> = Vec::new();
        if !narrow || cursor.column == Column::Account {
            columns.push(pane_picker::column("Account", profiles.len(), cursor.account, active(Column::Account), width_of(0), height, |i, room| {
                let count = stats[i].count.to_string();
                let name = pane_picker::clip(&profiles[i].name, room.saturating_sub(count.len() + 1));
                format!("{}{count}", layout::pad_to(&name, room.saturating_sub(count.len())))
            }));
        }
        if !narrow || cursor.column == Column::Folder {
            columns.push(pane_picker::column("Folder", rows.len(), cursor.folder, active(Column::Folder), width_of(1), height, |i, room| match &rows[i] {
                FolderRow::Folder { path, current, .. } => {
                    let tag = if marked.contains(&(account, path.clone())) { " [wt]" } else if *current { " (cur)" } else { "" };
                    format!("{}{tag}", pane_picker::clip_left(&folder_label(path), room.saturating_sub(tag.len())))
                }
                FolderRow::ChoosePath => "Choose path…".to_string(),
                FolderRow::NewWorktree => "New worktree…".to_string(),
            }));
        }
        if !narrow || cursor.column == Column::Session {
            let group = match &rows[cursor.folder] {
                FolderRow::Folder { group, .. } => group.and_then(|g| groups.get(g)),
                _ => None,
            };
            columns.push(pane_picker::column("Session", session_rows, cursor.session, active(Column::Session), width_of(2), height, |i, room| {
                let Some(file) = i.checked_sub(1).and_then(|s| group?.sessions.get(s)) else { return "+ New session".to_string() };
                let name = titles.entry(file.file.clone()).or_insert_with(|| {
                    let (name, summary) = session::session_preview(&file.file);
                    crate::session_label(file, &name, &summary)
                });
                let age = session::relative_age(Some(file.modified));
                pane_picker::clip(&format!("{age:<9} {name}"), room)
            }));
        }

        let mut lines = header;
        if narrow && cursor.column != Column::Account {
            let mut crumb = profiles[account].name.clone();
            if let (Column::Session, FolderRow::Folder { path, .. }) = (cursor.column, &rows[cursor.folder]) {
                crumb.push_str(&format!(" › {}", folder_label(path)));
            }
            lines.push(ui::color::dim(&format!("  {}", pane_picker::clip_left(&crumb, width.saturating_sub(2)))));
        }
        lines.extend(pane_picker::join(&columns));
        if show_box {
            let box_lines = render_queue_box(queue.as_deref().unwrap(), drawn_cap, focus_q, qsel);
            // Keep the box off the terminal's last column — a glyph written there is
            // eaten by the pending-wrap state, which is what hid the right border.
            for (k, bl) in box_lines.into_iter().enumerate() {
                let at = body_start + k;
                if at >= lines.len() {
                    lines.push(String::new());
                }
                lines[at] = format!("{}  {bl}", layout::pad_to(&lines[at], width));
            }
        }
        lines.push(String::new());
        lines.push(ui::rule(None));
        let hints: &[(&str, &str)] = if focus_q {
            &[("↑/↓", "move"), ("Enter", "folder"), ("x", "remove"), ("Tab/Esc", "back")]
        } else {
            &[("↑/↓", "move"), ("←/→", "column"), ("Enter", "select"), ("/", "search"), ("w", "worktree"), ("Esc", "back")]
        };
        let mut hint_line = format!(" {}", hints.iter().map(|(k, v)| format!("{} {v}", ui::color::dim(k))).collect::<Vec<_>>().join("   "));
        if queued > 0 && !focus_q {
            hint_line.push_str(&format!("   {} queue", ui::color::dim("Tab")));
        }
        lines.push(hint_line);
        ui::repaint(&lines);

        let key = crate::input::gate_vim(read_key()?, &[]);
        if key.ctrl && key.code == KeyCode::Char('c') {
            ui::show_cursor();
            std::process::exit(130);
        }
        if focus_q {
            if let Some(q) = queue.as_deref_mut() {
                match key.code {
                    KeyCode::Tab | KeyCode::Esc | KeyCode::Left => focus_q = false,
                    KeyCode::Up | KeyCode::Char('k') => qsel = (qsel + q.len() - 1) % q.len(),
                    KeyCode::Down | KeyCode::Char('j') => qsel = (qsel + 1) % q.len(),
                    // The start needs at least one pane, so the first stays.
                    KeyCode::Char('x') | KeyCode::Delete if qsel > 0 => {
                        q.remove(qsel);
                        qsel = qsel.min(q.len() - 1);
                    }
                    // A resumed session stays in its own folder.
                    KeyCode::Enter if q[qsel].resume.is_some() => note = Some("a resumed session keeps its folder".to_string()),
                    KeyCode::Enter => {
                        if let Some(dir) = prompt_dir(&format!("Pane {} — which directory?", qsel + 1), &q[qsel].dir)? {
                            if q[qsel].dir != dir {
                                // A worktree belongs to the old directory's repo.
                                q[qsel].worktree = None;
                            }
                            q[qsel].dir = dir;
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }
        let column_len = match cursor.column {
            Column::Account => profiles.len(),
            Column::Folder => rows.len(),
            Column::Session => session_rows,
        };
        if !cursor.on_start {
            let mut at = match cursor.column {
                Column::Account => cursor.account,
                Column::Folder => cursor.folder,
                Column::Session => cursor.session,
            };
            if crate::input::vim_jump(&key, &mut at, column_len, 8, true) {
                cursor.set(at);
                continue;
            }
        }
        let taken: Vec<String> = queue.as_deref().map(|q| q.iter().filter_map(|t| t.worktree.as_ref().map(|w| w.name.clone())).collect()).unwrap_or_default();
        let mut pick: Option<Target> = None;
        match key.code {
            KeyCode::Tab if queued > 0 => focus_q = true,
            KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') => {
                if !cursor.left() {
                    break None;
                }
            }
            KeyCode::Char('q') => break None,
            KeyCode::Up | KeyCode::Char('k') => cursor.vertical(false, column_len, queued > 0),
            KeyCode::Down | KeyCode::Char('j') => cursor.vertical(true, column_len, queued > 0),
            KeyCode::Right | KeyCode::Char('l') => cursor.right(session_rows),
            KeyCode::Char('/') => {
                if let Some(request) = sessions::pick(profiles)? {
                    let target = Target::requested(&request, cwd);
                    let id = request.resume.unwrap_or_default();
                    match resume_target(&target.profile, &id, target.dir, queue.as_deref().map_or(&[][..], |q| q)) {
                        Ok(t) => pick = Some(t),
                        Err(why) => note = Some(why),
                    }
                }
                ui::hide_cursor();
            }
            KeyCode::Char('w') => {
                let folder = match (cursor.column, &rows[cursor.folder]) {
                    (Column::Account, _) => Some(cwd.to_path_buf()),
                    (Column::Folder, FolderRow::Folder { path, .. }) => Some(path.clone()),
                    _ => None,
                };
                if let Some(folder) = folder {
                    let k = (account, folder);
                    if worktree::repo_root(&k.1).is_none() {
                        note = Some("not a git repository — no worktree possible here".to_string());
                    } else if !marked.remove(&k) {
                        marked.insert(k);
                    }
                }
            }
            KeyCode::Enter if cursor.on_start => break Some(PaneAdd::Start),
            KeyCode::Enter => {
                let profile = &profiles[account].name;
                match cursor.choice(&rows, cwd) {
                    Choice::Fresh(dir) => {
                        pick = if marked.contains(&(account, dir.clone())) {
                            ask_worktree(profile, &dir, &taken)?
                        } else {
                            Some(Target::plain(profile, dir))
                        };
                    }
                    Choice::Resume { folder, group, session } => {
                        if let Some(file) = projects.get(&account).and_then(|g| g.get(group)).and_then(|g| g.sessions.get(session)) {
                            // Claude finds a session by the folder it started in.
                            let dir = sessions::started_folder(&file.file).map(|d| std::path::PathBuf::from(d.replace('/', std::path::MAIN_SEPARATOR_STR))).unwrap_or(folder);
                            match resume_target(profile, &file.id, dir, queue.as_deref().map_or(&[][..], |q| q)) {
                                Ok(t) => pick = Some(t),
                                Err(why) => note = Some(why),
                            }
                        }
                    }
                    Choice::NewWorktree => pick = prompt_worktree_with_dir(profile, cwd, &taken)?,
                    // Esc in the prompt just returns to the columns.
                    Choice::ChoosePath => pick = prompt_dir(&format!("{profile} — which directory?"), cwd)?.map(|dir| Target::plain(profile, dir)),
                }
                ui::hide_cursor();
            }
            _ => {}
        }
        let Some(pick) = pick else { continue };
        match queue.as_deref_mut() {
            Some(q) => {
                if q.len() < MAX_TOTAL {
                    q.push(pick);
                }
                // At the open-pane limit nothing more can be added, so launch.
                if q.len() >= MAX_TOTAL {
                    break Some(PaneAdd::Start);
                }
            }
            None => break Some(PaneAdd::Pick(pick)),
        }
    };
    session::flush_preview_cache();
    ui::show_cursor();
    Ok(result)
}

/// N Claude sessions side by side, chosen here. With panes already running,
/// the chosen ones are added to them. Panes can be added (F7) and closed (F8)
/// while running, and a pane whose session exits on its own is dropped without
/// disturbing the others; the split ends only when the last pane is gone (or
/// Ctrl+Q). `session` is left holding the panes if the user detaches.
pub fn run_split(profiles: &[Profile], session: &mut Option<Session>) -> Result<()> {
    let cwd = std::env::current_dir()?;

    let mut chosen: Vec<Target> = vec![];
    // The picker keeps adding to `chosen` until "Start" (one pane = a solo
    // session, two or more = a split) or the open-pane limit; Esc cancels the
    // whole thing. Only the first few are drawn (as many as fit, at most 9);
    // the rest start in the pane list.
    if pick_pane_target(profiles, &cwd, "", Some(&mut chosen))?.is_none() {
        return Ok(());
    }
    if chosen.is_empty() {
        return Ok(());
    }
    open_targets(profiles, session, &chosen)
}

/// Opens `request` as a pane: beside the running ones, if there are any.
pub fn open(profiles: &[Profile], session: &mut Option<Session>, request: &OpenRequest) -> Result<()> {
    let target = Target::requested(request, &std::env::current_dir()?);
    open_targets(profiles, session, std::slice::from_ref(&target))
}

/// Shows `targets` as panes and runs the split until it ends or detaches. A
/// running session takes them in, so it is never replaced (which would kill its
/// panes); a pane that fails to start there only leaves a message.
fn open_targets(profiles: &[Profile], session: &mut Option<Session>, targets: &[Target]) -> Result<()> {
    let Some(mut running) = session.take() else {
        *session = run_split_targets(profiles, targets)?;
        return Ok(());
    };
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    settle(&mut running.panes, &mut running.focus, cols, rows);
    let mut toast = None;
    for target in targets {
        match open_in(&mut running.panes, &mut running.focus, target, cols, rows) {
            Ok(message) => toast = message.or(toast),
            Err(e) => toast = Some(format!("{}: {e}", target.profile)),
        }
    }
    *session = resume_with(running, profiles, toast)?;
    Ok(())
}

/// The pane already running `session_id` for `profile`.
fn running_session(panes: &[Pane], profile: &str, session_id: &str) -> Option<usize> {
    panes.iter().position(|p| p.claude && p.meta.profile == profile && p.saved().session_id.as_deref() == Some(session_id))
}

/// Brings pane `idx` on screen and focuses it. Returns a message worth showing.
fn reveal(panes: &mut Vec<Pane>, focus: &mut usize, idx: usize, cols: u16, rows: u16) -> Option<String> {
    let full = sidebar::full_index(panes);
    let mut toast = None;
    if panes[idx].meta.mode == Mode::Hidden || full.is_some_and(|f| f != idx) {
        let mode = if full.is_some() { Mode::Full } else { Mode::Small };
        toast = sidebar::set_mode(panes, focus, idx, mode, shown_cap(cols, rows));
    }
    if panes[idx].meta.mode != Mode::Hidden {
        sidebar::focus_pane(panes, focus, idx);
    }
    settle(panes, focus, cols, rows);
    toast
}

/// Adds the pane `target` describes to a running set. A session that already
/// has a pane is shown there instead: two Claudes must not write one transcript.
fn open_in(panes: &mut Vec<Pane>, focus: &mut usize, target: &Target, cols: u16, rows: u16) -> Result<Option<String>> {
    if let Some(i) = target.resume.as_deref().and_then(|id| running_session(panes, &target.profile, id)) {
        let toast = reveal(panes, focus, i, cols, rows);
        return Ok(toast.or_else(|| Some("that session is already open".to_string())));
    }
    if let Some(place) = target.resume.as_deref().and_then(|id| workspace::running(Some(&target.profile), Some(id), false)) {
        return Ok(Some(format!("that session is open in {place}: close it there first")));
    }
    if panes.len() >= MAX_TOTAL {
        return Ok(Some("pane limit reached".to_string()));
    }
    let (pc, pr) = spawn_geometry(panes, cols, rows);
    let pane = spawn_target(target, pc, pr)?;
    Ok(show_new(panes, focus, pane, cols, rows))
}

/// Run a split of exactly the given profiles (one pane each, in order), all
/// in the current directory. `profiles` is the full account list, used only
/// to offer choices when a pane is added mid-split. Split out from the
/// picker so it can be driven directly (tests, a CLI entry).
///
/// Returns `Some(Session)` if the user detached (Ctrl+B) — the panes keep
/// running in the background and the cockpit can `resume` them later — or
/// `None` if they quit (Ctrl+Q) or the last pane exited.
pub fn run_split_profiles(profiles: &[Profile], profile_names: &[String]) -> Result<Option<Session>> {
    let cwd = std::env::current_dir()?;
    let targets: Vec<Target> = profile_names.iter().map(|n| Target::plain(n, cwd.clone())).collect();
    run_split_targets(profiles, &targets)
}

/// Same as `run_split_profiles`, but each pane can launch into its own
/// project directory instead of all sharing the caller's cwd — what the
/// interactive picker (`pick_pane_target`, → to pick another project)
/// needs underneath.
fn run_split_targets(profiles: &[Profile], targets: &[Target]) -> Result<Option<Session>> {
    start_split(profiles, targets, std::env::current_dir()?, None)
}

/// What `start_split` needs beyond the targets when reopening a saved layout.
struct Restoring {
    claim: workspace::Claim,
    /// The target to focus.
    focus: usize,
    /// Why panes were left out, shown once the split is up.
    notes: Vec<String>,
}

/// Reopens a saved layout. It is deleted once the new panes are saved.
pub fn restore(profiles: &[Profile], saved: &workspace::Saved) -> Result<Option<Session>> {
    let claim = workspace::Claim::new(&saved.path).ok_or_else(|| anyhow::anyhow!("that layout is no longer available"))?;
    let (planned, focus, notes) = workspace::plan(&saved.workspace, &workspace::Disk, || uuid::Uuid::new_v4().to_string());
    if planned.is_empty() {
        return Err(anyhow::anyhow!("nothing to restore: {}", notes.join("; ")));
    }
    let cwd = if saved.workspace.cwd.is_dir() { saved.workspace.cwd.clone() } else { std::env::current_dir()? };
    let targets: Vec<Target> = planned
        .into_iter()
        .map(|r| Target { restore: Some(r.clone()), ..Target::plain(&r.saved.profile, r.dir) })
        .collect();
    start_split(profiles, &targets, cwd, Some(Restoring { claim, focus, notes }))
}

fn start_split(profiles: &[Profile], targets: &[Target], cwd: std::path::PathBuf, mut restoring: Option<Restoring>) -> Result<Option<Session>> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let cap = shown_cap(cols, rows);
    let (_, gw) = grid_area(cols);
    let (pane_cols, pane_rows) = pane_geometry(gw, rows, targets.len().min(cap));

    // Each spawn opens a ConPTY and starts a process — noticeable serially
    // with several panes, so do them concurrently (order is preserved).
    let spawned: Vec<Result<Pane>> = std::thread::scope(|scope| {
        let handles: Vec<_> = targets
            .iter()
            .map(|t| scope.spawn(move || spawn_target(t, pane_cols, pane_rows)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow::anyhow!("pane spawn panicked")))).collect()
    });
    let mut panes: Vec<Pane> = Vec::with_capacity(targets.len());
    let mut keeper = Keeper::new(cwd.clone());
    let mut focus = 0usize;
    for (i, (target, pane)) in targets.iter().zip(spawned).enumerate() {
        match pane {
            Ok(p) => {
                if restoring.as_ref().is_some_and(|r| r.focus == i) {
                    focus = panes.len();
                }
                // The first `cap` are drawn, the rest wait in the list.
                let idx = register(&mut panes, p);
                panes[idx].meta.mode = match &target.restore {
                    Some(r) => r.saved.mode,
                    None if idx < cap => Mode::Small,
                    None => Mode::Hidden,
                };
            }
            // A restored pane that cannot start stays saved for next time.
            Err(e) if restoring.is_some() => {
                if let (Some(r), Some(planned)) = (&mut restoring, &target.restore) {
                    r.notes.push(format!("{}: {e}", planned.saved.profile));
                    keeper.lost.push(planned.saved.clone());
                }
            }
            Err(e) => {
                for p in &mut panes {
                    let _ = p.child.kill();
                }
                return Err(e);
            }
        }
    }
    let mut toast = None;
    if let Some(r) = restoring {
        if panes.is_empty() {
            // The claim is dropped unfinished, so the layout survives.
            return Err(anyhow::anyhow!("nothing could be restored: {}", r.notes.join("; ")));
        }
        toast = (!r.notes.is_empty()).then(|| format!("not restored: {}", r.notes.join("; ")));
        keeper.claim = Some(r.claim);
    }
    let target = focus;
    sidebar::focus_pane(&mut panes, &mut focus, target);
    settle(&mut panes, &mut focus, cols, rows);

    ui::hide_cursor();
    // The shared `cwd` here (not each pane's own project) is what F9/`
    // shell`'s drop-to-shell and F7's "add a pane" default to — cockpit's
    // own launch directory, not whichever project a given pane happens to
    // be running in.
    let exit = run_loop(&mut panes, &mut focus, profiles, &cwd, &mut keeper, toast);
    ui::show_cursor();
    finish(panes, focus, cwd, keeper, exit)
}

/// How often a running split writes its layout.
const SAVE_EVERY: Duration = Duration::from_secs(1);

/// Where the focused pane lands once the panes marked in `left_out` are gone:
/// its place among the rest, or the nearest one before it.
fn saved_focus(left_out: &[bool], focus: usize) -> usize {
    let before = left_out.iter().take(focus).filter(|&&out| !out).count();
    let kept = left_out.iter().filter(|&&out| !out).count();
    before.min(kept.saturating_sub(1))
}

/// Keeps a split's saved layout (see `workspace.rs`) in step with its panes.
struct Keeper {
    store: Option<workspace::Store>,
    /// The folder cockpit ran in.
    cwd: std::path::PathBuf,
    /// Panes that are gone but stay saved: their program failed.
    lost: Vec<SavedPane>,
    /// The layout this split was restored from, deleted once saved again.
    claim: Option<workspace::Claim>,
    /// Usage limits already announced, by account. Kept here so detaching
    /// does not announce them again.
    told: std::collections::HashMap<String, u64>,
    saved_at: Option<std::time::Instant>,
}

impl Keeper {
    fn new(cwd: std::path::PathBuf) -> Keeper {
        Keeper { store: workspace::Store::create_in(&workspace::dir()), cwd, lost: Vec::new(), claim: None, told: Default::default(), saved_at: None }
    }

    fn save(&mut self, panes: &[Pane], focus: usize) {
        self.saved_at = Some(std::time::Instant::now());
        let Some(store) = &mut self.store else { return };
        // The main screen is not part of a layout: it is opened when wanted.
        let home: Vec<bool> = panes.iter().map(|p| p.home.is_some()).collect();
        let saved = panes.iter().filter(|p| p.home.is_none()).map(Pane::saved).chain(self.lost.iter().cloned()).collect();
        // What runs now, for the other app to see (see `workspace`).
        let running = panes
            .iter()
            .filter(|p| p.home.is_none())
            .map(|p| workspace::Running {
                profile: p.meta.profile.clone(),
                session_id: if p.claude { p.saved().session_id } else { None },
                dir: p.meta.worktree.as_ref().map_or_else(|| p.meta.project.clone(), |w| w.path.clone()),
            })
            .collect();
        let layout = workspace::Workspace { cwd: self.cwd.clone(), focus: saved_focus(&home, focus), panes: saved, app: "terminal".to_string(), running };
        if store.save(&layout) {
            if let Some(claim) = self.claim.take() {
                claim.finish();
            }
        }
    }

    /// `save`, at most once per `SAVE_EVERY`.
    fn tick(&mut self, panes: &[Pane], focus: usize) {
        if self.saved_at.map_or(true, |at| at.elapsed() >= SAVE_EVERY) {
            self.save(panes, focus);
        }
    }
}

/// A detached split/session handed back to the cockpit: its panes' PTYs and
/// reader threads keep running so it can be resumed with its screen state
/// intact. Dropping it (cockpit quit, or a quit/errored resume) kills the
/// child processes.
pub struct Session {
    panes: Vec<Pane>,
    focus: usize,
    cwd: std::path::PathBuf,
    keeper: Keeper,
}

impl Session {
    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for pane in &mut self.panes {
            let _ = pane.child.kill();
        }
    }
}

/// Whether the run loop returned because the user quit/last pane exited, or
/// because they detached back to the cockpit.
enum LoopExit {
    Quit,
    Detach,
}

/// Turns a run-loop outcome into either a live `Session` (detach) or a clean
/// teardown (quit / error), killing children in the latter cases.
fn finish(mut panes: Vec<Pane>, focus: usize, cwd: std::path::PathBuf, keeper: Keeper, exit: Result<LoopExit>) -> Result<Option<Session>> {
    match exit {
        Ok(LoopExit::Detach) => Ok(Some(Session { panes, focus, cwd, keeper })),
        Ok(LoopExit::Quit) => {
            for pane in &mut panes {
                let _ = pane.child.kill();
            }
            Ok(None)
        }
        Err(e) => {
            for pane in &mut panes {
                let _ = pane.child.kill();
            }
            Err(e)
        }
    }
}

/// Re-enters a previously detached session, reflowing it to the current
/// terminal size first. Same return contract as `run_split_profiles`. On
/// quit or error `session` is dropped, which kills its children.
pub fn resume(session: Session, profiles: &[Profile]) -> Result<Option<Session>> {
    resume_with(session, profiles, None)
}

/// `resume`, showing `toast` as the split comes back.
fn resume_with(mut session: Session, profiles: &[Profile], toast: Option<String>) -> Result<Option<Session>> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    settle(&mut session.panes, &mut session.focus, cols, rows);
    ui::hide_cursor();
    let cwd = session.cwd.clone();
    let exit = run_loop(&mut session.panes, &mut session.focus, profiles, &cwd, &mut session.keeper, toast);
    ui::show_cursor();
    match exit {
        Ok(LoopExit::Detach) => Ok(Some(session)),
        Ok(LoopExit::Quit) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Resizes one pane's real PTY and vt100 mirror together — both have to
/// agree, or the child's own auto-wrap point (governed by the real PTY
/// size) and our cursor/render math (governed by the vt100 size) drift
/// apart.
fn resize_pane(pane: &Pane, rows: u16, cols: u16) {
    let changed = pane.parser.lock().map(|p| p.screen().size() != (rows, cols)).unwrap_or(false);
    if changed && pane.claude_quirks() {
        if let Ok(mut t) = pane.nudge_at.lock() {
            *t = Some(std::time::Instant::now() + RESIZE_NUDGE);
        }
    }
    let _ = pane.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    if let Ok(mut p) = pane.parser.lock() {
        p.set_size(rows, cols);
    }
    pane.gen.fetch_add(1, Ordering::Relaxed);
    pane.dirty.store(true, Ordering::Relaxed);
}

/// Resizes the drawn panes to their cells for the current terminal size. A
/// full pane takes the whole grid area; the panes behind it keep their size
/// (they are not drawn) until it goes back to small. Hidden panes are never
/// resized.
fn relayout(panes: &[Pane], cols: u16, rows: u16) {
    let drawn = sidebar::drawn(panes);
    if drawn.is_empty() {
        return;
    }
    let (_, gw) = grid_area(cols);
    let (pc, pr) = pane_geometry(gw, rows, drawn.len());
    for &i in &drawn {
        resize_pane(&panes[i], pr, pc);
    }
}

fn mark_all(panes: &[Pane]) {
    for p in panes {
        p.gen.fetch_add(1, Ordering::Relaxed);
        p.dirty.store(true, Ordering::Relaxed);
    }
}

/// Restores the pane-state invariants for the current terminal size (at most
/// `shown_cap` drawn, at least one drawn, focus on a drawn pane), then
/// re-lays out and marks everything for repaint. Call after any change to the
/// pane set, a pane's mode, or the terminal size.
fn settle(panes: &mut [Pane], focus: &mut usize, cols: u16, rows: u16) {
    if panes.is_empty() {
        return;
    }
    sidebar::settle(panes, focus, shown_cap(cols, rows));
    relayout(panes, cols, rows);
    mark_all(panes);
}

/// Adds a spawned pane to the set: unique id and a title numbered within its
/// profile + project + kind. Returns its index.
fn register(panes: &mut Vec<Pane>, mut pane: Pane) -> usize {
    pane.meta.id = sidebar::next_id(panes);
    name_pane(panes, &mut pane);
    panes.push(pane);
    panes.len() - 1
}

/// Titles `pane`, numbered within its profile + project + kind among `panes`.
fn name_pane(panes: &[Pane], pane: &mut Pane) {
    let kind = if pane.home.is_some() {
        "home"
    } else if pane.meta.shell {
        "shell"
    } else {
        pane.agent.id()
    };
    let mut n = 1;
    loop {
        let title = format!("{kind} {n}");
        let taken = panes.iter().any(|p| p.meta.profile == pane.meta.profile && p.meta.project == pane.meta.project && p.meta.title == title);
        if !taken {
            pane.meta.title = title;
            break;
        }
        n += 1;
    }
}

/// How often the panes' accounts are checked for a usage limit.
const QUOTA_EVERY: Duration = Duration::from_secs(5);

/// Marks the panes whose account is at its limit and returns the accounts that
/// newly reached it, and whether any mark changed.
fn check_limits(panes: &mut [Pane], told: &mut std::collections::HashMap<String, u64>) -> (Vec<String>, bool) {
    find_new_sessions(panes);
    let mut limits: std::collections::BTreeMap<String, Option<u64>> = Default::default();
    let (mut news, mut changed) = (Vec::new(), false);
    for pane in panes.iter_mut().filter(|p| p.claude) {
        let account = pane.meta.profile.clone();
        let limit = *limits.entry(account.clone()).or_insert_with(|| {
            let limit = quota::load(&account).and_then(|q| quota::limit(&q));
            if quota::announce(told, &account, limit) {
                news.push(account.clone());
            }
            limit
        });
        changed |= pane.meta.limited != limit.is_some();
        pane.meta.limited = limit.is_some();
    }
    (news, changed)
}

/// Codex and Pi choose their own session ids: learn them once the files exist,
/// so the panes can be restored and are not opened twice.
fn find_new_sessions(panes: &mut [Pane]) {
    for i in 0..panes.len() {
        let pane = &panes[i];
        if !pane.claude || pane.agent == Agent::Claude || pane.session_id.is_some() {
            continue;
        }
        let taken: Vec<String> = panes.iter().filter_map(|p| p.session_id.clone()).collect();
        let found = agent_data::started_since(&agent::home(&pane.meta.profile), &pane.meta.project, pane.started, &taken);
        panes[i].session_id = found;
    }
}

/// Moves the focused pane's session to another account: copies it, starts it
/// there in the same place, and only then closes the old pane. Returns a
/// message worth showing.
fn hand_off_pane(panes: &mut [Pane], focus: usize, profiles: &[Profile]) -> Result<(Option<String>, bool)> {
    let running = panes[focus].child.try_wait().ok().flatten().is_none();
    let old = &panes[focus];
    if !old.claude {
        return Ok((Some("only a Claude pane can be handed off".to_string()), false));
    }
    let from = old.meta.profile.clone();
    if !old.agent.can_hand_off() {
        return Ok((Some(format!("handing off is only available for Claude Code, not {}", old.agent.title())), false));
    }
    let Some(id) = old.saved().session_id else { return Ok((Some("this pane has not reported its session".to_string()), false)) };
    let mark = profiles.iter().position(|p| p.name == from).map_or(-1, |i| i as i64);
    if old.meta.status == Status::Working && running {
        let option = |label: &str, value: &str| picker::ListOption { label: label.into(), value: value.into(), note: None };
        let options = [option("No, let it finish", "no"), option("Yes, hand it off now", "yes")];
        let answer = picker::choose_from_list(profiles, mark, "This pane is still working. Hand it off anyway?", Some("what it has not written yet is lost"), &options, None)?;
        if !matches!(answer, picker::ListChoice::Picked(v) if v == "yes") {
            return Ok((None, false));
        }
    }
    if !profiles.iter().any(|p| p.name != from && p.agent.can_hand_off()) {
        return Ok((Some("need a second Claude account to hand off into".to_string()), false));
    }
    let Some(to) = crate::pick_handoff_target(profiles, mark, &from)? else { return Ok((None, false)) };
    let landed = match crate::copy_asking(profiles, mark, &from, &to, &id) {
        Ok(Some(landed)) => landed,
        Ok(None) => return Ok((None, false)),
        Err(e) => return Ok((Some(format!("handoff failed: {e}")), false)),
    };
    let (copy, stripped) = (landed.target.clone(), landed.stripped);
    // Claude finds a session by the folder it started in.
    let place = old.meta.worktree.as_ref().map_or(&old.meta.project, |w| &w.path);
    let dir = sessions::started_folder(&copy)
        .map(|d| std::path::PathBuf::from(d.replace('/', std::path::MAIN_SEPARATOR_STR)))
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| place.clone());
    let (rows, cols) = old.parser.lock().map(|p| p.screen().size()).unwrap_or((24, 80));
    let mut new = match spawn_claude_pane(&to, &dir, &Start::Resume(landed.id.clone()), cols, rows) {
        Ok(pane) => pane,
        Err(e) => {
            // Left behind, the copy would block the next attempt, and leave
            // the other account holding part of a session.
            if let Some(copied) = landed.copied {
                copied.undo();
            }
            return Ok((Some(format!("handoff failed: {e}")), false));
        }
    };
    new.meta = PaneMeta { profile: to.clone(), limited: false, status: Status::Unknown, title: String::new(), ..old.meta.clone() };
    name_pane(panes, &mut new);
    let mut replaced = std::mem::replace(&mut panes[focus], new);
    let _ = replaced.child.kill();
    let note = if stripped == 0 { String::new() } else { format!(" ({stripped} thinking blocks stripped)") };
    Ok((Some(format!("handed off from {from} to {to}{note}")), true))
}

/// Puts a freshly spawned pane on screen: small (or full when another pane is
/// full), evicting if the grid is at its cap, and focuses it.
fn show_new(panes: &mut Vec<Pane>, focus: &mut usize, pane: Pane, cols: u16, rows: u16) -> Option<String> {
    let idx = register(panes, pane);
    let mode = if sidebar::full_index(panes).is_some() { Mode::Full } else { Mode::Small };
    let toast = sidebar::set_mode(panes, focus, idx, mode, shown_cap(cols, rows));
    if panes[idx].meta.mode != Mode::Hidden {
        sidebar::focus_pane(panes, focus, idx);
    }
    settle(panes, focus, cols, rows);
    toast
}

/// PTY size for a pane about to be added: one more than are drawn now, so it
/// usually starts at its final size.
fn spawn_geometry(panes: &[Pane], cols: u16, rows: u16) -> (u16, u16) {
    let (_, gw) = grid_area(cols);
    let n = (sidebar::shown_count(panes) + 1).min(shown_cap(cols, rows)).max(1);
    pane_geometry(gw, rows, n)
}

/// Opens the profile picker and, if one is chosen, spawns it as a new pane
/// and shows it (see `show_new`). Returns a message worth showing, if any.
fn add_pane(panes: &mut Vec<Pane>, focus: &mut usize, profiles: &[Profile], cwd: &std::path::Path) -> Result<Option<String>> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    if panes.len() >= MAX_TOTAL {
        return Ok(Some("pane limit reached".to_string()));
    }
    let choice = pick_pane_target(profiles, cwd, "Add a pane — which profile?", None)?;
    ui::hide_cursor(); // the picker shows it again
    let mut toast = None;
    if let Some(PaneAdd::Pick(target)) = choice {
        match open_in(panes, focus, &target, cols, rows) {
            Ok(message) => toast = message,
            // A failed worktree (git refused) must not take the panel down.
            Err(e) if target.worktree.is_some() => toast = Some(format!("worktree failed: {e}")),
            Err(e) => return Err(e),
        }
    }
    mark_all(panes);
    Ok(toast)
}

/// Asks which directory a new shell pane should start in. Empty input means
/// `cwd`; a relative path is taken against `cwd`. Esc cancels (None); a path
/// that isn't a directory keeps the prompt open with an error.
struct LineEdit {
    buf: String,
    cursor: usize, // char index
}

impl LineEdit {
    fn new(initial: &str) -> Self {
        LineEdit { buf: initial.to_string(), cursor: initial.chars().count() }
    }
    fn byte_pos(&self, char_idx: usize) -> usize {
        self.buf.char_indices().nth(char_idx).map(|(i, _)| i).unwrap_or(self.buf.len())
    }
    fn left(&mut self) { if self.cursor > 0 { self.cursor -= 1; } }
    fn right(&mut self) { let n = self.buf.chars().count(); if self.cursor < n { self.cursor += 1; } }
    fn home(&mut self) { self.cursor = 0; }
    fn end(&mut self) { self.cursor = self.buf.chars().count(); }
    fn insert(&mut self, c: char) { let p = self.byte_pos(self.cursor); self.buf.insert(p, c); self.cursor += 1; }
    fn backspace(&mut self) { if self.cursor > 0 { self.cursor -= 1; let p = self.byte_pos(self.cursor); self.buf.remove(p); } }
    fn delete(&mut self) { if self.cursor < self.buf.chars().count() { let p = self.byte_pos(self.cursor); self.buf.remove(p); } }
    fn col(&self, prefix_len: usize) -> usize { prefix_len + self.cursor + 1 }
}

fn resolve_dir_input(input: &str, cwd: &std::path::Path) -> std::path::PathBuf {
    let trimmed = input.trim().trim_matches('"');
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    let expanded = match trimmed.strip_prefix('~') {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(['/', '\\'])) => format!("{home}{rest}"),
        _ => trimmed.to_string(),
    };
    let p = std::path::PathBuf::from(&expanded);
    if p.is_absolute() { p } else { cwd.join(expanded) }
}

/// Marker and trailing space around a folder name in the grid, plus its
/// separator.
const FOLDER_CELL_EXTRA: usize = 5;
/// Space left of the folder grid.
const FOLDER_INDENT: usize = 3;

/// The folders offered under a directory field: those matching what is typed,
/// in a grid.
#[derive(Default)]
struct Folders {
    /// The text the list was made for.
    input: Option<String>,
    names: Vec<String>,
    selected: usize,
    /// The arrows move through the grid; otherwise Left/Right belong to the
    /// text field.
    browsing: bool,
    /// While Tab is cycling through the matches: what was typed, which the
    /// list was made for and Esc brings back.
    cycling: Option<String>,
}

impl Folders {
    fn refresh(&mut self, input: &str, cwd: &std::path::Path) {
        if self.input.as_deref() == Some(input) {
            return;
        }
        let (parent, name) = dirpick::split(input);
        let dir = if parent.is_empty() { cwd.to_path_buf() } else { resolve_dir_input(parent, cwd) };
        self.names = dirpick::matches(&dir, name);
        self.selected = 0;
        self.browsing = false;
        self.cycling = None;
        self.input = Some(input.to_string());
    }

    fn grid(&self, width: usize) -> (usize, usize) {
        dirpick::grid(&self.names, width.saturating_sub(FOLDER_INDENT + 1), FOLDER_CELL_EXTRA)
    }

    /// Handles the folder keys. Tab and Shift+Tab put the next or previous
    /// match in the field (a lone match is opened at once); Enter or a
    /// separator then opens it and Esc brings back what was typed. Ctrl+
    /// Backspace or Alt+Up goes one folder up. Up/Down enter the grid, where
    /// the arrows move, Enter opens and Esc goes back to typing. Returns false
    /// for any key left to the field.
    fn key(&mut self, code: KeyCode, ctrl: bool, alt: bool, edit: &mut LineEdit) -> bool {
        self.key_at(code, ctrl, alt, edit, ui::term_width())
    }

    fn key_at(&mut self, code: KeyCode, ctrl: bool, alt: bool, edit: &mut LineEdit, width: usize) -> bool {
        // Resize arrives as Null and must not change anything.
        if code == KeyCode::Null {
            return false;
        }
        if (code == KeyCode::Backspace && ctrl) || (code == KeyCode::Up && alt) {
            let from = self.cycling.take().unwrap_or_else(|| edit.buf.clone());
            self.move_to(edit, dirpick::up(&from));
            return true;
        }
        match code {
            KeyCode::Tab => self.cycle(true, edit),
            KeyCode::BackTab => self.cycle(false, edit),
            _ if self.cycling.is_some() => return self.key_while_cycling(code, edit),
            KeyCode::Enter if self.browsing => self.open(edit),
            KeyCode::Esc if self.browsing => self.browsing = false,
            KeyCode::Up | KeyCode::Down if !self.browsing => self.browsing = !self.names.is_empty(),
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right if self.browsing => {
                let to = match code {
                    KeyCode::Up => dirpick::Move::Up,
                    KeyCode::Down => dirpick::Move::Down,
                    KeyCode::Left => dirpick::Move::Left,
                    _ => dirpick::Move::Right,
                };
                self.selected = dirpick::step(self.selected, self.names.len(), self.grid(width).0, to);
            }
            _ => {
                self.browsing = false;
                return false;
            }
        }
        true
    }

    fn key_while_cycling(&mut self, code: KeyCode, edit: &mut LineEdit) -> bool {
        match code {
            // The field already ends in a separator: just open the folder.
            KeyCode::Enter | KeyCode::Char('/') | KeyCode::Char('\\') => self.settle(),
            KeyCode::Esc => {
                if let Some(typed) = self.cycling.take() {
                    self.input = Some(typed.clone());
                    *edit = LineEdit::new(&typed);
                    self.selected = 0;
                }
            }
            // Into the grid, on the folder the cycle had reached.
            KeyCode::Up | KeyCode::Down => {
                if let Some(typed) = self.cycling.take() {
                    self.input = Some(typed.clone());
                    *edit = LineEdit::new(&typed);
                    self.browsing = true;
                }
            }
            // Anything else works on the text as it now stands.
            _ => {
                self.settle();
                return false;
            }
        }
        true
    }

    /// Puts the next (or previous) match in the field, keeping the list that
    /// was made for what was typed.
    fn cycle(&mut self, forward: bool, edit: &mut LineEdit) {
        let count = self.names.len();
        if count == 0 {
            return;
        }
        if count == 1 {
            self.open(edit);
            return;
        }
        self.selected = match (&self.cycling, self.browsing) {
            (Some(_), _) => (self.selected + if forward { 1 } else { count - 1 }) % count,
            // From the grid, take the highlighted folder first.
            (None, true) => self.selected,
            (None, false) => if forward { 0 } else { count - 1 },
        };
        let typed = self.cycling.take().unwrap_or_else(|| edit.buf.clone());
        *edit = LineEdit::new(&dirpick::accept(&typed, &self.names[self.selected]));
        // The list stays: this text is not a new search.
        self.input = Some(edit.buf.clone());
        self.cycling = Some(typed);
        self.browsing = false;
    }

    /// Ends a cycle where it is: the next `refresh` lists for the field's text.
    fn settle(&mut self) {
        self.cycling = None;
        self.input = None;
        self.browsing = false;
    }

    fn move_to(&mut self, edit: &mut LineEdit, text: String) {
        *edit = LineEdit::new(&text);
        self.settle();
    }

    fn open(&mut self, edit: &mut LineEdit) {
        if let Some(name) = self.names.get(self.selected) {
            let text = dirpick::accept(&edit.buf, name);
            self.move_to(edit, text);
        }
    }

    /// The grid and its key hint, to draw under the field.
    fn lines(&self) -> Vec<String> {
        let (width, height) = crossterm::terminal::size().map(|(w, h)| (w as usize, h as usize)).unwrap_or((80, 21));
        self.lines_at(width, height.saturating_sub(11))
    }

    fn lines_at(&self, width: usize, room: usize) -> Vec<String> {
        let (cols, cell) = self.grid(width);
        let total = self.names.len().div_ceil(cols);
        let range = dirpick::window(total, self.selected / cols, room);
        let indent = " ".repeat(FOLDER_INDENT);
        let mut lines = Vec::new();
        if range.start > 0 {
            lines.push(ui::color::dim(&format!("{indent}  ↑ {} more", range.start * cols)));
        }
        for row in range.clone() {
            let mut line = indent.clone();
            for (i, folder) in self.names.iter().enumerate().skip(row * cols).take(cols) {
                let room = cell.saturating_sub(FOLDER_CELL_EXTRA - 1);
                let short = if folder.chars().count() > room {
                    format!("{}…", folder.chars().take(room.saturating_sub(1)).collect::<String>())
                } else {
                    folder.clone()
                };
                let name = format!("{short}{}", std::path::MAIN_SEPARATOR);
                let item = if i == self.selected {
                    let name = if self.browsing { ui::color::orange_bold(&name) } else { name };
                    format!("{} {name}", ui::color::orange(ui::glyph::pointer()))
                } else {
                    format!("  {name}")
                };
                line.push_str(&layout::pad_to(&item, cell));
            }
            lines.push(line.trim_end().to_string());
        }
        if range.end < total {
            lines.push(ui::color::dim(&format!("{indent}  ↓ {} more", self.names.len() - range.end * cols)));
        }
        if self.names.is_empty() {
            lines.push(ui::color::dim("     (no folder matches)"));
        }
        lines.push(ui::color::dim(if self.cycling.is_some() {
            "   Tab/Shift+Tab cycle · Enter or \\ open · Esc undo"
        } else if self.browsing {
            "   ←↑↓→ move · Enter open · Tab cycle · Esc back to typing"
        } else {
            "   Tab cycle · ↑/↓ browse · Ctrl+Backspace up a folder"
        }));
        lines
    }
}

fn prompt_dir(title: &str, cwd: &std::path::Path) -> Result<Option<std::path::PathBuf>> {
    let mut edit = LineEdit::new(&dirpick::open(&cwd.to_string_lossy()));
    let mut folders = Folders::default();
    let mut error = String::new();
    const PREFIX: &str = "   Directory: ";
    ui::show_cursor();
    let result = loop {
        folders.refresh(&edit.buf, cwd);
        let mut lines = vec![
            format!("{} {}", ui::color::orange(ui::glyph::back()), ui::color::bold(title)),
            String::new(),
            format!("{PREFIX}{}", edit.buf),
        ];
        lines.extend(folders.lines());
        lines.push(if error.is_empty() { ui::color::dim("   Enter confirm · Esc cancel") } else { ui::color::red(&format!("   {error}")) });
        ui::repaint_at(&lines, 3, edit.col(PREFIX.len()));
        let key = read_key()?;
        if folders.key(key.code, key.ctrl, key.alt, &mut edit) {
            error.clear();
            continue;
        }
        match key.code {
            KeyCode::Esc => break None,
            KeyCode::Enter => {
                let path = resolve_dir_input(&edit.buf, cwd);
                if path.is_dir() { break Some(path); }
                error = format!("not a directory: {}", edit.buf.trim());
            }
            KeyCode::Left => edit.left(),
            KeyCode::Right => edit.right(),
            KeyCode::Home => edit.home(),
            KeyCode::End => edit.end(),
            KeyCode::Backspace => { edit.backspace(); error.clear(); }
            KeyCode::Delete => { edit.delete(); error.clear(); }
            KeyCode::Char(c) if !key.ctrl && !key.alt => { edit.insert(c); error.clear(); }
            _ => {}
        }
    };
    ui::hide_cursor();
    Ok(result)
}

/// Combined directory + worktree prompt on one screen for the NewWorktree flow.
/// Directory field is pre-filled with `cwd`; Enter confirms it (must be a repo)
/// and drops to the Name field inline. Esc on Name goes back to Directory.
fn prompt_worktree_with_dir(profile: &str, cwd: &std::path::Path, queued: &[String]) -> Result<Option<Target>> {
    const DIR_PREFIX: &str = "   Directory: ";
    const NAME_PREFIX: &str = "   Name    ";
    let mut dir = LineEdit::new(&dirpick::open(&cwd.to_string_lossy()));
    let mut folders = Folders::default();
    let mut name_edit = LineEdit::new("");
    let mut error = String::new();
    let mut on_name = false;

    let mut repo: Option<std::path::PathBuf> = None;
    let mut bases: Vec<String> = vec![];
    let mut base_i = 0usize;
    let mut suggested = String::new();

    let init_repo = |r: std::path::PathBuf, queued: &[String]| -> (Vec<String>, String, std::path::PathBuf) {
        let default_base = worktree::default_base(&r);
        let current = worktree::current_branch(&r);
        let mut b = vec![default_base.clone()];
        if current != "HEAD" && current != default_base { b.push(current); }
        let mut taken: Vec<String> = queued.to_vec();
        taken.extend(worktree::existing_names(&r));
        let sug = worktree::default_name(&taken, 2);
        (b, sug, r)
    };

    // Pre-compute if cwd is already a repo
    if let Some(r) = worktree::repo_root(cwd) {
        let (b, sug, r) = init_repo(r, queued);
        bases = b;
        suggested = sug;
        repo = Some(r);
    }

    let title = format!("{} — New worktree", profile);
    ui::show_cursor();
    let result = loop {
        let name = if name_edit.buf.is_empty() { suggested.clone() } else { name_edit.buf.clone() };
        let mut lines = vec![
            format!("{} {}", ui::color::orange(ui::glyph::back()), ui::color::bold(&title)),
            String::new(),
            format!("{DIR_PREFIX}{}", if on_name { ui::color::dim(&dir.buf) } else { dir.buf.clone() }),
            String::new(),
        ];
        if !on_name {
            folders.refresh(&dir.buf, cwd);
            lines.extend(folders.lines());
        }
        // The repository's fields, once the directory has been confirmed.
        if let Some(r) = repo.as_ref().filter(|_| on_name) {
            if on_name {
                lines.push(format!("{NAME_PREFIX}{}{}", ui::color::cyan(&name_edit.buf), if name_edit.buf.is_empty() { ui::color::dim(&suggested) } else { String::new() }));
            } else {
                lines.push(format!("{NAME_PREFIX}{}", ui::color::dim(&name)));
            }
            lines.push(format!("   From    {}{}", bases[base_i], if bases.len() > 1 { ui::color::dim("   (Tab: switch)") } else { String::new() }));
            lines.push(format!("   Folder  {}", ui::color::dim(&worktree::worktree_path(r, &name).display().to_string())));
            lines.push(format!("   Branch  {}", ui::color::dim(&worktree::branch_name(&name))));
            lines.push(String::new());
        }
        lines.push(match (on_name, error.is_empty()) {
            (_, false) => ui::color::red(&format!("   {error}")),
            (true, _) => ui::color::dim("   Enter create · Esc back"),
            (false, _) => ui::color::dim("   Enter confirm · Esc cancel"),
        });
        if on_name {
            ui::repaint_at(&lines, 5, name_edit.col(NAME_PREFIX.len()));
        } else {
            ui::repaint_at(&lines, 3, dir.col(DIR_PREFIX.len()));
        }
        let key = read_key()?;
        if on_name {
            match key.code {
                KeyCode::Esc => { on_name = false; error.clear(); }
                KeyCode::Tab => base_i = (base_i + 1) % bases.len().max(1),
                KeyCode::Enter => {
                    if let Some(r) = &repo {
                        if queued.contains(&name) {
                            error = "that name is already used by a queued pane".to_string();
                        } else if let Some(p) = worktree::name_problem(r, &name) {
                            error = p;
                        } else {
                            let resolved = resolve_dir_input(&dir.buf, cwd);
                            break Some(Target { worktree: Some(WorktreeSpec { name, base: bases[base_i].clone() }), ..Target::plain(profile, resolved) });
                        }
                    }
                }
                KeyCode::Left => name_edit.left(),
                KeyCode::Right => name_edit.right(),
                KeyCode::Home => name_edit.home(),
                KeyCode::End => name_edit.end(),
                KeyCode::Backspace => { name_edit.backspace(); error.clear(); }
                KeyCode::Delete => { name_edit.delete(); error.clear(); }
                KeyCode::Char(c) if !key.ctrl && !key.alt => { name_edit.insert(c); error.clear(); }
                _ => {}
            }
        } else {
            if folders.key(key.code, key.ctrl, key.alt, &mut dir) {
                error.clear();
                continue;
            }
            match key.code {
                KeyCode::Esc => break None,
                KeyCode::Enter => {
                    let path = resolve_dir_input(&dir.buf, cwd);
                    if !path.is_dir() {
                        error = format!("not a directory: {}", dir.buf.trim());
                    } else if let Some(r) = worktree::repo_root(&path) {
                        let (b, sug, r) = init_repo(r, queued);
                        bases = b;
                        suggested = sug;
                        base_i = 0;
                        name_edit = LineEdit::new("");
                        repo = Some(r);
                        on_name = true;
                        error.clear();
                    } else {
                        error = format!("{} is not a git repository", path.display());
                    }
                }
                KeyCode::Left => dir.left(),
                KeyCode::Right => dir.right(),
                KeyCode::Home => dir.home(),
                KeyCode::End => dir.end(),
                KeyCode::Backspace => { dir.backspace(); error.clear(); }
                KeyCode::Delete => { dir.delete(); error.clear(); }
                KeyCode::Char(c) if !key.ctrl && !key.alt => { dir.insert(c); error.clear(); }
                _ => {}
            }
        }
    };
    ui::hide_cursor();
    Ok(result)
}

/// Spawns a shell in `cwd` as a new pane, listed under the focused pane's
/// profile, and shows it. Returns a message worth showing, if any.
fn add_shell_pane(panes: &mut Vec<Pane>, focus: &mut usize, cwd: &std::path::Path) -> Result<Option<String>> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    if panes.len() >= MAX_TOTAL {
        return Ok(Some("pane limit reached".to_string()));
    }
    let profile = panes[*focus].meta.profile.clone();
    let (pc, pr) = spawn_geometry(panes, cols, rows);
    let pane = spawn_shell_pane(&profile, cwd, pc, pr)?;
    let toast = show_new(panes, focus, pane, cols, rows);
    mark_all(panes);
    Ok(toast)
}

/// Kills pane `idx`'s child and drops it from the set, moving focus to the
/// most recently used pane if it was the focused one. Returns true when no
/// panes are left (the caller then exits). Callers `settle` afterwards.
fn remove_pane(panes: &mut Vec<Pane>, focus: &mut usize, idx: usize) -> bool {
    let mut pane = panes.remove(idx);
    let _ = pane.child.kill();
    if panes.is_empty() {
        return true;
    }
    if idx < *focus {
        *focus -= 1;
    } else if idx == *focus {
        *focus = (0..panes.len()).max_by_key(|&i| panes[i].meta.last_focus).unwrap_or(0);
    }
    if *focus >= panes.len() {
        *focus = panes.len() - 1;
    }
    false
}

/// What to do with a worktree when its pane is closed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WtChoice {
    Keep,
    Remove,
    Cancel,
}

/// The close prompt for a worktree pane: shows what removing it would lose and
/// asks keep (default) / remove / cancel. Remove is refused while the worktree
/// has uncommitted files.
fn close_worktree_prompt(info: &WorktreeInfo) -> Result<WtChoice> {
    let st = worktree::status(&info.path, &info.base);
    let mut error = String::new();
    let choice = loop {
        let state = if st.changed == 0 {
            format!("{}  ·  {} commit(s) not in {} (branch {})", ui::color::green("clean"), st.ahead, info.base, info.branch)
        } else {
            ui::color::red(&format!("{} file(s) changed, not committed", st.changed))
        };
        let lines = vec![
            format!("{} {}", ui::color::orange(ui::glyph::back()), ui::color::bold(&format!("Close the pane in worktree {}", info.name))),
            String::new(),
            format!("   Worktree  {}", ui::color::cyan(&info.path.display().to_string())),
            format!("   State     {state}"),
            String::new(),
            format!("   {}   the folder and branch stay; open it again with Choose path", ui::color::orange_bold("[k/Enter] keep worktree")),
            if st.changed == 0 {
                "   [r] remove worktree   deletes the folder, keeps the branch and its commits".to_string()
            } else {
                ui::color::dim("   [r] remove worktree   unavailable: commit or discard the changes first")
            },
            "   [Esc] cancel".to_string(),
            String::new(),
            if error.is_empty() { String::new() } else { ui::color::red(&format!("   {error}")) },
        ];
        ui::repaint(&lines);
        let key = read_key()?;
        match key.code {
            KeyCode::Esc => break WtChoice::Cancel,
            KeyCode::Enter | KeyCode::Char('k') => break WtChoice::Keep,
            KeyCode::Char('r') if st.changed == 0 => break WtChoice::Remove,
            KeyCode::Char('r') => error = format!("{} file(s) changed — not removing", st.changed),
            _ => {}
        }
    };
    ui::hide_cursor();
    Ok(choice)
}

/// Deletes a worktree after its pane's child was killed. Windows can hold the
/// folder for a moment after a process dies, so retry briefly.
fn remove_worktree_retry(info: &WorktreeInfo) -> Result<()> {
    let mut last = Ok(());
    for _ in 0..15 {
        last = worktree::remove(&info.repo, &info.path);
        if last.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    last
}

/// Result of `close_pane`.
enum Closed {
    Cancelled,
    Done { quit: bool, toast: Option<String> },
}

/// Closes pane `idx`. A pane in a worktree first asks what to do with it; the
/// branch is never deleted. Callers `settle` afterwards.
fn close_pane(panes: &mut Vec<Pane>, focus: &mut usize, idx: usize) -> Result<Closed> {
    let info = panes[idx].meta.worktree.clone();
    let mut remove = false;
    if let Some(info) = &info {
        match close_worktree_prompt(info)? {
            WtChoice::Cancel => return Ok(Closed::Cancelled),
            WtChoice::Remove => remove = true,
            WtChoice::Keep => {}
        }
    }
    let quit = remove_pane(panes, focus, idx);
    let toast = info.map(|i| {
        let elsewhere = workspace::folder_used(&i.path, false);
        if let (true, Some(place)) = (remove, &elsewhere) {
            format!("worktree {} kept: a pane in {place} works there", i.name)
        } else if remove {
            match remove_worktree_retry(&i) {
                Ok(()) => format!("worktree {} removed (branch {} kept)", i.name, i.branch),
                Err(e) => format!("could not remove worktree: {e}"),
            }
        } else {
            format!("worktree {} kept at {}", i.name, i.path.display())
        }
    });
    Ok(Closed::Done { quit, toast })
}

/// State of the pane list while the run loop is going.
struct SideState {
    focus: bool,
    /// Key of the highlighted row (`sidebar::TreeRow::key`).
    cursor: String,
    collapsed: HashSet<String>,
    scroll: usize,
}

/// Keys while the pane list has focus. Returns (message to show, true when
/// the last pane was closed).
fn side_key(code: KeyCode, panes: &mut Vec<Pane>, focus: &mut usize, side: &mut SideState, cols: u16, rows: u16) -> (Option<String>, bool) {
    let tree = sidebar::build_tree(panes, &side.collapsed);
    if tree.is_empty() {
        side.focus = false;
        return (None, false);
    }
    let ci = tree.iter().position(|r| r.key() == side.cursor).unwrap_or(0);
    let cap = shown_cap(cols, rows);
    let mut toast = None;
    let mut quit = false;
    match code {
        KeyCode::Esc | KeyCode::F(2) => side.focus = false,
        KeyCode::Down => {
            if ci + 1 < tree.len() {
                side.cursor = tree[ci + 1].key().to_string();
            }
        }
        KeyCode::Up => {
            if ci > 0 {
                side.cursor = tree[ci - 1].key().to_string();
            }
        }
        KeyCode::Left => match &tree[ci] {
            sidebar::TreeRow::Pane { .. } => {
                if let Some(parent) = tree[..ci].iter().rev().find(|r| !matches!(r, sidebar::TreeRow::Pane { .. })) {
                    side.cursor = parent.key().to_string();
                }
            }
            row => {
                side.collapsed.insert(row.key().to_string());
            }
        },
        KeyCode::Right => {
            if !matches!(tree[ci], sidebar::TreeRow::Pane { .. }) {
                side.collapsed.remove(tree[ci].key());
            }
        }
        KeyCode::Enter => match &tree[ci] {
            sidebar::TreeRow::Pane { idx, .. } => {
                let idx = *idx;
                // Opening a pane shows it; if another pane is full, this one
                // takes over as the full pane.
                let full = sidebar::full_index(panes);
                if panes[idx].meta.mode == Mode::Hidden || full.is_some_and(|f| f != idx) {
                    let mode = if full.is_some() { Mode::Full } else { Mode::Small };
                    toast = sidebar::set_mode(panes, focus, idx, mode, cap);
                }
                if panes[idx].meta.mode != Mode::Hidden {
                    sidebar::focus_pane(panes, focus, idx);
                    side.focus = false;
                }
            }
            row => {
                let key = row.key().to_string();
                if !side.collapsed.remove(&key) {
                    side.collapsed.insert(key);
                }
            }
        },
        KeyCode::Char('f') => {
            if let sidebar::TreeRow::Pane { idx, .. } = &tree[ci] {
                let idx = *idx;
                toast = sidebar::toggle_full(panes, focus, idx, cap);
                if panes[idx].meta.mode != Mode::Hidden {
                    sidebar::focus_pane(panes, focus, idx);
                }
            }
        }
        KeyCode::Char('h') => {
            if let sidebar::TreeRow::Pane { idx, .. } = &tree[ci] {
                toast = sidebar::set_mode(panes, focus, *idx, Mode::Hidden, cap);
            }
        }
        KeyCode::Char('x') => {
            if let sidebar::TreeRow::Pane { idx, .. } = &tree[ci] {
                match close_pane(panes, focus, *idx) {
                    Ok(Closed::Done { quit: q, toast: t }) => {
                        quit = q;
                        toast = t;
                        if !quit {
                            let after = sidebar::build_tree(panes, &side.collapsed);
                            side.cursor = after[ci.min(after.len() - 1)].key().to_string();
                        }
                    }
                    Ok(Closed::Cancelled) => {}
                    Err(e) => toast = Some(format!("close failed: {e}")),
                }
            }
        }
        _ => {}
    }
    if !quit {
        settle(panes, focus, cols, rows);
    }
    (toast, quit)
}

fn pane_label(p: &Pane, number: Option<usize>, width: usize, focused: bool, full: bool, scrolled: usize) -> String {
    let wt = p.meta.worktree.as_ref().map(|w| format!(" wt:{}", w.name)).unwrap_or_default();
    let mut suffix = if full { "  (full)".to_string() } else { String::new() };
    if scrolled > 0 {
        suffix.push_str(&format!("  ↑{scrolled} lines back"));
    }
    let badge = sidebar::badge(&p.meta);
    let badge_w = badge.map_or(0, |(t, _)| t.chars().count() + 1);
    let number = number.filter(|n| *n <= 9).map_or(String::new(), |n| format!("{n}. "));
    let head = format!(" {number}{} · {} · {}", p.meta.title, p.meta.profile, sidebar::project_name(&p.meta.project));
    let mut text = format!("{head}{wt}{suffix}");
    let room = width.saturating_sub(badge_w);
    let truncated = text.chars().count() > room;
    if truncated {
        text = text.chars().take(room.saturating_sub(1)).collect::<String>() + "…";
    }
    let pad = width.saturating_sub(text.chars().count() + badge_w);
    let base_style = |t: &str| if focused { ui::color::orange_bold(t) } else { ui::color::dim(t) };
    // The worktree tag is cyan when the label fits untruncated.
    let styled = if wt.is_empty() || truncated {
        base_style(&text)
    } else {
        format!("{}{}{}", base_style(&head), ui::color::cyan(&wt), base_style(&suffix))
    };
    let tail = badge.map_or(String::new(), |(t, paint)| format!(" {}", paint(t)));
    format!("{styled}{}{tail}", " ".repeat(pad))
}

fn key_hints(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, l)| format!("{} {l}", ui::color::dim(k))).collect::<Vec<_>>().join("   ")
}

/// Builds one full frame (every screen line) plus the cursor escape: header,
/// pane list beside the grid (labels + pane rows), rule and key hints.
/// One pane's rendered rows, remembered between frames. Valid while the pane's
/// generation and cell size are unchanged and no selection is drawn on it.
struct RowCache {
    gen: u64,
    cols: u16,
    rows: Arc<Vec<String>>,
}

impl RowCache {
    fn lookup(cache: &Mutex<Option<RowCache>>, gen: u64, cols: u16, nrows: u16) -> Option<Arc<Vec<String>>> {
        let c = cache.lock().ok()?;
        let rc = c.as_ref()?;
        (rc.gen == gen && rc.cols == cols && rc.rows.len() == nrows as usize).then(|| rc.rows.clone())
    }
    fn store(cache: &Mutex<Option<RowCache>>, gen: u64, cols: u16, rows: Arc<Vec<String>>) {
        if let Ok(mut c) = cache.lock() {
            *c = Some(RowCache { gen, cols, rows });
        }
    }
}

fn compose_frame(panes: &[Pane], focus: usize, cols: u16, rows: u16, side: &mut SideState, toast: Option<&str>, leader: bool, sel: Option<Sel>) -> (Vec<String>, String) {
    let drawn = sidebar::drawn(panes);
    let full = sidebar::full_index(panes).is_some();
    let lay = make_layout(cols, rows, drawn.len().max(1));
    let body_h = rows.saturating_sub(CHROME_ROWS) as usize;
    let side_w = side_width(cols) as usize;
    let n = drawn.len();
    let pc = lay.pane_cols as usize;
    let total_w = lay.gcols * pc + (lay.gcols - 1) * SEP_COLS as usize;
    let blank = " ".repeat(pc);

    let mut main: Vec<String> = Vec::with_capacity(body_h);
    {
        let mut guards: Vec<_> = drawn.iter().map(|&i| panes[i].parser.lock().unwrap()).collect();
        // The selected pane's position in the grid, its history length and how
        // far it is scrolled, to turn view rows into buffer lines.
        let sel_view = sel.and_then(|s| {
            let pos = drawn.iter().position(|&i| i == s.pane)?;
            let off = guards[pos].screen().scrollback();
            Some((s, pos, history_len(&mut guards[pos]), off))
        });
        // Every drawn pane's rows, rendered once per frame — or not at all when
        // the pane has not changed since its last frame (e.g. only another pane
        // is streaming, or only the toast/hints changed). A pane with a mouse
        // selection is always re-rendered: the selection is part of its rows.
        let rendered: Vec<Arc<Vec<String>>> = (0..n)
            .map(|pos| {
                let pane = &panes[drawn[pos]];
                let selected_here = sel_view.is_some_and(|(_, spos, _, _)| spos == pos);
                let gen = pane.gen.load(Ordering::Relaxed);
                if !selected_here {
                    if let Some(hit) = RowCache::lookup(&pane.rows_cache, gen, lay.pane_cols, lay.pane_rows) {
                        return hit;
                    }
                }
                let rows: Vec<String> = (0..lay.pane_rows)
                    .map(|row| render_row(guards[pos].screen(), row, lay.pane_cols, sel_view.and_then(|(s, spos, len, off)| if spos == pos { s.cols_on_row(len - off + row as usize, lay.pane_cols) } else { None })))
                    .collect();
                let rows = Arc::new(rows);
                if !selected_here {
                    RowCache::store(&pane.rows_cache, gen, lay.pane_cols, rows.clone());
                }
                rows
            })
            .collect();
        let numbers = sidebar::numbered(panes);
        for grow in 0..lay.grows {
            let labels: Vec<String> = (0..lay.gcols)
                .map(|gc| {
                    let pos = grow * lay.gcols + gc;
                    if pos < n { pane_label(&panes[drawn[pos]], numbers.iter().position(|&i| i == drawn[pos]).map(|n| n + 1), pc, drawn[pos] == focus, full, guards[pos].screen().scrollback()) } else { blank.clone() }
                })
                .collect();
            main.push(labels.join(SEP));
            for row in 0..lay.pane_rows {
                let cells: Vec<&str> = (0..lay.gcols)
                    .map(|gc| {
                        let pos = grow * lay.gcols + gc;
                        if pos < n { rendered[pos][row as usize].as_str() } else { blank.as_str() }
                    })
                    .collect();
                main.push(cells.join(SEP));
            }
            if grow + 1 < lay.grows {
                main.push(ui::color::gray(&"─".repeat(total_w)));
            }
        }
    }
    main.truncate(body_h);
    while main.len() < body_h {
        main.push(String::new());
    }

    let tree = sidebar::build_tree(panes, &side.collapsed);
    let mut body: Vec<String> = Vec::with_capacity(body_h);
    if side_w > 0 {
        let sl = sidebar::render_sidebar(panes, &tree, &side.collapsed, &side.cursor, &mut side.scroll, side.focus, focus, side_w, body_h);
        for (l, m) in sl.into_iter().zip(main) {
            body.push(format!("{l} {m}"));
        }
    } else if side.focus {
        // Narrow terminal: the list takes over the screen until F2/Esc.
        body = sidebar::render_sidebar(panes, &tree, &side.collapsed, &side.cursor, &mut side.scroll, true, focus, cols as usize, body_h);
    } else {
        body = main;
    }

    let blocked = panes.iter().filter(|p| p.meta.status == Status::Blocked).count();
    let mut head = format!(
        " {}   shown {}/{}   total {}",
        ui::color::orange_bold("umbr panels"),
        sidebar::shown_count(panes),
        shown_cap(cols, rows),
        panes.len()
    );
    // Stays until the limit resets or the pane moves: the toast is brief.
    let mut limited: Vec<&str> = panes.iter().filter(|p| p.meta.limited).map(|p| p.meta.profile.as_str()).collect();
    limited.sort_unstable();
    limited.dedup();
    if !limited.is_empty() {
        // The key is offered only where handing off works.
        let way = if panes.iter().any(|p| p.meta.limited && p.agent.can_hand_off()) { ": Ctrl+\\ o" } else { "" };
        head.push_str(&format!("   {}", ui::color::red(&format!("● {} at limit{way}", limited.join(", ")))));
    }
    if blocked > 0 {
        head.push_str(&format!("   {}", ui::color::red(&format!("● {blocked} blocked"))));
    }
    if let Some(t) = toast {
        let room = (cols as usize).saturating_sub(layout::vis_len(&head) + t.chars().count() + 3);
        head.push_str(&" ".repeat(room.max(1)));
        head.push_str(&ui::color::orange(t));
    }

    let hints = if leader {
        format!(
            "{} {}",
            ui::color::orange_bold("Ctrl+\\ ›"),
            key_hints(&[
                ("l", "list"),
                ("h", "hide"),
                ("f", "full/small"),
                ("n", "new"),
                ("s", "shell"),
                ("x", "close"),
                ("w", "waiting"),
                ("b", "sidebar"),
                ("o", "hand off"),
                ("m", "main screen"),
                ("d", "home"),
                ("1-9", "jump"),
                ("←→↑↓", "move"),
                ("Esc", "cancel"),
            ])
        )
    } else if side.focus {
        key_hints(&[("↑/↓", "move"), ("←/→", "fold"), ("Enter", "open"), ("f", "full/small"), ("h", "to list"), ("x", "close"), ("F2/Esc", "back")])
    } else {
        key_hints(&[
            ("Ctrl+\\", "menu"),
            ("F2", "list"),
            ("F5", "sidebar"),
            ("F6/Alt+N", "switch"),
            ("F7", "add"),
            ("F9", "shell"),
            ("F10", if full { "unfull" } else { "full" }),
            ("F3", "hide"),
            ("F8", "close"),
            ("Ctrl+B", "home"),
            ("Ctrl+Q", "quit"),
        ])
    };

    let mut lines = Vec::with_capacity(rows as usize);
    lines.push(head);
    lines.extend(body);
    lines.push(ui::color::gray(&"─".repeat(cols as usize)));
    lines.push(format!(" {hints}"));

    let cursor = if side.focus { "\x1b[?25l".to_string() } else { cursor_escape(panes, focus, &lay, &drawn) };
    (lines, cursor)
}

/// A mouse selection inside one pane. Rows count lines of the pane's whole
/// buffer (history first, then the screen), not rows of the current view, so
/// the selection stays on its text when the pane scrolls or new output arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sel {
    pane: usize,
    anchor: (usize, u16),
    head: (usize, u16),
}

impl Sel {
    /// (start, end) in reading order.
    fn ordered(&self) -> ((usize, u16), (usize, u16)) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    /// Inclusive column range selected on `row`, for a pane `width` wide.
    fn cols_on_row(&self, row: usize, width: u16) -> Option<(u16, u16)> {
        let (s, e) = self.ordered();
        if row < s.0 || row > e.0 {
            return None;
        }
        let from = if row == s.0 { s.1 } else { 0 };
        let to = if row == e.0 { e.1 } else { width.saturating_sub(1) };
        Some((from, to))
    }
}

/// Lines of history above the screen (how far back the pane can scroll).
fn history_len(p: &mut vt100::Parser) -> usize {
    let cur = p.screen().scrollback();
    p.set_scrollback(usize::MAX);
    let len = p.screen().scrollback();
    p.set_scrollback(cur);
    len
}

/// Buffer line shown at row `view_row` of the pane's current view.
fn abs_row(pane: &Pane, view_row: u16) -> usize {
    match pane.parser.lock() {
        Ok(mut p) => {
            let off = p.screen().scrollback();
            history_len(&mut p) - off + view_row as usize
        }
        Err(_) => view_row as usize,
    }
}

/// The selected text, trailing blanks stripped from each line. Rows outside
/// the current view are brought into view one at a time; the pane's scroll
/// position is put back afterwards.
fn selection_text(pane: &Pane, sel: &Sel) -> String {
    match pane.parser.lock() {
        Ok(mut p) => extract_selection(&mut p, sel),
        Err(_) => String::new(),
    }
}

/// How a selected row ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ends {
    /// A line break.
    Break,
    /// The terminal wrapped the line: it goes on in the next row.
    Wrapped,
    /// The row is full to its last column, so the program may have wrapped
    /// it itself (Claude Code does).
    Full,
}

/// Whether text starts something of its own: a list item, a quote, a heading,
/// a table or box edge. Such a row is never the rest of the row above.
fn starts_block(text: &str) -> bool {
    let t = text.trim_start();
    t.is_empty() || t.starts_with(['-', '*', '•', '>', '#', '|', '│', '┃', '└', '├', '┌', '╭', '╰', '⏺', '●', '❯', '$', '`']) || t.split_once(['.', ')']).is_some_and(|(n, _)| !n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit()))
}

/// The rows' text as one string: a line that wrapped only because the pane is
/// narrow stays one line.
fn join_rows(rows: &[(String, Ends)]) -> String {
    let mut out = String::new();
    for (i, (text, ends)) in rows.iter().enumerate() {
        let next = rows.get(i + 1).map(|(t, _)| t.as_str());
        let joined = match (ends, next) {
            (Ends::Wrapped, Some(_)) => true,
            (Ends::Full, Some(next)) => !starts_block(next),
            _ => false,
        };
        if joined {
            out.push_str(text);
        } else {
            out.push_str(text.trim_end());
            if next.is_some() {
                out.push('\n');
            }
        }
    }
    out.trim_end().to_string()
}

fn extract_selection(p: &mut vt100::Parser, sel: &Sel) -> String {
    let ((sr, sc), (er, ec)) = sel.ordered();
    let keep = p.screen().scrollback();
    let len = history_len(p);
    let (rows, cols) = p.screen().size();
    let mut lines = Vec::new();
    for a in sr..=er {
        let top = len - p.screen().scrollback();
        if a < top || a >= top + rows as usize {
            p.set_scrollback(len.saturating_sub(a));
        }
        let top = len - p.screen().scrollback();
        let c0 = if a == sr { sc } else { 0 };
        let c1 = if a == er { ec } else { cols.saturating_sub(1) };
        let text = p.screen().rows(c0, c1.saturating_sub(c0) + 1).nth(a - top).unwrap_or_default();
        // Only a row selected to its end can go on in the next.
        let reaches_end = c1 + 1 >= cols && a != er;
        let ends = if !reaches_end {
            Ends::Break
        } else if p.screen().row_wrapped((a - top) as u16) {
            Ends::Wrapped
        } else if text.trim_end().chars().count() + 1 >= cols as usize {
            Ends::Full
        } else {
            Ends::Break
        };
        lines.push((text, ends));
    }
    p.set_scrollback(keep);
    join_rows(&lines)
}

/// Which drawn pane covers terminal cell (`col`, `row`), both 0-based, with the
/// row and column inside that pane (`None` row = its label or rule row).
/// Mirrors the geometry `compose_frame` draws: a header row, then per grid row
/// a label row, `pane_rows` pane rows and a rule row; panes are `SEP_COLS` apart.
fn pane_cell(lay: &Layout, drawn: &[usize], col: u16, row: u16) -> Option<(usize, Option<u16>, u16)> {
    let x = col.checked_sub(lay.main_x)?;
    let cell_w = lay.pane_cols + SEP_COLS;
    let gc = (x / cell_w) as usize;
    if gc >= lay.gcols || x % cell_w >= lay.pane_cols {
        return None;
    }
    let y = row.checked_sub(1)?;
    let cell_h = lay.pane_rows + 2;
    let gr = (y / cell_h) as usize;
    if gr >= lay.grows {
        return None;
    }
    let inner = y % cell_h;
    let in_pane = if inner >= 1 && inner <= lay.pane_rows { Some(inner - 1) } else { None };
    drawn.get(gr * lay.gcols + gc).map(|&i| (i, in_pane, x % cell_w))
}

#[cfg(test)]
fn pane_at(lay: &Layout, drawn: &[usize], col: u16, row: u16) -> Option<usize> {
    pane_cell(lay, drawn, col, row).map(|c| c.0)
}

/// Terminal (column, row) of the pane's top-left content cell.
fn pane_origin(lay: &Layout, drawn: &[usize], idx: usize) -> Option<(u16, u16)> {
    let pos = drawn.iter().position(|&i| i == idx)?;
    let (gr, gc) = ((pos / lay.gcols) as u16, (pos % lay.gcols) as u16);
    Some((lay.main_x + gc * (lay.pane_cols + SEP_COLS), 2 + gr * (lay.pane_rows + 2)))
}

/// Mouse-wheel step, in lines.
const WHEEL_LINES: usize = 3;

/// How far to scroll a pane whose text is being selected, for a pointer on
/// terminal row `py` and a pane whose rows start at `top` and number `rows`:
/// lines back (positive) when it is on or above the first row, forward
/// (negative) on or below the last, more the farther out it is; 0 inside.
fn edge_scroll(py: u16, top: u16, rows: u16) -> isize {
    let last = top + rows.saturating_sub(1);
    if py <= top {
        (top - py) as isize + 1
    } else if py >= last {
        -(((py - last) as isize + 1).min(MAX_AUTOSCROLL))
    } else {
        0
    }
    .clamp(-MAX_AUTOSCROLL, MAX_AUTOSCROLL)
}

/// Where the selection's moving end is for a pointer at terminal cell
/// `pointer`, in a pane whose top left cell is `origin` and that is
/// `rows` x `cols`: its buffer row (`abs_row` turns a row of the view into
/// one) and column. A pointer outside the pane counts as at its nearest edge.
fn selection_head(pointer: (u16, u16), origin: (u16, u16), rows: u16, cols: u16, abs_row: impl Fn(u16) -> usize) -> (usize, u16) {
    let c = pointer.0.saturating_sub(origin.0).min(cols.saturating_sub(1));
    let r = pointer.1.saturating_sub(origin.1).min(rows.saturating_sub(1));
    (abs_row(r), c)
}

/// Most lines one auto-scroll step moves.
const MAX_AUTOSCROLL: isize = 5;

/// Pause between auto-scroll steps while a selection is dragged past the
/// pane's top or bottom edge.
const AUTOSCROLL_EVERY: Duration = Duration::from_millis(50);

/// The mouse button codes used in reports.
const BUTTON_LEFT: u16 = 0;
const WHEEL_UP: u16 = 64;
const WHEEL_DOWN: u16 = 65;

/// A press (or release) of `button` at pane cell (`col`, `row`), 0-based, as
/// the program in the pane asked to be told about the mouse; None when it did
/// not ask, or asked for presses only and this is a release.
fn mouse_report(mode: MouseProtocolMode, encoding: MouseProtocolEncoding, button: u16, pressed: bool, col: u16, row: u16) -> Option<Vec<u8>> {
    if mode == MouseProtocolMode::None || (mode == MouseProtocolMode::Press && !pressed) {
        return None;
    }
    let (x, y) = (col.saturating_add(1), row.saturating_add(1));
    // Only the SGR form says which button was released; the older ones send 3.
    let legacy = if pressed { button } else { 3 };
    Some(match encoding {
        MouseProtocolEncoding::Sgr => format!("\x1b[<{button};{x};{y}{}", if pressed { 'M' } else { 'm' }).into_bytes(),
        // The older forms send each value as one character, offset by 32.
        MouseProtocolEncoding::Default => {
            let byte = |v: u16| v.saturating_add(32).min(255) as u8;
            vec![0x1b, b'[', b'M', byte(legacy), byte(x), byte(y)]
        }
        MouseProtocolEncoding::Utf8 => {
            let ch = |v: u16| char::from_u32(u32::from(v) + 32).unwrap_or(' ');
            format!("\x1b[M{}{}{}", ch(legacy), ch(x), ch(y)).into_bytes()
        }
    })
}

/// One wheel notch, or None when the program did not ask for the mouse.
fn wheel_report(mode: MouseProtocolMode, encoding: MouseProtocolEncoding, up: bool, col: u16, row: u16) -> Option<Vec<u8>> {
    mouse_report(mode, encoding, if up { WHEEL_UP } else { WHEEL_DOWN }, true, col, row)
}

/// A left click: the press and, where the program wants it, the release.
fn click_report(mode: MouseProtocolMode, encoding: MouseProtocolEncoding, col: u16, row: u16) -> Option<Vec<u8>> {
    let mut bytes = mouse_report(mode, encoding, BUTTON_LEFT, true, col, row)?;
    bytes.extend(mouse_report(mode, encoding, BUTTON_LEFT, false, col, row).unwrap_or_default());
    Some(bytes)
}

/// Passes a click at cell (`col`, `row`) to `pane`'s program if it takes the
/// mouse. Not while scrolled back: what is on screen is not what it drew last.
fn click_pane(pane: &Pane, col: u16, row: u16) {
    let report = pane.parser.lock().ok().and_then(|p| {
        let screen = p.screen();
        (screen.scrollback() == 0).then(|| click_report(screen.mouse_protocol_mode(), screen.mouse_protocol_encoding(), col, row)).flatten()
    });
    // Written directly, like the wheel: it is not typing.
    if let (Some(bytes), Ok(mut w)) = (report, pane.writer.lock()) {
        let _ = w.write_all(&bytes);
        let _ = w.flush();
    }
}

/// The wheel over `pane` at cell (`col`, `row`). A program that takes the mouse
/// (fullscreen Claude Code) keeps its own history and scrolls it itself, so it
/// gets the event; otherwise the pane's history scrolls.
fn wheel_pane(pane: &Pane, up: bool, col: u16, row: u16) {
    let report = pane.parser.lock().ok().and_then(|p| {
        let screen = p.screen();
        wheel_report(screen.mouse_protocol_mode(), screen.mouse_protocol_encoding(), up, col, row)
    });
    match report {
        // Written directly: it is not typing, so none of `send_to_pane`'s
        // handling applies.
        Some(bytes) => {
            if let Ok(mut w) = pane.writer.lock() {
                let _ = w.write_all(&bytes);
                let _ = w.flush();
            }
        }
        None => scroll_pane(pane, if up { WHEEL_LINES as isize } else { -(WHEEL_LINES as isize) }),
    }
}

/// Scrolls `pane`'s history by `delta` lines (positive = back in time), clamped
/// to what the vt100 buffer holds.
fn scroll_pane(pane: &Pane, delta: isize) {
    if let Ok(mut p) = pane.parser.lock() {
        let cur = p.screen().scrollback();
        let next = if delta >= 0 { cur.saturating_add(delta as usize) } else { cur.saturating_sub(delta.unsigned_abs()) };
        p.set_scrollback(next);
        pane.gen.fetch_add(1, Ordering::Relaxed);
        pane.dirty.store(true, Ordering::Relaxed);
    }
}

/// Places the real terminal cursor at the focused pane's own cursor (so
/// typing shows a caret where Claude expects one), or hides it if that pane
/// has the cursor hidden. The pane at drawn position `pos` sits in grid cell
/// (pos / gcols, pos % gcols): column `main_x + gc*(pane_cols+SEP_COLS)`, and
/// below the header line, each grid row is a label line, `pane_rows` content
/// lines and a rule (all 1-based for the CUP escape).
/// Builds the cursor-positioning escape sequence without writing it — the
/// caller folds it into the same single write+flush as the frame's content
/// (see the comment on `ui::repaint_body` for why that matters: separate
/// flushed writes for hide/content/reposition is what produced a fast
/// blink instead of one clean cursor move per frame).
fn cursor_escape(panes: &[Pane], focus: usize, lay: &Layout, drawn: &[usize]) -> String {
    let Some(pos) = drawn.iter().position(|&i| i == focus) else { return "\x1b[?25l".to_string() };
    let (gr, gc) = ((pos / lay.gcols) as u16, (pos % lay.gcols) as u16);
    let Ok(p) = panes[focus].parser.lock() else { return String::new() };
    let screen = p.screen();
    if screen.hide_cursor() || screen.scrollback() > 0 {
        "\x1b[?25l".to_string()
    } else {
        // Clamped defensively: a resize mid-frame can have this pane's vt100
        // buffer resized to pane_rows/pane_cols while cursor_position() still
        // briefly reports the pre-resize spot (or vice versa, if a caller
        // ever passes stale geometry). An unclamped value here computes a
        // CUP escape that lands outside this pane's cell entirely — into
        // another pane, the chrome lines, or off-screen — which is what
        // "cursor error" was.
        let (cr, cc) = screen.cursor_position();
        let cr = cr.min(lay.pane_rows.saturating_sub(1));
        let cc = cc.min(lay.pane_cols.saturating_sub(1));
        let term_row = gr * (lay.pane_rows + 2) + cr + 3;
        let term_col = lay.main_x + gc * (lay.pane_cols + SEP_COLS) + cc + 1;
        format!("\x1b[{term_row};{term_col}H\x1b[?25h")
    }
}

/// The command that, typed on its own line into a focused pane and followed
/// by Enter, opens a shell pane — the same as pressing F9. cockpit can't see
/// text once it's inside Claude, so it watches the keystrokes it forwards.
const SHELL_CMD: &str = "/shell";

/// How long a message (an eviction, a refused action) stays in the header.
const TOAST_TTL: Duration = Duration::from_millis(2500);

/// Everything a pane-manager command can do, whether it came from an F-key or
/// from the leader key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    List,
    Hide,
    Full,
    Add,
    Shell,
    Close,
    Waiting,
    Sidebar,
    Next,
    Prev,
    Jump(usize),
    Move(Dir),
    /// Back to the cockpit with the panes left running.
    Detach,
    /// The main screen as a pane.
    Home,
    /// Move the focused pane's session to another account.
    HandOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Leader key: `Ctrl+\`. Claude doesn't use it, and it never reaches the pane
/// (press it twice to send a literal one). After it, one more key picks the
/// command (tmux-style), so everything is reachable without F-keys.
fn is_leader(code: KeyCode, ctrl: bool) -> bool {
    ctrl && code == KeyCode::Char('\\')
}

/// The command a key means right after the leader key.
fn leader_action(code: KeyCode) -> Option<Act> {
    match code {
        KeyCode::Char(c) => match c.to_ascii_lowercase() {
            'l' => Some(Act::List),
            'h' => Some(Act::Hide),
            'f' => Some(Act::Full),
            'n' => Some(Act::Add),
            's' => Some(Act::Shell),
            'x' => Some(Act::Close),
            'w' => Some(Act::Waiting),
            'b' => Some(Act::Sidebar),
            'd' => Some(Act::Detach),
            'm' => Some(Act::Home),
            'o' => Some(Act::HandOff),
            d @ '1'..='9' => Some(Act::Jump(d as usize - '0' as usize)),
            _ => None,
        },
        KeyCode::Left => Some(Act::Move(Dir::Left)),
        KeyCode::Right => Some(Act::Move(Dir::Right)),
        KeyCode::Up => Some(Act::Move(Dir::Up)),
        KeyCode::Down => Some(Act::Move(Dir::Down)),
        _ => None,
    }
}

/// The command an F-key means.
fn fkey_action(code: KeyCode, shift: bool) -> Option<Act> {
    match code {
        KeyCode::F(2) => Some(Act::List),
        KeyCode::F(3) => Some(Act::Hide),
        KeyCode::F(4) => Some(Act::Waiting),
        KeyCode::F(5) => Some(Act::Sidebar),
        KeyCode::F(6) => Some(if shift { Act::Prev } else { Act::Next }),
        KeyCode::F(7) => Some(Act::Add),
        KeyCode::F(8) => Some(Act::Close),
        KeyCode::F(9) => Some(Act::Shell),
        KeyCode::F(10) => Some(Act::Full),
        _ => None,
    }
}

/// Mutable state of the run loop that commands touch.
struct Ctl {
    /// What the user has typed into the focused pane since the last line
    /// break, so a lone "/shell"+Enter can be recognised. Reset whenever focus
    /// moves or a non-text key is pressed.
    typed: String,
    side: SideState,
    toast: Option<(String, std::time::Instant)>,
    /// Set when something other than pane output changed what's on screen.
    force: bool,
    /// Last frame's lines, so only changed rows are rewritten. Cleared
    /// whenever something else drew over the screen (picker, prompt) or the
    /// layout changed, which forces one full repaint.
    prev: Vec<String>,
    /// The leader key was pressed; the next key picks a command.
    leader: bool,
    /// Whether the terminal window has focus (focus reports); assumed true
    /// until the terminal says otherwise.
    window_focused: bool,
    /// The mouse selection being made or just copied.
    sel: Option<Sel>,
    /// The left button is held down and extending `sel`.
    dragging: bool,
    /// The press landed in the pane that already had focus, so a release
    /// without a drag is a click for its program.
    click: bool,
    /// Last pointer position while dragging, to keep scrolling when it rests
    /// outside the pane.
    pointer: (u16, u16),
    /// Events already read while looking for a paste, still to be handled.
    pending: VecDeque<Event>,
    /// When the panes' usage limits were last checked.
    limits_checked: Option<std::time::Instant>,
    last_autoscroll: std::time::Instant,
}

impl Ctl {
    fn say(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), std::time::Instant::now()));
    }
}

/// Runs one command. Returns true when the last pane was closed (the caller
/// then exits the split).
fn act(a: Act, ctl: &mut Ctl, panes: &mut Vec<Pane>, focus: &mut usize, profiles: &[Profile], cwd: &std::path::Path) -> Result<bool> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let cap = shown_cap(cols, rows);
    ctl.typed.clear();
    ctl.force = true;
    // Moving focus keeps the same cells on screen; everything else can change
    // the layout (or drew a picker over it), so repaint in full.
    if !matches!(a, Act::List | Act::Next | Act::Prev | Act::Jump(_) | Act::Move(_)) {
        ctl.prev.clear();
    }
    match a {
        // Leaving the split is the run loop's job, which sees this key first.
        Act::Detach => {}
        Act::HandOff => {
            if let (Some(t), _) = hand_off_pane(panes, *focus, profiles)? {
                ctl.say(t);
            }
            ui::hide_cursor(); // the pickers show it again
            settle(panes, focus, cols, rows);
            // The new account's marks, without waiting for the next check.
            ctl.limits_checked = None;
        }
        Act::Home => match add_home_pane(panes, focus, cwd) {
            Ok(Some(t)) => ctl.say(t),
            Ok(None) => {}
            Err(e) => ctl.say(format!("main screen: {e}")),
        },
        Act::List => {
            ctl.side.focus = !ctl.side.focus;
            if ctl.side.focus {
                ctl.side.cursor = sidebar::pane_key(panes[*focus].meta.id);
            }
        }
        Act::Sidebar => {
            let hidden = !SIDEBAR_HIDDEN.load(Ordering::Relaxed);
            SIDEBAR_HIDDEN.store(hidden, Ordering::Relaxed);
            settle(panes, focus, cols, rows);
            ctl.say(if hidden { "pane list hidden — open it with F2 or Ctrl+\\ l" } else { "pane list shown" });
        }
        Act::Hide => {
            let f = *focus;
            if let Some(t) = sidebar::set_mode(panes, focus, f, Mode::Hidden, cap) {
                ctl.say(t);
            }
            settle(panes, focus, cols, rows);
        }
        Act::Full => {
            let f = *focus;
            if let Some(t) = sidebar::toggle_full(panes, focus, f, cap) {
                ctl.say(t);
            }
            sidebar::focus_pane(panes, focus, f);
            settle(panes, focus, cols, rows);
        }
        Act::Add => {
            if let Some(t) = add_pane(panes, focus, profiles, cwd)? {
                ctl.say(t);
            }
        }
        Act::Shell => {
            if let Some(t) = add_shell_pane(panes, focus, cwd)? {
                ctl.say(t);
            }
        }
        Act::Close => {
            let f = *focus;
            match close_pane(panes, focus, f)? {
                Closed::Cancelled => {}
                Closed::Done { quit: true, .. } => return Ok(true),
                Closed::Done { toast, .. } => {
                    if let Some(t) = toast {
                        ctl.say(t);
                    }
                    settle(panes, focus, cols, rows);
                }
            }
        }
        Act::Waiting => {
            // Jumps to the next pane that is blocked or done — nothing reports
            // that yet, so for now it just says so.
            let waiting: Vec<usize> = (0..panes.len()).filter(|&i| i != *focus && matches!(panes[i].meta.status, Status::Blocked | Status::Done)).collect();
            match waiting.iter().copied().min_by_key(|&i| (panes[i].meta.status != Status::Blocked, panes[i].meta.last_focus)) {
                Some(i) => {
                    let mode = if sidebar::full_index(panes).is_some() { Mode::Full } else { Mode::Small };
                    if panes[i].meta.mode == Mode::Hidden || mode == Mode::Full {
                        if let Some(t) = sidebar::set_mode(panes, focus, i, mode, cap) {
                            ctl.say(t);
                        }
                    }
                    sidebar::focus_pane(panes, focus, i);
                    settle(panes, focus, cols, rows);
                }
                None => ctl.say("no pane is waiting"),
            }
        }
        Act::Next | Act::Prev | Act::Jump(_) | Act::Move(_) => {
            if sidebar::full_index(panes).is_some() {
                // Only the full pane is drawn: a number brings another one up.
                match a {
                    Act::Jump(k) => {
                        if let Some(&t) = sidebar::numbered(panes).get(k.wrapping_sub(1)) {
                            sidebar::set_mode(panes, focus, t, Mode::Full, cap);
                            sidebar::focus_pane(panes, focus, t);
                        }
                    }
                    _ => ctl.say("a pane is full — use the list (F2) or a number to switch"),
                }
            } else {
                let drawn = sidebar::drawn(panes);
                let n = drawn.len();
                if let Some(pos) = drawn.iter().position(|&i| i == *focus) {
                    let gcols = make_layout(cols, rows, n.max(1)).gcols;
                    let target = match a {
                        Act::Next | Act::Move(Dir::Right) => Some((pos + 1) % n),
                        Act::Prev | Act::Move(Dir::Left) => Some((pos + n - 1) % n),
                        Act::Move(Dir::Down) => (pos + gcols < n).then_some(pos + gcols),
                        Act::Move(Dir::Up) => pos.checked_sub(gcols),
                        Act::Jump(k) => (k >= 1 && k <= n).then_some(k - 1),
                        _ => None,
                    };
                    if let Some(t) = target {
                        sidebar::focus_pane(panes, focus, drawn[t]);
                    }
                }
            }
        }
    }
    mark_all(panes);
    Ok(false)
}

/// Asks the terminal for focus-in/out reports while the split runs, so a
/// pane the user is looking at does not raise a notification only while the
/// window is actually in front.
fn run_loop(panes: &mut Vec<Pane>, focus: &mut usize, profiles: &[Profile], cwd: &std::path::Path, keeper: &mut Keeper, toast: Option<String>) -> Result<LoopExit> {
    focus_reports(true);
    // Without mouse capture the terminal turns the wheel into Up/Down keys (in
    // the alternate screen), which scrolled through Claude's input history.
    let _ = crossterm::execute!(std::io::stdout(), EnableMouseCapture);
    let result = run_loop_inner(panes, focus, profiles, cwd, keeper, toast);
    // Before the caller kills anything: what is open now is what comes back.
    keeper.save(panes, *focus);
    let _ = crossterm::execute!(std::io::stdout(), DisableMouseCapture);
    focus_reports(false);
    result
}

fn focus_reports(on: bool) {
    let mut out = std::io::stdout();
    let _ = out.write_all(if on { b"\x1b[?1004h" } else { b"\x1b[?1004l" });
    let _ = out.flush();
}

fn run_loop_inner(panes: &mut Vec<Pane>, focus: &mut usize, profiles: &[Profile], cwd: &std::path::Path, keeper: &mut Keeper, toast: Option<String>) -> Result<LoopExit> {
    let mut ctl = Ctl {
        typed: String::new(),
        side: SideState { focus: false, cursor: String::new(), collapsed: HashSet::new(), scroll: 0 },
        toast: None,
        force: true,
        prev: Vec::new(),
        leader: false,
        window_focused: true,
        sel: None,
        dragging: false,
        click: false,
        pointer: (0, 0),
        pending: VecDeque::new(),
        limits_checked: None,
        last_autoscroll: std::time::Instant::now(),
    };
    if let Some(t) = toast {
        ctl.say(t);
    }
    loop {
        keeper.tick(panes, *focus);
        // Send the post-resize Ctrl+L to any Claude pane whose resize has
        // settled (see `RESIZE_NUDGE`).
        let now = std::time::Instant::now();
        for pane in panes.iter() {
            let due = pane.nudge_at.lock().map(|mut t| if t.is_some_and(|at| now >= at) { t.take().is_some() } else { false }).unwrap_or(false);
            if due {
                if let Ok(mut w) = pane.writer.lock() {
                    let _ = w.write_all(&[0x0c]);
                    let _ = w.flush();
                }
            }
        }
        if ctl.limits_checked.map_or(true, |at| now.duration_since(at) >= QUOTA_EVERY) {
            ctl.limits_checked = Some(now);
            let (reached, changed) = check_limits(panes, &mut keeper.told);
            ctl.force |= changed;
            for account in reached {
                let way = if agent::of(&account).can_hand_off() { ": Ctrl+\\ o to hand off" } else { "" };
                let message = format!("{account} hit its limit{way}");
                notify::send(settings::notify_mode(), notify::Kind::NeedsInput, &message);
                ctl.say(message);
                ctl.force = true;
            }
        }
        if let Some(message) = serve_home_pane(panes, focus, cwd) {
            if let Some(message) = message {
                ctl.say(message);
            }
            ctl.typed.clear();
            ctl.sel = None;
            ctl.prev.clear();
            ctl.force = true;
        }
        if ctl.toast.as_ref().is_some_and(|(_, at)| at.elapsed() > TOAST_TTL) {
            ctl.toast = None;
            ctl.force = true;
        }
        for (i, p) in panes.iter_mut().enumerate() {
            let (report, subagents) = match p.reported.lock() {
                Ok(mut r) => (r.status.clone(), r.take_finished()),
                Err(_) => (None, Vec::new()),
            };
            let st = report.as_ref().map(|r| r.status).unwrap_or(Status::Unknown);
            let watching = i == *focus && p.meta.mode != Mode::Hidden && ctl.window_focused;
            let project = sidebar::project_name(&p.meta.project);
            if st != p.meta.status {
                let prev = std::mem::replace(&mut p.meta.status, st);
                ctl.force = true;
                if let Some(kind) = notify::decide(prev, st, watching, p.notified_at, now) {
                    p.notified_at = Some(now);
                    let (block_kind, msg) = report.as_ref().map(|r| (r.kind.as_deref(), r.msg.as_deref())).unwrap_or((None, None));
                    notify::send(settings::notify_mode(), kind, &notify::message(&p.meta.title, &project, kind, block_kind, msg));
                }
            }
            // One notification for a burst of sub-agents, naming the last.
            if let Some(title) = subagents.last() {
                if let Some(kind) = notify::decide_subagent(watching, p.sub_notified_at, now) {
                    p.sub_notified_at = Some(now);
                    notify::send(settings::notify_mode(), kind, &notify::message(&p.meta.title, &project, kind, None, Some(title)));
                }
            }
        }
        // Swap every dirty flag (not short-circuiting) so one repaint clears
        // all of them and picks up every pane that changed this tick.
        let dirty = panes.iter().fold(false, |acc, p| acc | p.dirty.swap(false, Ordering::Relaxed)) | std::mem::take(&mut ctl.force);
        if dirty {
            let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
            // One write+flush for hide+content+reposition+show together —
            // hiding the cursor before the content overwrite (so the
            // redraw can't drag a visible cursor across it) used to be a
            // separate flushed write from the content and from the
            // reposition/show after it; three flushes a frame was enough
            // gap between "cursor off" and "back on" to look like a fast
            // blink instead of one clean frame.
            let toast = ctl.toast.as_ref().map(|(m, _)| m.clone());
            let (lines, cursor) = compose_frame(panes, *focus, cols, rows, &mut ctl.side, toast.as_deref(), ctl.leader, ctl.sel);
            let body = ui::repaint_diff(&ctl.prev, &lines);
            ctl.prev = lines;
            let frame = format!("\x1b[?25l{body}{cursor}");
            let mut out = std::io::stdout();
            let _ = out.write_all(frame.as_bytes());
            let _ = out.flush();
        }

        // Holding the button above or below the pane keeps scrolling it and
        // extending the selection, even without mouse movement.
        if ctl.dragging && ctl.last_autoscroll.elapsed() >= AUTOSCROLL_EVERY {
            if let Some(sel) = ctl.sel.as_mut() {
                let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
                let drawn = sidebar::drawn(panes);
                let lay = make_layout(cols, rows, drawn.len().max(1));
                if let Some((c0, r0)) = pane_origin(&lay, &drawn, sel.pane) {
                    let (px, py) = ctl.pointer;
                    let dir = edge_scroll(py, r0, lay.pane_rows);
                    // Not before the pointer has moved: a press on an edge row is not a drag.
                    if dir != 0 && sel.anchor != sel.head {
                        scroll_pane(&panes[sel.pane], dir);
                        let edge = if dir > 0 { 0 } else { lay.pane_rows.saturating_sub(1) };
                        let c = px.saturating_sub(c0).min(lay.pane_cols.saturating_sub(1));
                        sel.head = (abs_row(&panes[sel.pane], edge), c);
                        ctl.last_autoscroll = std::time::Instant::now();
                        ctl.force = true;
                    }
                }
            }
        }

        if !ctl.pending.is_empty() || event::poll(Duration::from_millis(30))? {
            // Pasted text arrives as a run of keys (Windows sends no paste
            // event), so look for one before treating a key as typed.
            let next = match ctl.pending.pop_front() {
                Some(queued) => Some(queued),
                None => {
                    let first = event::read()?;
                    let typing = matches!(&first, Event::Key(k) if k.kind != KeyEventKind::Release) && !ctl.side.focus && !ctl.leader;
                    if !typing {
                        Some(first)
                    } else {
                        let (events, paste) = read_burst(first)?;
                        let mut events = VecDeque::from(events);
                        match paste {
                            Some(text) => {
                                // What ended the paste is still to be handled.
                                let used = text.chars().count();
                                ctl.pending = events.split_off(used.min(events.len()));
                                let pane = &panes[*focus];
                                let bracketed = pane.parser.lock().is_ok_and(|p| p.screen().bracketed_paste());
                                send_to_pane(pane, &paste_bytes(&text, bracketed));
                                ctl.typed.clear();
                                ctl.sel = None;
                                ctl.force = true;
                                None
                            }
                            None => {
                                let first = events.pop_front();
                                ctl.pending = events;
                                first
                            }
                        }
                    }
                }
            };
            // A paste was dealt with above; an empty one matches nothing.
            match next.unwrap_or_else(|| Event::Paste(String::new())) {
                Event::Key(k) if matches!(k.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                    if ctl.sel.take().is_some() {
                        ctl.force = true;
                    }
                    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                    let alt = k.modifiers.contains(KeyModifiers::ALT);
                    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
                    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
                    if ctrl && k.code == KeyCode::Char('q') {
                        return Ok(LoopExit::Quit);
                    }
                    // Ctrl+B detaches back to the cockpit with every pane left
                    // running (its reader thread keeps draining output); the
                    // cockpit can resume it, also with Ctrl+B.
                    if ctrl && k.code == KeyCode::Char('b') {
                        return Ok(LoopExit::Detach);
                    }
                    // The key after the leader picks a command; pressing the
                    // leader twice sends a literal one to the pane.
                    if ctl.leader {
                        ctl.leader = false;
                        ctl.force = true;
                        if is_leader(k.code, ctrl) {
                            if !ctl.side.focus {
                                send_to_pane(&panes[*focus], &[0x1c]);
                            }
                        } else if k.code != KeyCode::Esc {
                            match leader_action(k.code) {
                                Some(Act::Detach) => return Ok(LoopExit::Detach),
                                Some(a) => {
                                    if act(a, &mut ctl, panes, focus, profiles, cwd)? {
                                        return Ok(LoopExit::Quit);
                                    }
                                }
                                None => ctl.say("unknown leader key — Esc cancels"),
                            }
                        }
                        continue;
                    }
                    if is_leader(k.code, ctrl) {
                        ctl.leader = true;
                        ctl.force = true;
                        continue;
                    }
                    // F2 moves keyboard focus between the grid and the pane
                    // list, F5 hides or shows the list box. (Tab/BackTab can't
                    // be used: they belong to the focused pane — Claude uses
                    // Shift+Tab itself.)
                    // Alt+1..9 goes straight to that numbered pane.
                    if alt && !ctrl {
                        if let KeyCode::Char(d @ '1'..='9') = k.code {
                            if act(Act::Jump(d as usize - '0' as usize), &mut ctl, panes, focus, profiles, cwd)? {
                                return Ok(LoopExit::Quit);
                            }
                            continue;
                        }
                    }
                    let fa = fkey_action(k.code, shift);
                    if ctl.side.focus {
                        if matches!(fa, Some(Act::List | Act::Sidebar)) {
                            if act(fa.unwrap(), &mut ctl, panes, focus, profiles, cwd)? {
                                return Ok(LoopExit::Quit);
                            }
                            continue;
                        }
                        let (t, quit) = side_key(k.code, panes, focus, &mut ctl.side, cols, rows);
                        if let Some(t) = t {
                            ctl.say(t);
                        }
                        if quit {
                            return Ok(LoopExit::Quit);
                        }
                        ctl.prev.clear();
                        ctl.force = true;
                        continue;
                    }
                    if let Some(a) = fa {
                        if act(a, &mut ctl, panes, focus, profiles, cwd)? {
                            return Ok(LoopExit::Quit);
                        }
                        continue;
                    }
                    // Typing "/shell" + Enter also opens a shell as a new pane
                    // without leaving the running Claude session(s).
                    if k.code == KeyCode::Enter && !ctrl && !alt && ctl.typed == SHELL_CMD {
                        // The "/shell" chars were already echoed into the
                        // pane as they were typed; erase them and swallow
                        // this Enter so Claude is left with a clean prompt.
                        if let Ok(mut w) = panes[*focus].writer.lock() {
                            let _ = w.write_all(&vec![0x7f; SHELL_CMD.chars().count()]);
                            let _ = w.flush();
                        }
                        if act(Act::Shell, &mut ctl, panes, focus, profiles, cwd)? {
                            return Ok(LoopExit::Quit);
                        }
                        continue;
                    }
                    // Track the current line so the "/shell" command above can
                    // be recognised. Live-forward keystrokes as usual.
                    match k.code {
                        KeyCode::Char(c) if !ctrl && !alt => ctl.typed.push(c),
                        KeyCode::Backspace if !ctrl && !alt => {
                            ctl.typed.pop();
                        }
                        KeyCode::Enter if !ctrl && !alt => ctl.typed.clear(),
                        _ => ctl.typed.clear(),
                    }
                    if let Some(bytes) = key_bytes(k.code, ctrl, alt, shift) {
                        send_to_pane(&panes[*focus], &bytes);
                    }
                }
                Event::Resize(mut cols, mut rows) => {
                    // A mouse-wheel/Ctrl+scroll *font* zoom (unrelated to
                    // pane zoom above — same word, different feature) fires
                    // a burst of Resize events in quick succession, one per
                    // intermediate size — reflow-ing on every single one
                    // means every pane's real PTY and vt100 buffer get
                    // resized many times a second, and Claude's own TUI
                    // (inside that inner PTY) racing to repaint for each
                    // intermediate size is what made it feel broken. Drain
                    // whatever's already queued and reflow once, at the
                    // final size only.
                    while event::poll(Duration::ZERO)? {
                        match event::read()? {
                            Event::Resize(c, r) => {
                                cols = c;
                                rows = r;
                            }
                            // crossterm has no "peek" — a keystroke that
                            // lands mid-burst is already consumed by the
                            // read() above, so forward it here instead of
                            // dropping it (unlikely to happen — scrolling
                            // to zoom and typing at the same time — but
                            // free to handle).
                            Event::Key(k) if matches!(k.kind, KeyEventKind::Press | KeyEventKind::Repeat) && !ctl.side.focus && !ctl.leader => {
                                if let Some(bytes) = key_bytes(k.code, k.modifiers.contains(KeyModifiers::CONTROL), k.modifiers.contains(KeyModifiers::ALT), k.modifiers.contains(KeyModifiers::SHIFT)) {
                                    send_to_pane(&panes[*focus], &bytes);
                                }
                            }
                            _ => {}
                        }
                    }
                    ctl.prev.clear();
                    settle(panes, focus, cols, rows);
                    ctl.force = true;
                }
                Event::Mouse(m) if !ctl.side.focus => {
                    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
                    let drawn = sidebar::drawn(panes);
                    let lay = make_layout(cols, rows, drawn.len().max(1));
                    match m.kind {
                        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                            // The pane under the pointer, else the focused one; off
                            // a pane's text (a label, the list) its top left cell.
                            let (mut target, mut row, mut col) = match pane_cell(&lay, &drawn, m.column, m.row) {
                                Some((idx, row, col)) => (idx, row.unwrap_or(0), col),
                                None => (*focus, 0, 0),
                            };
                            // While text is being selected the wheel scrolls
                            // that pane, wherever the pointer is.
                            let selecting = ctl.sel.map(|s| s.pane).filter(|_| ctl.dragging);
                            if let Some(pane) = selecting {
                                target = pane;
                                (row, col) = (0, 0);
                                ctl.pointer = (m.column, m.row);
                            }
                            wheel_pane(&panes[target], m.kind == MouseEventKind::ScrollUp, col, row);
                            // The selection goes on to where the pointer is now.
                            if let (Some(pane), Some(sel), Some(origin)) = (selecting, ctl.sel.as_mut(), selecting.and_then(|p| pane_origin(&lay, &drawn, p))) {
                                sel.head = selection_head((m.column, m.row), origin, lay.pane_rows, lay.pane_cols, |r| abs_row(&panes[pane], r));
                            }
                            ctl.force = true;
                        }
                        // Selecting text is done here, since mouse capture
                        // takes it away from the terminal: press, drag, release
                        // copies the selection.
                        MouseEventKind::Down(MouseButton::Left) => {
                            ctl.sel = None;
                            ctl.dragging = false;
                            ctl.click = false;
                            ctl.force = true;
                            if let Some((idx, row, col)) = pane_cell(&lay, &drawn, m.column, m.row) {
                                // A click that moves focus only moves focus, so
                                // nothing is pressed by accident.
                                ctl.click = idx == *focus;
                                if idx != *focus {
                                    sidebar::focus_pane(panes, focus, idx);
                                    ctl.typed.clear();
                                }
                                if let Some(r) = row {
                                    let a = abs_row(&panes[idx], r);
                                    ctl.sel = Some(Sel { pane: idx, anchor: (a, col), head: (a, col) });
                                    ctl.dragging = true;
                                    ctl.pointer = (m.column, m.row);
                                }
                            }
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            ctl.pointer = (m.column, m.row);
                            if let Some(sel) = ctl.sel.as_mut() {
                                if let Some(origin) = pane_origin(&lay, &drawn, sel.pane) {
                                    let head = selection_head((m.column, m.row), origin, lay.pane_rows, lay.pane_cols, |r| abs_row(&panes[sel.pane], r));
                                    if head != sel.head {
                                        sel.head = head;
                                        ctl.force = true;
                                    }
                                }
                            }
                        }
                        // The release can also arrive as plain movement with no
                        // button held, with no Up event at all.
                        MouseEventKind::Up(MouseButton::Left) | MouseEventKind::Moved if ctl.dragging => {
                            ctl.dragging = false;
                            // Draws the "copied" note even while panes are quiet.
                            ctl.force = true;
                            if let Some(sel) = ctl.sel {
                                if sel.anchor == sel.head {
                                    ctl.sel = None; // a plain click
                                    if std::mem::take(&mut ctl.click) {
                                        if let (Some(p), Some((c0, r0))) = (panes.get(sel.pane), pane_origin(&lay, &drawn, sel.pane)) {
                                            // The cell that was pressed.
                                            let row = ctl.pointer.1.saturating_sub(r0).min(lay.pane_rows.saturating_sub(1));
                                            let col = ctl.pointer.0.saturating_sub(c0).min(lay.pane_cols.saturating_sub(1));
                                            click_pane(p, col, row);
                                        }
                                    }
                                } else if let Some(p) = panes.get(sel.pane) {
                                    let text = selection_text(p, &sel);
                                    if !text.is_empty() {
                                        clipboard::copy(&text);
                                        ctl.say(format!("copied {} chars", text.chars().count()));
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Event::FocusGained => ctl.window_focused = true,
                Event::FocusLost => ctl.window_focused = false,
                _ => {}
            }
        }

        // A pane whose Claude exited on its own (/exit, crash) is dropped from
        // the split — the other sessions keep running. Only when the last one
        // is gone does the whole split end. One that ended at its account's
        // usage limit stays, to be handed off or closed.
        let mut i = 0;
        let mut removed = false;
        while i < panes.len() {
            if let Ok(Some(status)) = panes[i].child.try_wait() {
                // A session that ended at its account's usage limit (by /exit
                // too) is offered a hand-off, as on the main screen. Declined
                // or failed, it closes like any other pane.
                let p = &panes[i];
                let screen = p.parser.lock().ok().map(|p| p.screen().contents());
                let at_limit = p.claude && p.agent.can_hand_off() && p.home.is_none() && p.saved().session_id.is_some() && quota::ended_at_limit(&p.meta.profile, screen.as_deref());
                if at_limit {
                    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
                    ctl.typed.clear();
                    let (note, done) = hand_off_pane(panes, i, profiles)?;
                    ui::hide_cursor();
                    ctl.prev.clear();
                    ctl.force = true;
                    ctl.limits_checked = None;
                    if let Some(note) = note {
                        ctl.say(note);
                    }
                    if done {
                        settle(panes, focus, cols, rows);
                        i += 1;
                        continue;
                    }
                }
                // A clean exit is the user closing it; a failed one stays saved.
                if !status.success() && panes[i].home.is_none() {
                    keeper.lost.push(panes[i].saved());
                }
                if remove_pane(panes, focus, i) {
                    return Ok(LoopExit::Quit);
                }
                removed = true;
            } else {
                i += 1;
            }
        }
        if removed {
            let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
            settle(panes, focus, cols, rows);
            ctl.prev.clear();
            ctl.force = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every individual `write` call, since the whole point of the
    /// DSR reply is that it lands in exactly one.
    struct Recorder(Arc<Mutex<Vec<Vec<u8>>>>);
    impl Write for Recorder {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().push(buf.to_vec());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn feed(chunks: &[&[u8]]) -> Vec<Vec<u8>> {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer: Mutex<Box<dyn Write + Send>> = Mutex::new(Box::new(Recorder(writes.clone())));
        let parser = Mutex::new(vt100::Parser::new(24, 80, 0));
        let mut carry = Vec::new();
        let mut osc = osc7501::Scanner::default();
        let reported = Mutex::new(osc7501::Reports::default());
        for chunk in chunks {
            process_output(&mut carry, &mut osc, chunk, &parser, &writer, &reported);
        }
        let out = writes.lock().unwrap().clone();
        out
    }

    #[test]
    fn cursor_query_is_answered_with_a_single_write() {
        assert_eq!(feed(&[b"\x1b[6n"]), vec![b"\x1b[1;1R".to_vec()]);
    }

    #[test]
    fn reply_reports_the_tracked_cursor_position() {
        // Two lines of output first: cursor now sits on row 3, column 4.
        assert_eq!(feed(&[b"ab\r\ncd\r\nxyz\x1b[6n"]), vec![b"\x1b[3;4R".to_vec()]);
    }

    #[test]
    fn query_split_across_reads_is_answered_exactly_once() {
        assert_eq!(feed(&[b"\x1b", b"[", b"6n"]), vec![b"\x1b[1;1R".to_vec()]);
        // "text" moved the cursor to column 5 before the query; " more"
        // after it must not be counted.
        assert_eq!(feed(&[b"text\x1b[6", b"n more"]), vec![b"\x1b[1;5R".to_vec()]);
    }

    #[test]
    fn every_query_in_a_chunk_gets_its_own_reply_at_its_own_position() {
        assert_eq!(feed(&[b"\x1b[6nab\x1b[6n"]), vec![b"\x1b[1;1R".to_vec(), b"\x1b[1;3R".to_vec()]);
    }

    #[test]
    fn ordinary_output_is_never_answered() {
        assert!(feed(&[b"hello\x1b[31mred\x1b[0m\r\n", b"\x1b[6", b"m"]).is_empty());
    }

    #[test]
    fn device_attributes_are_answered_once_however_the_query_is_split() {
        let reply = ATTRIBUTES_REPLY.to_vec();
        for query in ATTRIBUTES_QUERIES {
            let data = [b"hi", query, b"there"].concat();
            assert_eq!(feed(&[&data]), vec![reply.clone()]);
            for cut in 1..data.len() {
                assert_eq!(feed(&[&data[..cut], &data[cut..]]), vec![reply.clone()], "cut at {cut}");
            }
            let bytes: Vec<&[u8]> = data.chunks(1).collect();
            assert_eq!(feed(&bytes), vec![reply.clone()]);
        }
    }

    #[test]
    fn secondary_attributes_and_replies_are_not_answered() {
        assert!(feed(&[b"\x1b[>c\x1b[>0c\x1b[?62;22c\x1b[1c"]).is_empty());
    }

    #[test]
    fn the_attributes_answer_comes_after_the_other_answers() {
        // What Claude Code sends together as it starts.
        let writes = feed(&[b"\x1b[>0q\x1b[?u\x1b]7501;?\x1b\\\x1b[c\x1b[6n"]);
        assert_eq!(writes, vec![b"\x1b[1;1R".to_vec(), osc7501::QUERY_REPLY.to_vec(), ATTRIBUTES_REPLY.to_vec()]);
    }

    #[test]
    fn the_wheel_is_reported_only_to_a_program_that_takes_the_mouse() {
        // What a fullscreen program sends to ask for the mouse, in SGR form.
        let mut parser = vt100::Parser::new(24, 80, 0);
        let report = |p: &vt100::Parser, up| wheel_report(p.screen().mouse_protocol_mode(), p.screen().mouse_protocol_encoding(), up, 4, 9);
        assert_eq!(report(&parser, true), None);
        parser.process(b"\x1b[?1000h\x1b[?1006h");
        assert_eq!(report(&parser, true), Some(b"\x1b[<64;5;10M".to_vec()));
        assert_eq!(report(&parser, false), Some(b"\x1b[<65;5;10M".to_vec()));
        parser.process(b"\x1b[?1006l");
        assert_eq!(report(&parser, true), Some(vec![0x1b, b'[', b'M', 96, 37, 42]));
        parser.process(b"\x1b[?1000l");
        assert_eq!(report(&parser, true), None);
    }

    #[test]
    fn the_saved_focus_skips_panes_left_out() {
        assert_eq!(saved_focus(&[false, true, false], 2), 1);
        assert_eq!(saved_focus(&[true, false, false], 0), 0);
        assert_eq!(saved_focus(&[false, false, true], 2), 1, "the main screen had focus");
        assert_eq!(saved_focus(&[true], 0), 0);
    }

    #[test]
    fn a_click_is_a_press_and_a_release() {
        use MouseProtocolEncoding::{Default, Sgr, Utf8};
        let all = MouseProtocolMode::PressRelease;
        assert_eq!(click_report(all, Sgr, 4, 9), Some(b"\x1b[<0;5;10M\x1b[<0;5;10m".to_vec()));
        assert_eq!(click_report(all, Default, 4, 9), Some(vec![0x1b, b'[', b'M', 32, 37, 42, 0x1b, b'[', b'M', 35, 37, 42]));
        assert_eq!(click_report(all, Utf8, 4, 9), Some(b"\x1b[M %*\x1b[M#%*".to_vec()));
        assert_eq!(click_report(MouseProtocolMode::Press, Sgr, 0, 0), Some(b"\x1b[<0;1;1M".to_vec()));
        assert_eq!(click_report(MouseProtocolMode::None, Sgr, 0, 0), None);
    }

    #[test]
    fn arrows_belong_to_the_text_until_the_folder_grid_is_entered() {
        let mut folders = Folders { names: ["a", "b", "c", "d", "e"].map(String::from).to_vec(), ..Default::default() };
        let mut edit = LineEdit::new("x/");
        // Width 22 leaves 18 columns: three cells of 6.
        let mut press = |f: &mut Folders, code| f.key_at(code, false, false, &mut edit, 22);
        assert!(!press(&mut folders, KeyCode::Left));
        assert!(press(&mut folders, KeyCode::Down));
        assert_eq!((folders.browsing, folders.selected), (true, 0));
        assert!(press(&mut folders, KeyCode::Right));
        assert!(press(&mut folders, KeyCode::Down));
        assert_eq!(folders.selected, 4);
        assert!(press(&mut folders, KeyCode::Esc));
        assert!(!folders.browsing);
        assert!(!press(&mut folders, KeyCode::Esc), "the second Esc cancels the prompt");
        press(&mut folders, KeyCode::Up);
        assert!(!press(&mut folders, KeyCode::Char('z')) && !folders.browsing);
        press(&mut folders, KeyCode::Up);
        assert!(press(&mut folders, KeyCode::Enter));
        assert_eq!(edit.buf, "x/e/");
        assert_eq!(folders.lines_at(22, 10).len(), 3, "two rows and the hint");
    }

    /// A real folder tree, driven the way the prompt drives it: `refresh`
    /// before every key.
    #[test]
    fn tab_cycles_through_the_matches_of_what_was_typed() {
        let root = std::env::temp_dir().join(format!("cockpit-cycle-{}", std::process::id()));
        for d in ["docs/inner", "Documents", "Downloads", "other/only"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let (mut folders, mut edit) = (Folders::default(), LineEdit::new("Do"));
        let mut press = |folders: &mut Folders, edit: &mut LineEdit, code, ctrl, alt| {
            folders.refresh(&edit.buf, &root);
            let used = folders.key_at(code, ctrl, alt, edit, 80);
            folders.refresh(&edit.buf, &root);
            (used, edit.buf.clone())
        };
        let sep = std::path::MAIN_SEPARATOR;
        let with = |name: &str| format!("{name}{sep}");
        let mut tab = |f: &mut Folders, e: &mut LineEdit| press(f, e, KeyCode::Tab, false, false).1;
        assert_eq!(tab(&mut folders, &mut edit), with("docs"));
        assert_eq!(tab(&mut folders, &mut edit), with("Documents"));
        assert_eq!(tab(&mut folders, &mut edit), with("Downloads"));
        assert_eq!(tab(&mut folders, &mut edit), with("docs"), "round again");
        assert_eq!(folders.names.len(), 3, "the list stays the one for what was typed");
        assert_eq!(press(&mut folders, &mut edit, KeyCode::BackTab, false, false).1, with("Downloads"));
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Esc, false, false), (true, "Do".to_string()));
        assert!(!press(&mut folders, &mut edit, KeyCode::Esc, false, false).0, "the next Esc cancels");
        // Enter opens the folder reached; a separator does too, without doubling.
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Tab, false, false).1, with("docs"));
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Enter, false, false), (true, with("docs")));
        assert_eq!(folders.names, ["inner"]);
        assert!(!press(&mut folders, &mut edit, KeyCode::Enter, false, false).0, "a second Enter confirms");
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Backspace, true, false).1, "");
        edit = LineEdit::new("Do");
        press(&mut folders, &mut edit, KeyCode::Tab, false, false);
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Char('/'), false, false), (true, with("docs")));
        assert_eq!(folders.names, ["inner"]);
        // A lone match is opened at once, and Alt+Up goes back up.
        edit = LineEdit::new("oth");
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Tab, false, false).1, with("other"));
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Tab, false, false).1, format!("{}only{sep}", with("other")));
        assert_eq!(press(&mut folders, &mut edit, KeyCode::Up, false, true).1, with("other"));
        // Typing ends a cycle and the list follows the text again.
        edit = LineEdit::new("Do");
        press(&mut folders, &mut edit, KeyCode::Tab, false, false);
        assert!(!press(&mut folders, &mut edit, KeyCode::Char('x'), false, false).0);
        assert!(folders.cycling.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn modified_arrows_carry_their_modifiers() {
        let keys = |code, ctrl, alt, shift| key_bytes(code, ctrl, alt, shift).unwrap();
        assert_eq!(keys(KeyCode::Left, true, false, false), b"\x1b[1;5D");
        assert_eq!(keys(KeyCode::Right, true, false, false), b"\x1b[1;5C");
        assert_eq!(keys(KeyCode::Left, true, false, true), b"\x1b[1;6D");
        assert_eq!(keys(KeyCode::Up, false, true, false), b"\x1b[1;3A");
        assert_eq!(keys(KeyCode::End, false, false, true), b"\x1b[1;2F");
        assert_eq!(keys(KeyCode::Delete, true, false, false), b"\x1b[3;5~");
        assert_eq!(keys(KeyCode::Left, false, false, false), b"\x1b[D");
        // Shift does not change typed characters.
        assert_eq!(keys(KeyCode::Char('A'), false, false, true), b"A");
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(crossterm::event::KeyEvent::new(code, modifiers))
    }

    #[test]
    fn pasted_keys_become_text() {
        let none = KeyModifiers::NONE;
        let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let events = [
            press(KeyCode::Char('A'), KeyModifiers::SHIFT),
            press(KeyCode::Tab, none),
            press(KeyCode::Enter, none),
            press(KeyCode::Char('j'), KeyModifiers::CONTROL),
            press(KeyCode::Char('@'), alt_gr),
        ];
        assert_eq!(events.iter().filter_map(pasted_char).collect::<String>(), "A\t\r\r@");
        for other in [press(KeyCode::Left, none), press(KeyCode::Char('c'), KeyModifiers::CONTROL), press(KeyCode::Char('f'), KeyModifiers::ALT), Event::FocusGained] {
            assert_eq!(pasted_char(&other), None, "{other:?}");
        }
    }

    #[test]
    fn only_text_with_more_after_a_line_break_is_a_paste() {
        assert!(is_paste("a\rb"));
        assert!(is_paste("1: x,\r  2: y\r"));
        assert!(!is_paste("yes\r"), "a typed line still submits");
        assert!(!is_paste("hello"));
        assert!(!is_paste("\r"));
        assert!(!is_paste(""));
    }

    #[test]
    fn a_paste_is_bracketed_when_the_program_asked() {
        let mut parser = vt100::Parser::new(24, 80, 0);
        assert!(!parser.screen().bracketed_paste());
        parser.process(b"\x1b[?2004h");
        assert!(parser.screen().bracketed_paste());
        assert_eq!(paste_bytes("a\rb", true), b"\x1b[200~a\rb\x1b[201~");
        assert_eq!(paste_bytes("a\rb", false), b"a\rb");
    }

    #[test]
    fn plain_backspace_is_one_delete_ctrl_backspace_kills_a_word() {
        assert_eq!(key_bytes(KeyCode::Backspace, false, false, false), Some(vec![0x7f]));
        assert_eq!(key_bytes(KeyCode::Backspace, true, false, false), Some(b"\x1b\x7f".to_vec()));
    }

    #[test]
    fn typing_and_ctrl_letters_still_map() {
        assert_eq!(key_bytes(KeyCode::Char('a'), false, false, false), Some(vec![b'a']));
        assert_eq!(key_bytes(KeyCode::Char('c'), true, false, false), Some(vec![0x03]));
        assert_eq!(key_bytes(KeyCode::Enter, false, false, false), Some(vec![b'\r']));
    }

    #[test]
    fn grid_dims_are_as_square_as_possible() {
        assert_eq!(grid_dims(1), (1, 1));
        assert_eq!(grid_dims(2), (1, 2)); // two side by side, no new row
        assert_eq!(grid_dims(3), (2, 2)); // 2 on top, 1 below
        assert_eq!(grid_dims(4), (2, 2));
        assert_eq!(grid_dims(5), (2, 3));
        assert_eq!(grid_dims(6), (2, 3));
        assert_eq!(grid_dims(9), (3, 3));
    }

    #[test]
    fn geometry_tiles_the_grid_minus_separators_and_chrome() {
        // 2 panes = 1x2: width (80-3)/2 = 38; cell height (24-3)/1 = 21,
        // minus the label line = 20 PTY rows.
        assert_eq!(pane_geometry(80, 24, 2), (38, 20));
        // 4 panes = 2x2: width (80-3)/2 = 38; cell height (24 - 3 - 1 rule)/2
        // = 10, minus the label line = 9.
        assert_eq!(pane_geometry(80, 24, 4), (38, 9));
    }

    #[test]
    fn leader_keys_map_to_commands_and_unknown_keys_do_nothing() {
        assert_eq!(leader_action(KeyCode::Char('l')), Some(Act::List));
        assert_eq!(leader_action(KeyCode::Char('L')), Some(Act::List));
        assert_eq!(leader_action(KeyCode::Char('b')), Some(Act::Sidebar));
        assert_eq!(leader_action(KeyCode::Char('1')), Some(Act::Jump(1)));
        assert_eq!(leader_action(KeyCode::Char('9')), Some(Act::Jump(9)));
        assert_eq!(leader_action(KeyCode::Char('0')), None);
        assert_eq!(leader_action(KeyCode::Left), Some(Act::Move(Dir::Left)));
        assert_eq!(leader_action(KeyCode::Char('z')), None);
        assert_eq!(leader_action(KeyCode::Esc), None);
    }

    #[test]
    fn fkeys_and_leader_reach_the_same_commands() {
        for (f, l) in [(2u8, 'l'), (3, 'h'), (4, 'w'), (5, 'b'), (7, 'n'), (8, 'x'), (9, 's'), (10, 'f')] {
            assert_eq!(fkey_action(KeyCode::F(f), false), leader_action(KeyCode::Char(l)), "F{f} vs leader {l}");
        }
        assert_eq!(fkey_action(KeyCode::F(6), false), Some(Act::Next));
        assert_eq!(fkey_action(KeyCode::F(6), true), Some(Act::Prev));
    }

    #[test]
    fn leader_is_ctrl_backslash_only() {
        assert!(is_leader(KeyCode::Char('\\'), true));
        assert!(!is_leader(KeyCode::Char('\\'), false));
        assert!(!is_leader(KeyCode::Char('a'), true));
    }

    #[test]
    fn hiding_the_pane_list_gives_the_grid_the_whole_width() {
        assert_eq!(side_width_for(200, false), SIDEBAR_W);
        assert_eq!(side_width_for(200, true), 0);
        assert_eq!(side_width_for(SIDEBAR_MIN_COLS - 1, false), 0);
    }

    #[test]
    fn max_panes_is_bounded_by_size_and_the_hard_cap() {
        assert_eq!(max_panes_for(40, 24), 1); // one 24-wide column barely fits, no room for two
        assert!(max_panes_for(200, 60) >= 4); // a big terminal fits a grid
        assert!(max_panes_for(10000, 10000) <= MAX_SHOWN); // capped
    }

    #[test]
    fn status_query_is_answered_and_reports_are_recorded() {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer: Mutex<Box<dyn Write + Send>> = Mutex::new(Box::new(Recorder(writes.clone())));
        let parser = Mutex::new(vt100::Parser::new(24, 80, 0));
        let (mut carry, mut osc, reported) = (Vec::new(), osc7501::Scanner::default(), Mutex::new(osc7501::Reports::default()));
        process_output(&mut carry, &mut osc, b"hi\x1b]7501;?\x1b\\", &parser, &writer, &reported);
        process_output(&mut carry, &mut osc, b"\x1b]7501;state=wor", &parser, &writer, &reported);
        process_output(&mut carry, &mut osc, b"king:app=claude-code\x07", &parser, &writer, &reported);
        assert_eq!(writes.lock().unwrap().as_slice(), &[osc7501::QUERY_REPLY.to_vec()]);
        assert_eq!(reported.lock().unwrap().status(), Status::Working);
        assert!(parser.lock().unwrap().screen().contents().contains("hi"));
    }

    #[test]
    fn pane_at_maps_cells_to_drawn_panes() {
        // 2x2 grid of 10x4 panes, 3 apart, starting at column 5.
        let lay = Layout { main_x: 5, grows: 2, gcols: 2, pane_cols: 10, pane_rows: 4 };
        let drawn = [7, 8, 9];
        assert_eq!(pane_at(&lay, &drawn, 5, 1), Some(7)); // label row of pane 0
        assert_eq!(pane_at(&lay, &drawn, 14, 5), Some(7)); // last cell of pane 0
        assert_eq!(pane_at(&lay, &drawn, 15, 3), None); // separator
        assert_eq!(pane_at(&lay, &drawn, 18, 3), Some(8)); // pane 1
        assert_eq!(pane_at(&lay, &drawn, 6, 7), Some(9)); // second grid row
        assert_eq!(pane_at(&lay, &drawn, 18, 7), None); // empty fourth cell
        assert_eq!(pane_at(&lay, &drawn, 2, 3), None); // sidebar
        assert_eq!(pane_at(&lay, &drawn, 6, 0), None); // header
    }

    #[test]
    fn selection_spans_rows_in_reading_order() {
        let s = Sel { pane: 0, anchor: (3, 5), head: (1, 2) };
        assert_eq!(s.ordered(), ((1, 2), (3, 5)));
        assert_eq!(s.cols_on_row(0, 20), None);
        assert_eq!(s.cols_on_row(1, 20), Some((2, 19)));
        assert_eq!(s.cols_on_row(2, 20), Some((0, 19)));
        assert_eq!(s.cols_on_row(3, 20), Some((0, 5)));
        assert_eq!(s.cols_on_row(4, 20), None);
        let one = Sel { pane: 0, anchor: (2, 7), head: (2, 3) };
        assert_eq!(one.cols_on_row(2, 20), Some((3, 7)));
    }

    #[test]
    fn pane_cell_reports_the_cell_inside_the_pane() {
        let lay = Layout { main_x: 5, grows: 1, gcols: 2, pane_cols: 10, pane_rows: 4 };
        let drawn = [3, 4];
        assert_eq!(pane_cell(&lay, &drawn, 5, 2), Some((3, Some(0), 0)));
        assert_eq!(pane_cell(&lay, &drawn, 21, 5), Some((4, Some(3), 3)));
        assert_eq!(pane_cell(&lay, &drawn, 6, 1), Some((3, None, 1))); // label row
        assert_eq!(pane_origin(&lay, &drawn, 4), Some((18, 2)));
    }

    #[test]
    fn the_selection_follows_the_pointer_as_the_pane_scrolls_under_it() {
        // A pane of 10 rows x 40 columns whose top left cell is (30, 5), over
        // a buffer: the view's row r is buffer row `top + r`.
        let at = |top: usize| move |r: u16| top + r as usize;
        assert_eq!(selection_head((35, 8), (30, 5), 10, 40, at(100)), (103, 5));
        // The wheel scrolled the pane back 3 lines; the pointer has not moved.
        assert_eq!(selection_head((35, 8), (30, 5), 10, 40, at(97)), (100, 5), "the head follows the text under the pointer");
        // Past the edges it stays at the nearest cell.
        assert_eq!(selection_head((5, 1), (30, 5), 10, 40, at(100)), (100, 0));
        assert_eq!(selection_head((90, 40), (30, 5), 10, 40, at(100)), (109, 39));
    }

    #[test]
    fn a_pointer_at_a_pane_edge_scrolls_it_faster_the_farther_it_is() {
        // A pane of 10 rows starting at terminal row 5.
        assert_eq!(edge_scroll(8, 5, 10), 0);
        assert_eq!(edge_scroll(5, 5, 10), 1, "on the first row");
        assert_eq!(edge_scroll(3, 5, 10), 3, "above it");
        assert_eq!(edge_scroll(14, 5, 10), -1, "on the last row");
        assert_eq!(edge_scroll(16, 5, 10), -3);
        assert_eq!(edge_scroll(0, 50, 10), 5, "no more than the most");
    }

    #[test]
    fn a_line_wrapped_by_a_narrow_pane_copies_as_one_line() {
        let mut p = vt100::Parser::new(5, 10, 0);
        p.process(b"abcdefghijklmnop\r\nnext line\r\n- item\r\n");
        let sel = Sel { pane: 0, anchor: (0, 0), head: (3, 9) };
        assert_eq!(extract_selection(&mut p, &sel), "abcdefghijklmnop\nnext line\n- item");
        // A program that breaks its own lines at the width: a full row goes on.
        let mut q = vt100::Parser::new(5, 10, 0);
        q.process(b"abcdefghi \r\nthe rest\r\n");
        let sel = Sel { pane: 0, anchor: (0, 0), head: (1, 9) };
        assert_eq!(extract_selection(&mut q, &sel), "abcdefghi the rest");
        let rows = [("short".to_string(), Ends::Break), ("next".to_string(), Ends::Break)];
        assert_eq!(join_rows(&rows), "short\nnext");
        let rows = [("abcdefghi ".to_string(), Ends::Full), ("- item".to_string(), Ends::Break)];
        assert_eq!(join_rows(&rows), "abcdefghi\n- item", "a list item is not the rest of the line above");
    }

    #[test]
    fn selection_text_reads_history_and_restores_the_scroll_position() {
        let mut p = vt100::Parser::new(5, 20, 100);
        for i in 0..30 {
            p.process(format!("row {i:02} text\r\n").as_bytes());
        }
        let len = history_len(&mut p);
        assert!(len >= 25);
        p.set_scrollback(2);
        // Lines 3..=6 of the buffer, from column 4 of the first to column 5 of the last.
        let sel = Sel { pane: 0, anchor: (3, 4), head: (6, 5) };
        let text = extract_selection(&mut p, &sel);
        assert_eq!(text, "03 text\nrow 04 text\nrow 05 text\nrow 06");
        assert_eq!(p.screen().scrollback(), 2);
        // A selection reaching the live screen works too.
        let tail = Sel { pane: 0, anchor: (len + 2, 0), head: (len + 3, 19) };
        assert_eq!(extract_selection(&mut p, &tail).lines().count(), 2);
    }

    #[test]
    fn selection_rows_follow_the_text_as_output_arrives() {
        let mut p = vt100::Parser::new(5, 20, 100);
        for i in 0..8 {
            p.process(format!("row {i}\r\n").as_bytes());
        }
        let before = history_len(&mut p) + 1; // buffer line of the second screen row
        let shown = p.screen().rows(0, 20).nth(1).unwrap();
        p.process(b"more\r\nmore\r\n");
        let moved_by = history_len(&mut p) + 1 - before;
        assert_eq!(moved_by, 2); // new lines pushed history down by two...
        let sel = Sel { pane: 0, anchor: (before, 0), head: (before, 19) };
        assert_eq!(extract_selection(&mut p, &sel), shown.trim_end()); // ...but the selection still reads the same line
    }


    // The previous implementation, kept here to prove the rewrite renders identically.
    fn color_code_old(c: vt100::Color, fg: bool) -> String {
        match c {
            vt100::Color::Default => (if fg { "39" } else { "49" }).to_string(),
            vt100::Color::Idx(n) if n < 8 => (if fg { 30 + n } else { 40 + n }).to_string(),
            vt100::Color::Idx(n) if n < 16 => (if fg { 90 + (n - 8) } else { 100 + (n - 8) }).to_string(),
            vt100::Color::Idx(n) => format!("{};5;{n}", if fg { 38 } else { 48 }),
            vt100::Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", if fg { 38 } else { 48 }),
        }
    }

    fn render_row_old(screen: &vt100::Screen, row: u16, width: u16, selected: Option<(u16, u16)>) -> String {
        let mut out = String::new();
        let mut current = String::new();
        for col in 0..width {
            let Some(cell) = screen.cell(row, col) else {
                out.push(' ');
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let mut codes = Vec::new();
            if cell.bold() {
                codes.push("1".to_string());
            }
            if cell.italic() {
                codes.push("3".to_string());
            }
            if cell.underline() {
                codes.push("4".to_string());
            }
            if cell.inverse() != selected.is_some_and(|(a, b)| col >= a && col <= b) {
                codes.push("7".to_string());
            }
            codes.push(color_code_old(cell.fgcolor(), true));
            codes.push(color_code_old(cell.bgcolor(), false));
            let sgr = codes.join(";");
            if sgr != current {
                out.push_str(&format!("\x1b[0;{sgr}m"));
                current = sgr;
            }
            let contents = cell.contents();
            if contents.is_empty() {
                out.push(' ');
            } else {
                out.push_str(&contents);
            }
        }
        out.push_str("\x1b[0m");
        out
    }

    #[test]
    fn render_row_styles_and_wide_chars() {
        let mut p = vt100::Parser::new(3, 16, 0);
        p.process(b"plain \x1b[1;31mred\x1b[0m \x1b[48;2;1;2;3mrgb\x1b[0m\r\n\xe4\xbd\xa0\xe5\xa5\xbd ok");
        let r0 = render_row(p.screen(), 0, 16, None);
        assert!(r0.starts_with("\x1b[0;39;49mplain "), "{r0:?}");
        assert!(r0.contains("\x1b[0;1;31;49mred"), "{r0:?}");
        assert!(r0.contains("\x1b[0;39;48;2;1;2;3mrgb"), "{r0:?}");
        assert!(r0.ends_with("\x1b[0m"));
        // double-width glyphs: no filler for the continuation cell
        let r1 = render_row(p.screen(), 1, 16, None);
        assert!(r1.contains("你好 ok"), "{r1:?}");
        // selection toggles reverse video
        for sel in [None, Some((0, 2)), Some((3, 9))] {
            for r in 0..3 {
                assert_eq!(render_row(p.screen(), r, 16, sel), render_row_old(p.screen(), r, 16, sel));
            }
        }
        let sel = render_row(p.screen(), 0, 16, Some((0, 2)));
        assert!(sel.starts_with("\x1b[0;7;39;49m"), "{sel:?}");
    }

    #[test]
    #[ignore]
    fn bench_render_row() {
        let mut p = vt100::Parser::new(60, 200, 0);
        for r in 0..60 {
            let line = format!("\x1b[3{}m{}\x1b[0m \x1b[1;38;5;{}mbold text\x1b[0m\r\n", r % 7 + 1, "lorem ipsum ".repeat(12), r);
            p.process(line.as_bytes());
        }
        for r in 0..60 {
            assert_eq!(render_row(p.screen(), r, 200, None), render_row_old(p.screen(), r, 200, None));
            assert_eq!(render_row(p.screen(), r, 200, Some((3, 40))), render_row_old(p.screen(), r, 200, Some((3, 40))));
        }
        let t = std::time::Instant::now();
        let mut n = 0usize;
        for _ in 0..200 {
            for r in 0..60 {
                n += render_row_old(p.screen(), r, 200, None).len();
            }
        }
        println!("render_row OLD: 200 frames of 60x200 in {:?} ({} bytes)", t.elapsed(), n);
        let t = std::time::Instant::now();
        let mut n2 = 0usize;
        for _ in 0..200 {
            for r in 0..60 {
                n2 += render_row(p.screen(), r, 200, None).len();
            }
        }
        println!("render_row NEW: 200 frames of 60x200 in {:?} ({} bytes)", t.elapsed(), n2);
        assert_eq!(n, n2);
    }

    #[test]
    fn row_cache_hits_only_while_unchanged() {
        let cache: Mutex<Option<RowCache>> = Mutex::new(None);
        assert!(RowCache::lookup(&cache, 1, 80, 2).is_none());
        RowCache::store(&cache, 1, 80, Arc::new(vec!["a".into(), "b".into()]));
        assert!(RowCache::lookup(&cache, 1, 80, 2).is_some());
        assert!(RowCache::lookup(&cache, 2, 80, 2).is_none(), "pane changed");
        assert!(RowCache::lookup(&cache, 1, 81, 2).is_none(), "pane resized (cols)");
        assert!(RowCache::lookup(&cache, 1, 80, 3).is_none(), "pane resized (rows)");
    }
}
