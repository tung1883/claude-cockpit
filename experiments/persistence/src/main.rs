//! Can a pane's program outlive the window it was started from, and can a new
//! window reconnect to it? A tiny server owns one pseudo-console; a tiny viewer
//! shows it. Experiment only: one pane, no real access control beyond a token
//! on a localhost socket (the real thing would use a named pipe limited to the
//! current user).

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::{execute, queue, terminal};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const KEY_DETACH: char = 'q';

fn state_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("cpit-ptest")
}

/// Where a running server says how to reach it: "port token pid breakaway".
fn state_file() -> PathBuf {
    state_dir().join("server.txt")
}

struct Running {
    port: u16,
    token: String,
    breakaway: String,
}

fn running() -> Option<Running> {
    let text = std::fs::read_to_string(state_file()).ok()?;
    let mut parts = text.split_whitespace();
    let port = parts.next()?.parse().ok()?;
    let token = parts.next()?.to_string();
    let _pid = parts.next()?;
    let breakaway = parts.next().unwrap_or("?").to_string();
    Some(Running { port, token, breakaway })
}

/// Connects and says what is wanted. None when no server answers.
fn connect(command: &str, cols: u16, rows: u16) -> Option<(TcpStream, Running)> {
    let server = running()?;
    let mut stream = TcpStream::connect_timeout(&([127, 0, 0, 1], server.port).into(), Duration::from_secs(2)).ok()?;
    writeln!(stream, "{} {command} {cols} {rows}", server.token).ok()?;
    Some((stream, server))
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("start") => start(args.collect()),
        Some("attach") => attach(),
        Some("status") => ask("status"),
        Some("stop") => ask("stop"),
        Some("server") => serve(args.next().as_deref() == Some("yes"), args.collect()),
        Some("counter") => counter(),
        _ => {
            println!("ptest start [program args…]   start the server (counter by default) and view it");
            println!("ptest attach                  view the running one; never starts anything");
            println!("ptest status                  is it still running?");
            println!("ptest stop                    end the server and its program");
            println!("In the viewer, Ctrl+Q leaves it running.");
            Ok(())
        }
    }
}

// ---------------------------------------------------------------- commands

