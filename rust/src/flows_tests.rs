use super::*;

fn repo(name: &str) -> PathBuf {
    crate::repomap::tests::repo(
        &format!("flows-{name}"),
        &[("Cargo.toml", "[package]\nname = \"k\"\n"), ("src/lib.rs", "/// Doc.\npub fn copy(a: u8) -> u8 {\n    a\n}\n\npub fn open() {}\n"), ("web/a.js", "x\n")],
    )
}

const PAGE: &str = "# Hand off\n\nWords.\n\n```mermaid\nstateDiagram-v2\n    [*] --> checking\n    %% code: src/lib.rs#copy\n    checking --> copying : free\n    state copying {\n        [*] --> data\n        %% code: src/lib.rs#open, web/a.js\n        data --> [*] : copied\n    }\n    copying --> [*]\n```\n\n```mermaid\nflowchart LR\n    a --> b\n```\n";

fn put(root: &Path, text: &str) {
    std::fs::create_dir_all(root.join(FOLDER)).unwrap();
    std::fs::write(root.join(FOLDER).join("handoff.md"), text).unwrap();
}

fn seen(flow: &Flow) -> BTreeMap<String, Option<String>> {
    flow.links.iter().map(|l| (l.name.clone(), l.now.clone())).collect()
}

#[test]
fn a_state_diagram_is_read_with_its_groups_ends_and_links() {
    let (d, loose) = read_diagram("%% code: x.rs\nstateDiagram-v2\n  direction LR\n  state \"Being checked\" as checking\n  [*] --> checking\n  %% code: a.rs#f b.rs\n  checking --> copying: it is: free\n  state copying {\n    [*] --> data\n  }\n  copying --> [*]\n  note right of data : hm\n  %% code: tail.rs\n").unwrap();
    assert_eq!(d.kind, Kind::State);
    assert_eq!(d.boxes.iter().map(|b| (b.id.as_str(), b.label.as_str(), b.group.as_deref())).collect::<Vec<_>>(), [
        ("checking", "Being checked", None), ("start:", "start:", None), ("copying", "copying", None), ("start:copying", "start:copying", Some("copying")), ("data", "data", Some("copying")), ("end:", "end:", None)
    ]);
    assert_eq!(d.steps[1], Step { from: "checking".into(), to: "copying".into(), text: "it is: free".into(), dashed: false, code: vec!["a.rs#f".into(), "b.rs".into()], line: 6, code_lines: vec![5], arrow: "-->".into() });
    assert_eq!((d.header, d.close, d.boxes[0].line, d.boxes[2].line), (1, 13, Some(3), None));
    assert_eq!(d.unread, ["note right of data : hm"]);
    assert_eq!(loose, ["x.rs", "tail.rs"]);
    assert!(read_diagram("flowchart LR\n a-->b").is_none() && read_diagram("").is_none());
}

#[test]
fn a_sequence_diagram_is_read_with_frames_notes_and_arrow_kinds() {
    let (d, _) = read_diagram("sequenceDiagram\n autonumber\n participant u as The user\n %% code: a.rs\n u->>app: go: now\n alt it fails\n  app-->>u: no\n else\n  app-x+worker: stop\n end\n Note over u, app: both\n worker-)u: later\n box what\n u~>app: odd\n").unwrap();
    assert_eq!(d.boxes.iter().map(|b| (b.id.as_str(), b.label.as_str())).collect::<Vec<_>>(), [("u", "The user"), ("app", "app"), ("worker", "worker")]);
    assert_eq!(d.steps.iter().map(|s| (s.from.as_str(), s.to.as_str(), s.text.as_str(), s.dashed)).collect::<Vec<_>>(),
        [("u", "app", "go: now", false), ("app", "u", "no", true), ("app", "worker", "stop", false), ("worker", "u", "later", false)]);
    assert_eq!(d.steps[0].code, ["a.rs"]);
    assert_eq!(d.steps.iter().map(|s| (s.line, s.arrow.as_str())).collect::<Vec<_>>(), [(4, "->>"), (6, "-->>"), (8, "-x"), (11, "-)")]);
    assert_eq!(d.boxes[0].line, Some(2));
    assert_eq!(d.rows.len(), 4 + 3 + 1);
    assert_eq!(d.unread, ["box what", "u~>app: odd"]);
}

