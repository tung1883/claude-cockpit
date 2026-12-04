use super::*;
use crate::repomap::scan;
use std::path::PathBuf;

fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("umbr-docs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in [
        ("Cargo.toml", "[package]\nname = \"k\"\n"),
        ("src/lib.rs", "pub mod a;\npub mod store;\n"),
        ("src/a.rs", "use crate::store::disk::Disk;\npub struct Tree<'a> { pub nodes: Vec<Node>, pub root: Option<Node>, pub map: std::collections::HashMap<String, Node>, name: &'a str, d: Disk }\npub struct Node(pub u8);\npub enum Kind { A, B(Node) }\nimpl Tree<'_> { pub fn len(&self) -> usize { 0 } }\n"),
        ("src/store/mod.rs", "pub mod disk;\n"),
        ("src/store/disk.rs", "pub struct Disk;\nfn go() { crate::a::Node(1); }\n"),
    ] {
        let full = dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    crate::repomap::tests::git(&dir, &["init", "-q"]);
    dir
}

fn planned(root: &Path) -> Vec<Page> {
    plan(root, &scan(root).unwrap()).unwrap()
}

fn status<'a>(pages: &'a [Page], name: &str) -> &'a Page {
    pages.iter().find(|p| p.path.ends_with(&format!("/{name}"))).unwrap_or_else(|| panic!("{name}: {:?}", pages.iter().map(|p| &p.path).collect::<Vec<_>>()))
}

#[test]
fn pages_are_made_checked_and_updated_without_losing_what_a_person_wrote() {
    let root = repo("life");
    let first = planned(&root);
    assert!(first.iter().all(|p| p.status == Status::Missing));
    assert_eq!(write(&root, &first).unwrap().len(), first.len());
    assert!(planned(&root).iter().all(|p| p.status == Status::Current), "a fresh page is current");
    let page = root.join("docs/architecture/top.md");
    let text = std::fs::read_to_string(&page).unwrap();
    for expected in ["classDiagram", "+Vec~Node~ nodes", "+HashMap map", "+str name", "+u8", "+len()", "<<enumeration>>", "Tree --> \"*\" Node : nodes", "Tree --> \"0..1\" Node : root", "Kind --> Node : B"] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    let packages = std::fs::read_to_string(root.join("docs/architecture/packages.md")).unwrap();
    assert!(packages.contains("-->|"), "{packages}");

    // A person writes around the blocks, with Windows line endings.
    let edited = format!("{}\nMy own closing note.\n", text.replace("# (top)", "# The core\n\nWhy it exists.")).replace('\n', "\r\n");
    std::fs::write(&page, &edited).unwrap();
    assert_eq!(status(&planned(&root), "top.md").status, Status::Current, "their text does not make it outdated");
    // The code changes, and a module that had a block of its own goes.
    std::fs::write(root.join("src/a.rs"), "pub struct Fresh { pub count: u8 }\n").unwrap();
    let now = planned(&root);
    let top = status(&now, "top.md");
    assert_eq!(top.status, Status::Outdated);
    assert!(top.why.iter().any(|w| w == "classes: changed"), "{:?}", top.why);
    write(&root, &now).unwrap();
    let after = std::fs::read_to_string(&page).unwrap();
    assert!(after.contains("Why it exists.\r\n") && after.contains("My own closing note.\r\n") && after.contains("class Fresh") && !after.contains("class Tree"));
    assert!(!after.replace("\r\n", "").contains('\n'), "line endings kept");
    assert!(planned(&root).iter().all(|p| p.status == Status::Current));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn damaged_stray_and_meanwhile_changed_pages_are_left_alone() {
    let root = repo("care");
    write(&root, &planned(&root)).unwrap();
    let page = root.join("docs/architecture/packages.md");
    let good = std::fs::read_to_string(&page).unwrap();
    for damaged in [good.replace(END, ""), format!("{END}\n{good}"), good.replacen(END, "<!-- umbr:begin x -->", 1)] {
        std::fs::write(&page, &damaged).unwrap();
        let now = planned(&root);
        assert_eq!(status(&now, "packages.md").status, Status::Broken);
        write(&root, &now).unwrap();
        assert_eq!(std::fs::read_to_string(&page).unwrap(), damaged);
    }
    // Changed after the plan was made.
    std::fs::remove_file(&page).unwrap();
    let missing = planned(&root);
    std::fs::write(&page, "typed just now").unwrap();
    assert!(write(&root, &missing).is_err());
    assert_eq!(std::fs::read_to_string(&page).unwrap(), "typed just now");
    // A page without markers gains them below what is there.
    let now = planned(&root);
    assert!(status(&now, "packages.md").proposed.as_ref().unwrap().starts_with("typed just now\n\n<!-- umbr:begin packages -->"));
    std::fs::write(root.join("docs/architecture/old-area.md"), &good).unwrap();
    std::fs::write(root.join("docs/architecture/mine.md"), "just notes").unwrap();
    let now = planned(&root);
    assert_eq!(status(&now, "old-area.md").status, Status::Orphan);
    assert!(!now.iter().any(|p| p.path.ends_with("mine.md")));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn types_are_written_the_way_mermaid_takes_them() {
    for (rust, mermaid) in [("u8", "u8"), ("Vec<Node>", "Vec~Node~"), ("Option<Vec<Node>>", "Option"), ("std::collections::HashMap<String, u8>", "HashMap"), ("&'a str", "str"), ("&'static str", "str"), ("(u8, u8)", "u8u8"), ("[u8; 4]", "u84"), ("()", "value"), ("std::path::PathBuf", "PathBuf"), ("list[Item]", "list~Item~"), ("Item | None", "Item"), ("dict[str, int]", "dict"), ("Optional[Item]", "Optional~Item~"), ("List<Item>", "List~Item~"), ("Item[]", "Item"), ("cabc.Mapping[str, t.Any]", "Mapping"), ("t.Optional[Item]", "Optional~Item~"), ("java.util.List<Item>", "List~Item~"),
        // Go, C, C++ and Zig.
        ("*q.Reading", "Reading"), ("[]string", "string"), ("map[string]int", "map"), ("std::vector<Item>", "vector~Item~"), ("struct reading*", "reading"),
        ("unsigned int", "int"), ("std::string", "string"), ("[]const u8", "u8"), ("?*Node", "Node")] {
        assert_eq!(mermaid_type(rust), mermaid, "{rust}");
    }
    assert_eq!((slug("Sessions and transcripts"), slug("(top)"), slug("***")), ("sessions-and-transcripts".to_string(), "top".to_string(), "area".to_string()));
}

#[test]
fn blocks_marked_before_the_rename_are_still_read() {
    let page = "intro\n<!-- cockpit:begin a -->\nbody\n<!-- cockpit:end -->\nmid\n<!-- umbr:begin b -->\nmore\n<!-- umbr:end -->\n";
    let found: Vec<(String, String)> = parts(page).unwrap().into_iter().filter_map(|p| if let Part::Block(n, b) = p { Some((n, b)) } else { None }).collect();
    assert_eq!(found, [("a".to_string(), "body".to_string()), ("b".to_string(), "more".to_string())]);
}