fn start(program: Vec<String>) -> Result<()> {
    if connect("ping", 0, 0).is_some() {
        println!("A server is already running. Use `ptest attach`, or `ptest stop` first.");
        return Ok(());
    }
    let _ = std::fs::remove_file(state_file());
    std::fs::create_dir_all(state_dir())?;
    spawn_server(&program)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while connect("ping", 0, 0).is_none() {
        if Instant::now() > deadline {
            return Err(format!("the server did not start; see {}", state_dir().join("server.log").display()).into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    attach()
}

/// Starts the server away from this console: its own hidden console, its own
/// process group and, if allowed, outside this process's job (some terminals
/// end everything in a job when their window closes).
fn spawn_server(program: &[String]) -> Result<()> {
    let log = std::fs::File::create(state_dir().join("server.log"))?;
    let build = |breakaway: bool| -> Result<std::process::Command> {
        let mut cmd = std::process::Command::new(std::env::current_exe()?);
        cmd.arg("server").arg(if breakaway { "yes" } else { "no" }).args(program);
        cmd.stdin(std::process::Stdio::null()).stdout(log.try_clone()?).stderr(log.try_clone()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
            const NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(NEW_PROCESS_GROUP | NO_WINDOW | if breakaway { BREAKAWAY_FROM_JOB } else { 0 });
        }
        Ok(cmd)
    };
    // A job may forbid breaking away, which makes the start itself fail.
    if build(true)?.spawn().is_err() {
        build(false)?.spawn()?;
    }
    Ok(())
}

fn ask(command: &str) -> Result<()> {
    let Some((mut stream, server)) = connect(command, 0, 0) else {
        println!("No server is running.");
        return Ok(());
    };
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    print!("{reply}");
    if command == "status" {
        println!("left the starting job: {}", server.breakaway);
    }
    Ok(())
}

// ------------------------------------------------------------------ viewer

fn frame(stream: &mut TcpStream, kind: u8, data: &[u8]) -> std::io::Result<()> {
    for part in data.chunks(u16::MAX as usize) {
        let mut out = vec![kind];
        out.extend((part.len() as u16).to_le_bytes());
        out.extend(part);
        stream.write_all(&out)?;
    }
    Ok(())
}

fn key_bytes(key: KeyEvent) -> Option<Vec<u8>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    Some(match key.code {
        KeyCode::Char(c) if ctrl && c.is_ascii_alphabetic() => vec![(c.to_ascii_uppercase() as u8) & 0x1f],
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Enter => b"\r".to_vec(),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Tab => b"\t".to_vec(),
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        _ => return None,
    })
}

fn attach() -> Result<()> {
    let (cols, rows) = terminal::size()?;
    let Some((mut stream, _)) = connect("attach", cols, rows) else {
        println!("No server is running, so there is nothing to reconnect to.");
        return Ok(());
    };
    #[cfg(windows)]
    let _ = crossterm::ansi_support::supports_ansi();
    terminal::enable_raw_mode()?;
    execute!(std::io::stdout(), terminal::EnterAlternateScreen)?;
    let mut incoming = stream.try_clone()?;
    let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed_by_reader = closed.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut out = std::io::stdout();
        while let Ok(n) = incoming.read(&mut buf) {
            if n == 0 || out.write_all(&buf[..n]).and_then(|()| out.flush()).is_err() {
                break;
            }
        }
        closed_by_reader.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let mut detached = false;
    while !closed.load(std::sync::atomic::Ordering::SeqCst) {
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        let sent = match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char(KEY_DETACH) {
                    detached = true;
                    break;
                }
                key_bytes(k).map_or(Ok(()), |bytes| frame(&mut stream, b'i', &bytes))
            }
            Event::Resize(c, r) => {
                let mut size = c.to_le_bytes().to_vec();
                size.extend(r.to_le_bytes());
                frame(&mut stream, b'r', &size)
            }
            _ => Ok(()),
        };
        if sent.is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
    execute!(std::io::stdout(), terminal::LeaveAlternateScreen, crossterm::cursor::Show)?;
    terminal::disable_raw_mode()?;
    println!("{}", if detached { "Detached. The program is still running: `ptest attach` to return." } else { "The connection to the server closed." });
    Ok(())
}

// ------------------------------------------------------------------ server

struct Screen {
    parser: vt100::Parser,
    viewers: Vec<TcpStream>,
}

impl Screen {
    fn text(&self) -> String {
        self.parser.screen().contents().trim_end().to_string()
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.max(5), cols: cols.max(20), pixel_width: 0, pixel_height: 0 }
}

fn serve(breakaway: bool, program: Vec<String>) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = uuid::Uuid::new_v4().simple().to_string();

    let pair = native_pty_system().openpty(size(80, 24))?;
    let command = match program.split_first() {
        Some((first, rest)) => {
            let mut c = CommandBuilder::new(first);
            c.args(rest);
            c
        }
        None => {
            let mut c = CommandBuilder::new(std::env::current_exe()?);
            c.arg("counter");
            c
        }
    };
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let child_pid = child.process_id().unwrap_or(0);
    let mut killer = child.clone_killer();
    let master = Arc::new(Mutex::new(pair.master));
    let writer = Arc::new(Mutex::new(master.lock().unwrap().take_writer()?));
    let screen = Arc::new(Mutex::new(Screen { parser: vt100::Parser::new(24, 80, 1000), viewers: Vec::new() }));

    // Output is read all the time, viewer or not, so the program never blocks.
    let mut reader = master.lock().unwrap().try_clone_reader()?;
    let (output, replies) = (screen.clone(), writer.clone());
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let chunk = &buf[..n];
            let mut s = output.lock().unwrap();
            s.parser.process(chunk);
            // The console asks the terminal questions; with no window open,
            // the server has to answer them.
            let (row, col) = s.parser.screen().cursor_position();
            let mut answer = Vec::new();
            if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                answer.extend(format!("\x1b[{};{}R", row + 1, col + 1).into_bytes());
            }
            if chunk.windows(3).any(|w| w == b"\x1b[c") {
                answer.extend(b"\x1b[?62;22c");
            }
            s.viewers.retain_mut(|v| v.write_all(chunk).is_ok());
            drop(s);
            if !answer.is_empty() {
                let mut w = replies.lock().unwrap();
                let _ = w.write_all(&answer).and_then(|()| w.flush());
            }
        }
    });

    std::thread::spawn(move || {
        let _ = child.wait();
        eprintln!("the program ended; server exiting");
        let _ = std::fs::remove_file(state_file());
        std::process::exit(0);
    });

    std::fs::create_dir_all(state_dir())?;
    std::fs::write(state_file(), format!("{port} {token} {} {}", std::process::id(), if breakaway { "yes" } else { "no" }))?;
    let started = Instant::now();

    for stream in listener.incoming().flatten() {
        let (screen, master, writer, token) = (screen.clone(), master.clone(), writer.clone(), token.clone());
        let mut stream = stream;
        let Some(hello) = read_line(&mut stream) else { continue };
        let words: Vec<&str> = hello.split_whitespace().collect();
        let [given, command, cols, rows] = words[..] else { continue };
        if given != token {
            continue;
        }
        match command {
            "status" => {
                let s = screen.lock().unwrap();
                let _ = write!(
                    stream,
                    "server pid {} · program pid {child_pid} · up {}s · viewers {}\n--- its screen now ---\n{}\n----------------------\n",
                    std::process::id(),
                    started.elapsed().as_secs(),
                    s.viewers.len(),
                    s.text()
                );
            }
            "stop" => {
                let _ = killer.kill();
                let _ = std::fs::remove_file(state_file());
                let _ = writeln!(stream, "Stopped the program and the server.");
                drop(stream);
                std::thread::sleep(Duration::from_millis(300));
                std::process::exit(0);
            }
            "attach" => {
                let size = size(cols.parse().unwrap_or(80), rows.parse().unwrap_or(24));
                std::thread::spawn(move || viewer(stream, size, screen, master, writer));
            }
            _ => {}
        }
    }
    Ok(())
}