#[test]
fn a_page_is_draft_until_reviewed_and_flagged_when_code_or_diagram_changes() {
    let root = repo("life");
    put(&root, &PAGE.replace('\n', "\r\n"));
    let flow = get(&root, "handoff").unwrap();
    assert_eq!((flow.title.as_str(), flow.status, flow.diagrams.len(), flow.unlinked_steps), ("Hand off", Status::Draft, 1, 3));
    assert_eq!(flow.links.iter().map(|l| (l.name.as_str(), l.state, l.line)).collect::<Vec<_>>(), [("src/lib.rs#copy", LinkState::New, 1), ("src/lib.rs#open", LinkState::New, 6), ("web/a.js", LinkState::New, 1)]);
    assert!(flow.links[0].excerpt.starts_with("/// Doc.\npub fn copy"), "{}", flow.links[0].excerpt);

    // Code changing between looking and marking is not accepted.
    std::fs::write(root.join("src/lib.rs"), "pub fn copy(a: u8) -> u8 { a + 1 }\npub fn open() {}\n").unwrap();
    assert!(mark_reviewed(&root, "handoff", &flow.diagram_hash, &seen(&flow)).is_err());
    let flow = get(&root, "handoff").unwrap();
    mark_reviewed(&root, "handoff", &flow.diagram_hash, &seen(&flow)).unwrap();
    let reviewed = get(&root, "handoff").unwrap();
    assert_eq!(reviewed.status, Status::Reviewed, "{:?}", reviewed.why);
    let raw = std::fs::read_to_string(root.join(FOLDER).join("handoff.md")).unwrap();
    assert!(raw.contains("Words.\r\n") && raw.matches(RECORD).count() == 1 && !raw.replace("\r\n", "").contains('\n'));
    // Marking again keeps one record.
    mark_reviewed(&root, "handoff", &reviewed.diagram_hash, &seen(&reviewed)).unwrap();
    assert_eq!(std::fs::read_to_string(root.join(FOLDER).join("handoff.md")).unwrap().matches(RECORD).count(), 1);

    // Comments in the code do not matter; the code does.
    std::fs::write(root.join("src/lib.rs"), "// why\npub fn copy(a: u8) -> u8 { a + 1 }\npub fn open() {}\n").unwrap();
    assert_eq!(get(&root, "handoff").unwrap().status, Status::Reviewed);
    std::fs::write(root.join("src/lib.rs"), "pub fn copy(a: u8) -> u8 { a + 2 }\npub fn open() {}\n").unwrap();
    let changed = get(&root, "handoff").unwrap();
    assert_eq!((changed.status, changed.why.as_slice()), (Status::CodeChanged, ["src/lib.rs#copy".to_string()].as_slice()));

    // Words around the diagram may change freely; the diagram may not.
    save(&root, "handoff", &changed.text.replace("Words.", "Other words."), &changed.version).unwrap();
    assert_eq!(get(&root, "handoff").unwrap().status, Status::CodeChanged);
    let now = get(&root, "handoff").unwrap();
    save(&root, "handoff", &now.text.replace(": copied", ": all copied"), &now.version).unwrap();
    assert_eq!(get(&root, "handoff").unwrap().status, Status::DiagramChanged);
    assert!(save(&root, "handoff", "x", &now.version).is_err(), "not over a page changed since");

    std::fs::write(root.join("src/lib.rs"), "pub fn open() {}\n").unwrap();
    let broken = get(&root, "handoff").unwrap();
    assert_eq!(broken.status, Status::Broken);
    assert!(mark_reviewed(&root, "handoff", &broken.diagram_hash, &seen(&broken)).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn line_numbers_are_the_pages_and_a_plain_state_is_declared() {
    let root = repo("lines");
    put(&root, "# T\n\n```mermaid\nstateDiagram-v2\n    state waiting\n    %% code: src/lib.rs#copy\n    waiting --> done : go\n```\n\n```mermaid\nsequenceDiagram\n    a-->b: dotted\n```\n");
    let flow = get(&root, "handoff").unwrap();
    let (states, seq) = (&flow.diagrams[0], &flow.diagrams[1]);
    assert_eq!((states.header, states.close, states.boxes[0].line), (3, 7, Some(4)));
    assert_eq!((states.steps[0].line, states.steps[0].code_lines.as_slice()), (6, [5].as_slice()));
    assert!(states.unread.is_empty());
    assert_eq!((seq.header, seq.close, seq.steps[0].line, seq.steps[0].dashed), (10, 12, 11, true));
    let lines: Vec<&str> = flow.text.lines().collect();
    assert_eq!(lines[states.steps[0].line].trim(), "waiting --> done : go");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_layout_is_kept_per_diagram_and_can_be_forgotten() {
    let root = repo("layout");
    assert!(layouts(&root).is_empty());
    save_layout(&root, "hand-off", 0, Some(Positions::from([("checking".to_string(), [10.4, 20.0]), ("start:".to_string(), [0.0, 0.0])]))).unwrap();
    save_layout(&root, "hand-off", 1, Some(Positions::from([("app".to_string(), [5.0, 5.0])]))).unwrap();
    assert_eq!(layouts(&root)["hand-off"]["0"]["checking"], [10.0, 20.0]);
    save_layout(&root, "hand-off", 0, None).unwrap();
    assert_eq!(layouts(&root)["hand-off"].keys().collect::<Vec<_>>(), ["1"]);
    assert!(save_layout(&root, "hand-off", 0, Some(Positions::from([("x".to_string(), [f64::NAN, 0.0])]))).is_err());
    assert!(save_layout(&root, "../x", 0, None).is_err());
    // What else the file holds stays; a broken file is not written over.
    let text = std::fs::read_to_string(root.join(LAYOUT_FILE)).unwrap().replacen('{', "{\n  \"mine\": 1,", 1);
    std::fs::write(root.join(LAYOUT_FILE), &text).unwrap();
    save_layout(&root, "other", 0, Some(Positions::from([("a".to_string(), [1.0, 1.0])]))).unwrap();
    assert!(std::fs::read_to_string(root.join(LAYOUT_FILE)).unwrap().contains("\"mine\": 1"));
    std::fs::write(root.join(LAYOUT_FILE), "{ broken").unwrap();
    assert!(save_layout(&root, "other", 0, None).is_err() && layouts(&root).is_empty());
    assert_eq!(std::fs::read_to_string(root.join(LAYOUT_FILE)).unwrap(), "{ broken");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pages_are_started_listed_and_kept_inside_the_repository() {
    let root = repo("make");
    assert!(list(&root).unwrap().is_empty());
    for kind in [Kind::State, Kind::Sequence] {
        let name = if kind == Kind::State { "log-in" } else { "send-mail" };
        create(&root, name, kind).unwrap();
        let flow = get(&root, name).unwrap();
        // The example's link leads nowhere until it is replaced.
        assert_eq!((flow.status, flow.diagrams[0].kind), (Status::Broken, kind));
        assert!(flow.diagrams[0].unread.is_empty() && !flow.diagrams[0].steps.is_empty());
    }
    assert!(create(&root, "log-in", Kind::State).is_err());
    for bad in ["../x", "A", "a b", "", "a/b"] {
        assert!(create(&root, bad, Kind::State).is_err() && get(&root, bad).is_err(), "{bad}");
    }
    assert_eq!(titles(&root), [("log-in".to_string(), "Log in".to_string()), ("send-mail".to_string(), "Send mail".to_string())]);
    put(&root, "# Broken\n\n```mermaid\nstateDiagram-v2\n");
    assert_eq!(get(&root, "handoff").unwrap().status, Status::Broken);
    put(&root, "# Nothing\n");
    assert_eq!(get(&root, "handoff").unwrap().status, Status::Broken);
    put(&root, "```mermaid\nstateDiagram-v2\n%% code: ../../secret.txt\na --> b\n```\n");
    let escape = get(&root, "handoff").unwrap();
    assert_eq!((escape.status, escape.links[0].excerpt.as_str()), (Status::Broken, ""));
    let prompt = agent_prompt(&escape);
    assert!(prompt.contains("docs/architecture/flows/handoff.md") && prompt.contains("only a person marks a page reviewed"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_review_recorded_before_the_rename_is_still_read() {
    let body = r#"{"diagrams":"d","code":{"a":"b"}}"#;
    for mark in ["umbr", "cockpit"] {
        let page = format!("# page\n\n<!-- {mark}:flow-reviewed {body} -->\n");
        let record = record_of(&page).unwrap_or_else(|| panic!("{mark}"));
        assert_eq!(record.diagrams, "d");
    }
}
