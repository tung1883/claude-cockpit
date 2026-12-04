use super::*;

fn host() -> crate::Host {
    // process numbers come round again, and what an earlier run approved must not count in this one
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| std::env::temp_dir().join(format!("umbr-rules-data-{}", uuid::Uuid::new_v4().simple())));
    crate::Host { data_dir: dir.clone(), drop_env: vec!["UMBR_REPOMAP_DROPPED".to_string()] }
}
use crate::repomap::tests::git;

fn repo(name: &str) -> PathBuf {
    crate::repomap::tests::repo(
        &format!("rules-{name}"),
        &[("Cargo.toml", "[package]\nname = \"k\"\n"), ("src/lib.rs", "pub fn keep() -> u8 { 1 }\npub fn other() {}\n"), ("notes.txt", "x\n")],
    )
}

fn rule(id: &str, links: &[(&str, Option<&str>)], test: Option<&str>) -> Rule {
    Rule {
        id: id.to_string(),
        text: "keep returns\n  one".to_string(),
        links: links.iter().map(|(path, item)| Link { path: path.to_string(), item: item.map(str::to_string), reviewed: None }).collect(),
        test: test.map(str::to_string),
        extra: Map::new(),
    }
}

fn one(root: &Path) -> RuleStatus {
    report(&host(), root).unwrap().rules.remove(0)
}

fn seen(status: &RuleStatus) -> BTreeMap<String, Option<String>> {
    status.links.iter().map(|l| (l.name.clone(), l.now.clone())).collect()
}

