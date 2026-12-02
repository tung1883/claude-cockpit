//! Drives umbr's split view for real: the program runs in a pseudo-terminal,
//! its panes run a stand-in for Claude Code (examples/fake_claude), and the
//! tests type at it and read what it draws.
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ROWS: u16 = 40;
const COLS: u16 = 150;

struct Run {
    screen: Arc<Mutex<vt100::Parser>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
    data: PathBuf,
}

impl Run {
    /// Starts `umbr split-test <accounts>` with the accounts made fresh and
    /// `env` set for the panes' programs.
    fn start(name: &str, accounts: &[&str], env: &[(&str, &str)]) -> Run {
        let root = std::env::temp_dir().join(format!("umbr-e2e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (data, work) = (root.join("data"), root.join("work"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(data.join("profiles")).unwrap();
        let listed: serde_json::Map<String, serde_json::Value> = accounts
            .iter()
            .map(|a| (a.to_string(), serde_json::json!({"name": a, "createdAt": "2026-01-01T00:00:00Z"})))
            .collect();
        std::fs::write(data.join("profiles.json"), serde_json::json!({"profiles": listed}).to_string()).unwrap();
        for a in accounts {
            std::fs::create_dir_all(data.join("profiles").join(a)).unwrap();
        }
        let fake = Path::new(env!("CARGO_BIN_EXE_umbr")).parent().unwrap().join("examples").join("fake_claude.exe");
        assert!(fake.is_file(), "build the example first: {}", fake.display());

        let pair = native_pty_system().openpty(PtySize { rows: ROWS, cols: COLS, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_umbr"));
        cmd.arg("split-test");
        cmd.args(accounts);
        cmd.cwd(&work);
        cmd.env("TERM", "xterm-256color");
        cmd.env("CPIT_DATA_DIR", &data);
        cmd.env("CLAUDE_BIN", &fake);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let screen = Arc::new(Mutex::new(vt100::Parser::new(ROWS, COLS, 0)));
        {
            let (screen, writer) = (screen.clone(), writer.clone());
            std::thread::spawn(move || {
                // Kept alive with the reader: dropping it closes the console.
                let _master = pair.master;
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            // The program asks where the cursor is; a terminal answers.
                            if buf[..n].windows(4).any(|w| w == b"\x1b[6n") {
                                let mut w = writer.lock().unwrap();
                                let _ = w.write_all(b"\x1b[1;1R");
                                let _ = w.flush();
                            }
                            screen.lock().unwrap().process(&buf[..n]);
                        }
                    }
                }
            });
        }
        Run { screen, writer, child, data }
    }

    fn screen(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    fn send(&self, bytes: &[u8]) {
        let mut w = self.writer.lock().unwrap();
        w.write_all(bytes).unwrap();
        w.flush().unwrap();
    }

    /// Waits for `text` to be on screen; fails, showing the screen, if it is not.
    fn wait_for(&self, text: &str, secs: u64) {
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            if self.screen().contains(text) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("never saw {text:?}; the screen was:\n{}", self.screen());
    }

    /// Waits until `text` is not on screen.
    fn wait_until_gone(&self, text: &str, secs: u64) {
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            if !self.screen().contains(text) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{text:?} stayed; the screen was:\n{}", self.screen());
    }

    /// That `text` does not turn up within `secs`.
    fn never(&self, text: &str, secs: u64) {
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            assert!(!self.screen().contains(text), "unexpected {text:?}; the screen was:\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The id of the one session `account` has (the other account's pane
    /// makes its own, so this is for the account whose pane ended).
    fn only_session(&self, account: &str) -> String {
        let found = self.sessions(account);
        assert_eq!(found.len(), 1, "{found:?}");
        found[0].file_stem().unwrap().to_string_lossy().into_owned()
    }

    fn holds(&self, account: &str, id: &str) -> bool {
        self.sessions(account).iter().any(|f| f.file_stem().is_some_and(|s| s == id))
    }

    /// The account's session transcripts.
    fn sessions(&self, account: &str) -> Vec<PathBuf> {
        let dir = self.data.join("profiles").join(account).join("projects").join("proj");
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect()).unwrap_or_default();
        found.sort();
        found
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = std::fs::remove_dir_all(self.data.parent().unwrap_or(Path::new("")));
    }
}

#[test]
fn a_pane_that_ends_at_the_limit_offers_a_hand_off_and_resumes_in_the_other_account() {
    let run = Run::start("limit", &["alpha", "beta"], &[("FAKE_LIMIT", "alpha")]);
    // No quota reading was ever made: the screen's own words are what say it.
    run.wait_for("Copy session into", 20);
    run.send(b"\r");
    run.wait_for("READY beta resumed", 20);
    assert!(run.holds("beta", &run.only_session("alpha")), "the session was copied");
    run.wait_for("handed off from alpha to beta", 10);
}

#[test]
fn declining_the_hand_off_closes_the_pane() {
    let run = Run::start("decline", &["alpha", "beta"], &[("FAKE_LIMIT", "alpha")]);
    run.wait_for("Copy session into", 20);
    run.send(b"\x1b");
    run.wait_for("total 1", 10);
    assert!(!run.holds("beta", &run.only_session("alpha")), "nothing was copied");
    run.never("Copy session into", 2);
}

#[test]
fn a_pane_that_exits_without_a_limit_just_closes() {
    let run = Run::start("plain-exit", &["alpha", "beta"], &[("FAKE_EXIT", "alpha")]);
    run.wait_for("total 1", 20);
    run.never("Copy session into", 2);
}

#[test]
fn panes_show_their_number_and_account_and_alt_number_switches_to_one() {
    let run = Run::start("jump", &["alpha", "beta"], &[]);
    run.wait_for("READY beta fresh", 20);
    run.wait_for("1. claude 1 · alpha", 10);
    run.wait_for("2. claude 1 · beta", 10);
    // Alt+2, then typing: it lands in the second pane.
    run.send(b"\x1b2");
    std::thread::sleep(Duration::from_millis(300));
    run.send(b"hi\r");
    run.wait_for("GOT:beta:hi", 10);
    // Alt+1 back to the first.
    run.send(b"\x1b1");
    std::thread::sleep(Duration::from_millis(300));
    run.send(b"yo\r");
    run.wait_for("GOT:alpha:yo", 10);
}

/// Hands the first pane's session from alpha to beta, as at a limit, and
/// returns its id. Afterwards the focused pane is beta's, and alpha still
/// holds the session it started with.
fn handed_to_beta(run: &Run) -> String {
    run.wait_for("Copy session into", 20);
    let id = run.only_session("alpha");
    run.send(b"\r");
    run.wait_for("READY beta resumed", 20);
    assert!(run.holds("beta", &id));
    id
}

fn add_message(run: &Run, account: &str, id: &str, uuid: &str) {
    let file = run.sessions(account).into_iter().find(|f| f.file_stem().is_some_and(|s| s == id)).unwrap();
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str(&format!("{{\"type\":\"assistant\",\"uuid\":\"{uuid}\",\"message\":{{\"role\":\"assistant\",\"content\":\"more\"}}}}\n"));
    std::fs::write(file, text).unwrap();
}

fn ids_in(run: &Run, account: &str, id: &str) -> Vec<String> {
    let file = run.sessions(account).into_iter().find(|f| f.file_stem().is_some_and(|s| s == id)).unwrap();
    std::fs::read_to_string(file)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v["uuid"].as_str().map(str::to_string))
        .collect()
}

/// Hands the focused pane back to alpha: the leader key, then o, then the
/// first account in the list.
fn hand_back(run: &Run) {
    run.send(b"\x1c");
    std::thread::sleep(Duration::from_millis(200));
    run.send(b"o");
    run.wait_for("Copy session into", 10);
    run.send(b"\r");
}

const DOWN: &[u8] = b"\x1b[B";

#[test]
fn handing_back_a_session_that_went_on_asks_and_replaces_the_older_copy() {
    let run = Run::start("back-replace", &["alpha", "beta"], &[("FAKE_LIMIT", "alpha")]);
    let id = handed_to_beta(&run);
    add_message(&run, "beta", &id, "newer-1");
    hand_back(&run);
    run.wait_for("has an older copy of this session: this one is 1 message ahead", 10);
    // Cancel, Copy as new, Replace.
    run.send(DOWN);
    run.send(DOWN);
    run.send(b"\r");
    run.wait_for("READY alpha resumed", 20);
    assert_eq!(ids_in(&run, "alpha", &id).last().map(String::as_str), Some("newer-1"), "alpha has what beta went on with");
    let leftover = run.data.join("profiles").join("alpha").join("projects").join("proj").join(format!("{id}.jsonl.cpit-bak"));
    assert!(!leftover.exists(), "the old copy is not kept once the pane runs");
}

#[test]
fn handing_back_can_copy_as_new_and_leave_the_older_copy() {
    let run = Run::start("back-new", &["alpha", "beta"], &[("FAKE_LIMIT", "alpha")]);
    let id = handed_to_beta(&run);
    add_message(&run, "beta", &id, "newer-1");
    let before = ids_in(&run, "alpha", &id);
    hand_back(&run);
    run.wait_for("has an older copy", 10);
    run.send(DOWN); // Copy as new
    run.send(b"\r");
    run.wait_for("READY alpha resumed", 20);
    assert_eq!(ids_in(&run, "alpha", &id), before, "the one there is as it was");
    let fresh: Vec<_> = run.sessions("alpha").into_iter().filter(|f| f.file_stem().is_some_and(|s| s != id.as_str())).collect();
    assert!(fresh.iter().any(|f| std::fs::read_to_string(f).unwrap().contains("newer-1")), "a copy under a new id: {fresh:?}");
}

#[test]
fn cancelling_the_choice_changes_nothing_and_the_pane_stays() {
    let run = Run::start("back-cancel", &["alpha", "beta"], &[("FAKE_LIMIT", "alpha")]);
    let id = handed_to_beta(&run);
    add_message(&run, "beta", &id, "newer-1");
    let before = ids_in(&run, "alpha", &id);
    hand_back(&run);
    run.wait_for("has an older copy", 10);
    run.send(b"\r"); // Cancel is first
    run.wait_until_gone("has an older copy", 10);
    assert_eq!(ids_in(&run, "alpha", &id), before);
    run.never("READY alpha resumed", 2);
    run.wait_for("total 2", 5);
}

#[test]
fn a_copy_that_is_ahead_of_the_one_handed_back_is_said_so() {
    let run = Run::start("back-ahead", &["alpha", "beta"], &[("FAKE_LIMIT", "alpha")]);
    let id = handed_to_beta(&run);
    add_message(&run, "alpha", &id, "alpha-only");
    hand_back(&run);
    run.wait_for("has a newer copy of this session: it is 1 message ahead", 10);
}

#[test]
fn the_same_session_there_is_used_as_it_is() {
    let run = Run::start("back-same", &["alpha", "beta"], &[("FAKE_LIMIT", "alpha")]);
    let id = handed_to_beta(&run);
    hand_back(&run);
    run.wait_for("already has this session", 10);
    run.send(DOWN); // Use the one there
    run.send(b"\r");
    run.wait_for(&format!("READY alpha resumed {id}"), 20);
}