fn read_line(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < 200 {
        stream.read_exact(&mut byte).ok()?;
        if byte[0] == b'\n' {
            stream.set_read_timeout(None).ok()?;
            return String::from_utf8(line).ok();
        }
        line.push(byte[0]);
    }
    None
}

type Master = Arc<Mutex<Box<dyn portable_pty::MasterPty + Send>>>;
type Input = Arc<Mutex<Box<dyn Write + Send>>>;

fn resize(screen: &Mutex<Screen>, master: &Master, to: PtySize) {
    screen.lock().unwrap().parser.set_size(to.rows, to.cols);
    let _ = master.lock().unwrap().resize(to);
}

fn viewer(mut stream: TcpStream, to: PtySize, screen: Arc<Mutex<Screen>>, master: Master, writer: Input) {
    resize(&screen, &master, to);
    {
        // The picture so far, then live output: both under one lock, so
        // nothing falls between them.
        let mut s = screen.lock().unwrap();
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let mut picture = Vec::new();
        if s.parser.screen().alternate_screen() {
            picture.extend(b"\x1b[?1049h");
        }
        picture.extend(b"\x1b[2J\x1b[H");
        picture.extend(s.parser.screen().contents_formatted());
        let Ok(copy) = stream.try_clone() else { return };
        if stream.write_all(&picture).is_err() {
            return;
        }
        s.viewers.push(copy);
    }
    let me = stream.peer_addr().ok();
    let mut head = [0u8; 3];
    while stream.read_exact(&mut head).is_ok() {
        let mut data = vec![0u8; u16::from_le_bytes([head[1], head[2]]) as usize];
        if stream.read_exact(&mut data).is_err() {
            break;
        }
        match (head[0], &data[..]) {
            (b'i', bytes) => {
                let mut w = writer.lock().unwrap();
                let _ = w.write_all(bytes).and_then(|()| w.flush());
            }
            (b'r', &[a, b, c, d]) => resize(&screen, &master, size(u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]))),
            _ => {}
        }
    }
    // The window may have been closed without a goodbye.
    screen.lock().unwrap().viewers.retain(|v| v.peer_addr().ok() != me);
}

// ----------------------------------------------------------------- counter

/// The stand-in program: a full-screen counter that shows what would give a
/// restart away (its process id and run id) and what it was typed.
fn counter() -> Result<()> {
    let run = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let started = Instant::now();
    let mut typed = String::new();
    let mut out = std::io::stdout();
    terminal::enable_raw_mode()?;
    execute!(out, terminal::EnterAlternateScreen)?;
    loop {
        let (cols, rows) = terminal::size()?;
        queue!(out, terminal::Clear(terminal::ClearType::All), crossterm::cursor::MoveTo(0, 0))?;
        write!(
            out,
            "COUNT {}\r\nprocess {} · run {run}\r\nsize {cols}x{rows}\r\ntyped: {typed}\r\n\r\nCtrl+Q leaves the viewer; the count goes on.",
            started.elapsed().as_secs(),
            std::process::id()
        )?;
        queue!(out, crossterm::cursor::MoveTo(0, rows.saturating_sub(1)))?;
        write!(out, "[bottom row of {cols}x{rows}]")?;
        out.flush()?;
        // Redraw on the next second, or at once for input and resizes.
        let until_next = 1000 - started.elapsed().subsec_millis() as u64;
        if event::poll(Duration::from_millis(until_next))? {
            if let Event::Key(k) = event::read()? {
                if k.kind != KeyEventKind::Release {
                    match k.code {
                        KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => typed.push(c),
                        KeyCode::Backspace => {
                            typed.pop();
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}