#[test]
fn commands_do_not_inherit_the_variables_the_program_names() {
    let root = repo("env");
    let command = if cfg!(windows) { "echo [%UMBR_REPOMAP_DROPPED%] [%UMBR_REPOMAP_KEPT%]" } else { "echo [$UMBR_REPOMAP_DROPPED] [$UMBR_REPOMAP_KEPT]" };
    std::env::set_var("UMBR_REPOMAP_DROPPED", "secret");
    std::env::set_var("UMBR_REPOMAP_KEPT", "plain");
    put(&root, rule("env", &[], Some(command))).unwrap();
    assert!(run(&host(), &root, "env", Duration::from_secs(60), &AtomicBool::new(false)).is_err(), "not approved yet");
    approve(&host(), &root, "env", command).unwrap();
    let output = run(&host(), &root, "env", Duration::from_secs(60), &AtomicBool::new(false)).unwrap().output;
    assert!(output.contains("plain") && !output.contains("secret"), "{output}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_rule_is_flagged_when_its_code_changes_and_not_otherwise() {
    let root = repo("flag");
    put(&root, rule("keeps", &[("src/lib.rs", Some("keep"))], None)).unwrap();
    let s = one(&root);
    assert_eq!((s.text.as_str(), s.links[0].state, s.attention), ("keep returns one", LinkState::Reviewed, false));
    // Another function, comments and layout: not this rule's business.
    std::fs::write(root.join("src/lib.rs"), "// note\npub fn keep() -> u8 {\n    1\n}\npub fn other() { println!(); }\n").unwrap();
    assert!(!one(&root).attention);
    std::fs::write(root.join("src/lib.rs"), "pub fn keep() -> u8 { 2 }\n").unwrap();
    let s = one(&root);
    assert_eq!((s.links[0].state, s.attention), (LinkState::Changed, true));
    // What was looked at is what gets reviewed.
    let looked = seen(&s);
    std::fs::write(root.join("src/lib.rs"), "pub fn keep() -> u8 { 3 }\n").unwrap();
    assert!(mark_reviewed(&root, "keeps", &looked).unwrap_err().to_string().contains("changed since you looked"));
    mark_reviewed(&root, "keeps", &seen(&one(&root))).unwrap();
    assert!(!one(&root).attention);
    // Editing a rule does not quietly review links it already had.
    std::fs::write(root.join("src/lib.rs"), "pub fn keep() -> u8 { 4 }\n").unwrap();
    let mut edited = rule("keeps", &[("src/lib.rs", Some("keep")), ("notes.txt", None)], None);
    edited.text = "new words".to_string();
    put(&root, edited).unwrap();
    assert_eq!(one(&root).links.iter().map(|l| l.state).collect::<Vec<_>>(), [LinkState::Changed, LinkState::Reviewed]);
    std::fs::write(root.join("src/lib.rs"), "pub fn renamed() {}\n").unwrap();
    assert_eq!(one(&root).links[0].state, LinkState::Missing);
    assert!(mark_reviewed(&root, "keeps", &seen(&one(&root))).is_err());
    delete(&root, "keeps").unwrap();
    assert!(report(&host(), &root).unwrap().rules.is_empty() && delete(&root, "keeps").is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn only_sensible_rules_are_taken_and_a_broken_file_is_not_overwritten() {
    let root = repo("file");
    for bad in [
        rule("Bad Id", &[], None),
        rule("up", &[("../x", None)], None),
        rule("abs", &[("/etc/passwd", None)], None),
        rule("drive", &[("C:/x", None)], None),
        rule("item", &[("src/lib.rs", Some("a b"))], None),
        rule("gone", &[("src/lib.rs", Some("nothing"))], None),
        rule("lines", &[], Some("a\nb")),
    ] {
        assert!(put(&root, bad.clone()).is_err(), "{}", bad.id);
    }
    assert!(!root.join(RULES_FILE).exists());
    std::fs::create_dir_all(root.join(".umbr")).unwrap();
    std::fs::write(root.join(RULES_FILE), "{\"rules\":[{\"id\":\"a\",\"text\":\"t\",\"owner\":\"me\"}],\"note\":1}").unwrap();
    put(&root, rule("a", &[], None)).unwrap();
    put(&root, rule("b", &[], None)).unwrap();
    let text = std::fs::read_to_string(root.join(RULES_FILE)).unwrap();
    assert!(text.contains("\"owner\": \"me\"") && text.contains("\"note\": 1"), "what else was written stays: {text}");
    for broken in ["{ nope", "{\"version\":2}", "{\"rules\":[{\"id\":\"a\",\"text\":\"t\"},{\"id\":\"a\",\"text\":\"t\"}]}", "{\"rules\":[{\"id\":\"x\",\"text\":\"t\",\"links\":[{\"path\":\"../../x\"}]}]}"] {
        std::fs::write(root.join(RULES_FILE), broken).unwrap();
        assert!(put(&root, rule("c", &[], None)).is_err() && report(&host(), &root).is_err(), "{broken}");
        assert_eq!(std::fs::read_to_string(root.join(RULES_FILE)).unwrap(), broken);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_test_runs_only_once_approved_and_says_which_code_it_ran_on() {
    let root = repo("run");
    // Succeeds while notes.txt says x.
    let command = if cfg!(windows) { "findstr /b x notes.txt" } else { "grep -x x notes.txt" };
    put(&root, rule("noted", &[("src/lib.rs", Some("keep"))], Some(command))).unwrap();
    let go = AtomicBool::new(false);
    let run_it = || run(&host(), &root, "noted", Duration::from_secs(60), &go);
    assert!(run_it().unwrap_err().to_string().contains("not been approved"));
    assert!(approve(&host(), &root, "noted", "something else").is_err());
    approve(&host(), &root, "noted", command).unwrap();
    let evidence = run_it().unwrap();
    assert_eq!((evidence.outcome, evidence.changed_during, evidence.no_tests), (Outcome::Passed, false, false), "{}", evidence.output);
    let s = one(&root);
    assert_eq!((s.approved, s.freshness, s.attention), (true, Some(Freshness::ThisCode), false));
    // Saving the rules file, as a review does, does not age the result.
    mark_reviewed(&root, "noted", &seen(&s)).unwrap();
    assert_eq!(one(&root).freshness, Some(Freshness::ThisCode));
    std::fs::write(root.join("extra.txt"), "new").unwrap();
    assert_eq!(one(&root).freshness, Some(Freshness::SameLinks));
    std::fs::write(root.join("src/lib.rs"), "pub fn keep() -> u8 { 9 }\n").unwrap();
    assert_eq!(one(&root).freshness, Some(Freshness::Stale));
    std::fs::write(root.join("notes.txt"), "y\n").unwrap();
    assert_eq!(run_it().unwrap().outcome, Outcome::Failed);
    assert!(one(&root).attention);
    // A command that changes is not the one approved.
    put(&root, rule("noted", &[("src/lib.rs", Some("keep"))], Some("echo different"))).unwrap();
    assert!(run_it().is_err());
    let s = one(&root);
    assert_eq!((s.approved, s.freshness), (false, Some(Freshness::OtherCommand)));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn code_changed_by_the_test_and_long_or_cancelled_runs_are_told_apart() {
    let root = repo("long");
    let writes = "echo changed> made.txt";
    put(&root, rule("writes", &[], Some(writes))).unwrap();
    approve(&host(), &root, "writes", writes).unwrap();
    let go = AtomicBool::new(false);
    assert!(run(&host(), &root, "writes", Duration::from_secs(60), &go).unwrap().changed_during);
    assert_eq!(one(&root).freshness, Some(Freshness::Unsure));
    let slow = if cfg!(windows) { "ping -n 30 127.0.0.1 >nul" } else { "sleep 30" };
    put(&root, rule("writes", &[], Some(slow))).unwrap();
    approve(&host(), &root, "writes", slow).unwrap();
    let started = Instant::now();
    assert_eq!(run(&host(), &root, "writes", Duration::from_millis(600), &go).unwrap().outcome, Outcome::Timeout);
    let cancel = AtomicBool::new(true);
    assert_eq!(run(&host(), &root, "writes", Duration::from_secs(60), &cancel).unwrap().outcome, Outcome::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(20), "what it started was ended too");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_checkout_that_changed_linked_code_is_named_and_one_merely_behind_is_not() {
    let root = repo("trees");
    let side = |name: &str| {
        let dir = root.with_extension(name);
        let _ = std::fs::remove_dir_all(&dir);
        git(&root, &["worktree", "add", "-q", "-b", name, &dir.display().to_string(), "main"]);
        dir
    };
    let (behind, busy) = (side("behind"), side("busy"));
    std::fs::write(root.join("src/lib.rs"), "pub fn keep() -> u8 { 5 }\npub fn other() {}\n").unwrap();
    git(&root, &["commit", "-qam", "main moves on"]);
    put(&root, rule("keeps", &[("src/lib.rs", Some("keep"))], None)).unwrap();
    assert!(one(&root).touched.is_empty(), "old code in a checkout is not a change");
    // It changes the file, but not the linked function: its `keep` is old, as
    // in the checkout that is behind.
    std::fs::write(busy.join("src/lib.rs"), "pub fn keep() -> u8 { 1 }\npub fn other() { todo!() }\n").unwrap();
    assert!(one(&root).touched.is_empty(), "another part of the file is not this rule's business");
    std::fs::write(busy.join("src/lib.rs"), "pub fn keep() -> u8 { 8 }\npub fn other() { todo!() }\n").unwrap();
    let s = one(&root);
    assert_eq!(s.touched.iter().map(|t| (t.branch.as_str(), t.links.clone())).collect::<Vec<_>>(), [("busy", vec!["src/lib.rs#keep".to_string()])]);
    assert!(s.attention);
    std::fs::write(busy.join("src/lib.rs"), "pub fn keep() -> u8 { 5 }\npub fn other() { todo!() }\n").unwrap();
    assert!(one(&root).touched.is_empty(), "same as reviewed");
    for dir in [behind, busy, root] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn output_that_shows_no_test_ran_is_noticed() {
    for none in ["running 0 tests\ntest result: ok. 0 passed; 0 failed; 164 filtered out", "===== no tests ran in 0.01s =====", "collected 0 items", "No tests found, exiting with code 0", "ok? [no test files]"] {
        assert!(ran_no_tests(none), "{none}");
    }
    for some in ["test result: ok. 0 passed; 0 failed\ntest result: ok. 3 passed; 0 failed", "5 passed in 0.2s", "all good", "?   a [no test files]\nok  \tb\t0.2s"] {
        assert!(!ran_no_tests(some), "{some}");
    }
    assert_eq!(tail(b"\x1b[32mgreen\x1b[0m\r\nnext"), "green\nnext");
}
