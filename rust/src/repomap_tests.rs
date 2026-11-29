use super::*;

/// A throwaway git repository holding `files`.
#[test]
fn areas_are_shown_in_the_order_kept_for_them() {
    let root = repo("order", &[("a/x.rs", ""), ("b/y.rs", ""), ("c/z.js", "x\n"), ("Cargo.toml", "[package]\nname = \"k\"\n"), ("src/lib.rs", "")]);
    let before = scan(&root).unwrap().areas;
    save_order(&root, &["c".to_string(), "gone".to_string()]).unwrap();
    let map = scan(&root).unwrap();
    assert_eq!(map.areas.first().map(String::as_str), Some("c"));
    assert!(map.areas_ordered && !map.areas_chosen);
    // Areas named in the file keep their names and paths.
    std::fs::write(root.join(AREAS_FILE), "{\"areas\":[{\"name\":\"Web\",\"paths\":[\"c/\"]}],\"order\":[\"(top)\"]}").unwrap();
    save_order(&root, &["Web".to_string()]).unwrap();
    let text = std::fs::read_to_string(root.join(AREAS_FILE)).unwrap();
    assert!(text.contains("\"paths\"") && scan(&root).unwrap().areas[0] == "Web");
    save_order(&root, &[]).unwrap();
    assert!(!scan(&root).unwrap().areas_ordered);
    std::fs::write(root.join(AREAS_FILE), "{ broken").unwrap();
    assert!(save_order(&root, &["c".to_string()]).is_err());
    let _ = before;
    let _ = std::fs::remove_dir_all(&root);
}

pub(crate) fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cockpit-map-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let full = dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-qm", "start"]);
    dir
}

pub(crate) fn git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false"]).args(args).output().unwrap().status.success();
    assert!(ok, "git {args:?}");
}

fn uses<'a>(map: &'a RepoMap, id: &str) -> Vec<&'a str> {
    map.modules.iter().find(|m| m.id == id).unwrap_or_else(|| panic!("{id}")).uses.keys().map(String::as_str).collect()
}

#[test]
fn rust_references_are_followed_however_they_are_written() {
    let root = repo(
        "rust",
        &[
            ("core/Cargo.toml", "[package]\nname = \"my-core\"\n[dependencies]\nname = \"x\"\n"),
            ("core/src/lib.rs", "pub mod a;\npub mod b;\npub mod c;\npub mod deep;\npub fn at_root() {}\nfn go() { a::run(); }\n"),
            ("core/src/a.rs", "use crate::{b, deep::inner::Thing};\nuse std::collections::HashMap;\npub fn run() { b::help(); let x: Option<Thing> = None; println!(\"{}\", crate::c::name(1)); crate::at_root(); }\n#[cfg(test)]\nmod tests { fn t() { crate::c::only_in_tests(); } }\n"),
            ("core/src/b.rs", "use super::c as see;\n// crate::a::commented();\npub fn help() { see::name(2); let s = \"crate::a::in_a_string\"; }\n"),
            ("core/src/c.rs", "pub fn name(_: u8) -> &'static str { \"c\" }\n"),
            ("core/src/deep/mod.rs", "pub mod inner;\n"),
            ("core/src/deep/inner.rs", "pub struct Thing;\nfn up() { super::super::c::name(3); }\n"),
            ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
            ("app/src/main.rs", "mod host;\nuse my_core::a;\nfn main() { a::run(); host::start(); my_core::c::name(0); external::thing(); }\n"),
            ("app/src/host.rs", "pub fn start() {}\n"),
            ("core/examples/skip.rs", "fn main() {}\n"),
            ("core/src/e.rs", "#[cfg(test)]\n#[path = \"e_tests.rs\"]\nmod tests;\n#[cfg(test)]\nmod helpers;\n"),
            ("core/src/e_tests.rs", "fn t() { crate::c::name(1); }\n"),
            ("core/src/e/helpers.rs", "pub fn h() {}\n"),
        ],
    );
    let map = scan(&root).unwrap();
    assert_eq!(map.skipped, Vec::<String>::new());
    assert!(!map.modules.iter().any(|m| m.id.contains("examples") || m.id.contains("_tests") || m.id.contains("helpers")));
    assert_eq!(uses(&map, "core/src/lib.rs"), ["core/src/a.rs"]);
    assert_eq!(uses(&map, "core/src/a.rs"), ["core/src/b.rs", "core/src/c.rs", "core/src/deep/inner.rs", "core/src/lib.rs"]);
    assert_eq!(uses(&map, "core/src/b.rs"), ["core/src/c.rs"], "comments and strings are not code");
    assert_eq!(uses(&map, "core/src/deep/inner.rs"), ["core/src/c.rs"]);
    assert_eq!(uses(&map, "app/src/main.rs"), ["app/src/host.rs", "core/src/a.rs", "core/src/c.rs"]);
    assert_eq!(map.areas, ["app", "core", "core/src/deep"]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn scripts_are_linked_by_imports_shared_names_and_commands() {
    let root = repo(
        "js",
        &[
            ("web/page/app.js", "function drawAll() { drawTree(); invoke('open_thing', {}); }\nconst shared = 1;\n// drawGit()\n"),
            ("web/page/tree.js", "function drawTree() { const s = 'drawAll'; return shared + x.drawAll; }\n"),
            ("web/page/git.js", "function drawGit() {}\n"),
            ("web/lib/index.ts", "export * from './util';\nimport x from 'react';\n"),
            ("web/lib/util.ts", "export const a = 1;\n"),
            ("web/lib/main.ts", "import { a } from \"./index.js\";\n// import './util'\n"),
            ("web/node_modules/x/y.js", "export const b = 2;\n"),
            ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
            ("app/src/main.rs", "#[tauri::command]\nfn open_thing() {}\nfn main() {}\n"),
        ],
    );
    let map = scan(&root).unwrap();
    assert!(!map.modules.iter().any(|m| m.id.contains("node_modules")));
    assert_eq!(uses(&map, "web/page/app.js"), ["app/src/main.rs", "web/page/tree.js"]);
    assert_eq!(uses(&map, "web/page/tree.js"), ["web/page/app.js"], "`shared`, but not the string or the property");
    assert_eq!(uses(&map, "web/lib/index.ts"), ["web/lib/util.ts"]);
    assert_eq!(uses(&map, "web/lib/main.ts"), ["web/lib/index.ts"]);
    assert_eq!(map.loops, [["web/page/app.js", "web/page/tree.js"]]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn types_are_read_with_their_fields_methods_and_traits() {
    let root = repo(
        "types",
        &[
            ("Cargo.toml", "[package]\nname = \"k\"\n"),
            ("src/lib.rs", "pub struct Tree { pub nodes: Vec<Node>, count: std::collections::HashMap<String, usize> }\npub struct Node;\nenum Kind { A, B(Node) }\npub trait Walk { fn walk(&self); }\nimpl Walk for Tree { fn walk(&self) {} }\nimpl Tree { pub fn new() -> Self { todo!() } fn private(&self) {} }\n#[cfg(test)]\nstruct OnlyTests;\n"),
        ],
    );
    let map = scan(&root).unwrap();
    let types = &map.modules[0].types;
    assert_eq!(types.iter().map(|t| (t.name.as_str(), t.kind, t.public)).collect::<Vec<_>>(), [("Tree", "struct", true), ("Node", "struct", true), ("Kind", "enum", false), ("Walk", "trait", true)]);
    assert_eq!(types[0].fields[0].ty, "Vec<Node>");
    assert_eq!(types[0].fields[1].ty, "std::collections::HashMap<String, usize>");
    assert!(types[0].fields[0].mentions.contains(&"Node".to_string()));
    assert_eq!((types[0].methods.as_slice(), types[0].implements.as_slice(), types[0].line), (["new".to_string()].as_slice(), ["Walk".to_string()].as_slice(), 1));
    assert_eq!(types[2].variants, ["A", "B"]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn areas_can_be_chosen_and_long_chains_do_not_overflow() {
    let root = repo(
        "areas",
        &[
            ("Cargo.toml", "[package]\nname = \"k\"\n"),
            ("src/lib.rs", "mod a;\nmod b;\n"),
            ("src/a.rs", "fn x() {}\n"),
            ("src/b.rs", "fn x() {}\n"),
            (".cockpit/map.json", "{\"areas\":[{\"name\":\"Second\",\"paths\":[\"src/b.rs\"]},{\"name\":\"Empty\",\"paths\":[\"none/\"]}]}"),
        ],
    );
    let map = scan(&root).unwrap();
    assert_eq!(map.areas, ["Second", "(top)"]);
    assert!(map.areas_chosen);
    let chain: Vec<Module> = (0..50_000)
        .map(|i| Module { id: i.to_string(), name: String::new(), language: "rust", lines: 0, area: String::new(), uses: [(((i + 1) % 50_000).to_string(), 1)].into(), types: Vec::new() })
        .collect();
    assert_eq!(loops(&chain)[0].len(), 50_000);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_fingerprint_changes_with_the_code_and_nothing_else() {
    let root = repo("prints", &[("Cargo.toml", "[package]\nname = \"k\"\n"), ("src/lib.rs", ""), ("notes.md", "a\nb\n")]);
    let print = |source: &str, item: Option<&str>| {
        std::fs::write(root.join("src/lib.rs"), source).unwrap();
        fingerprint(&root, "src/lib.rs", item).unwrap()
    };
    let base = "pub struct S;\nimpl S { fn go(&self) -> u8 { 1 } }\nfn go() -> u8 { 2 }\n";
    let tidied = "/// Documented now.\npub struct S;\n\nimpl S {\n    // why\n    fn go(&self) -> u8 {\n        1\n    }\n}\nfn go() -> u8 { 2 }\n#[cfg(test)]\nmod tests {}\n";
    for item in [None, Some("S::go"), Some("go"), Some("S")] {
        assert_eq!(print(base, item), print(tidied, item), "{item:?}");
    }
    let changed = base.replace("{ 1 }", "{ 3 }");
    assert_ne!(print(base, Some("S::go")), print(&changed, Some("S::go")));
    assert_eq!(print(base, Some("S")), print(&changed, Some("S")), "another item did not change");
    assert_eq!(print(base, Some("gone")), None);
    assert!(print(base, None).is_some());
    std::fs::write(root.join("src/lib.rs"), "fn (").unwrap();
    assert!(fingerprint(&root, "src/lib.rs", None).is_err());
    assert_eq!(fingerprint(&root, "missing.rs", None).unwrap(), None);
    let unix = fingerprint(&root, "notes.md", None).unwrap();
    std::fs::write(root.join("notes.md"), "a\r\nb\r\n").unwrap();
    assert_eq!(fingerprint(&root, "notes.md", None).unwrap(), unix);
    assert!(fingerprint(&root, "notes.md", Some("x")).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn changes_cover_commits_and_uncommitted_work_in_every_checkout() {
    let root = repo("changes", &[("a.txt", "one\n"), ("b.txt", "one\n")]);
    git(&root, &["checkout", "-qb", "feature"]);
    std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    git(&root, &["commit", "-qam", "committed"]);
    std::fs::write(root.join("new.txt"), "x\ny\n").unwrap();
    let side = root.with_extension("side");
    let _ = std::fs::remove_dir_all(&side);
    git(&root, &["worktree", "add", "-q", "-b", "other", &side.display().to_string(), "main"]);
    std::fs::write(side.join("b.txt"), "changed\n").unwrap();
    let found = changes(&root).unwrap();
    assert_eq!(found.base, "main");
    let of = |branch: &str| found.checkouts.iter().find(|c| c.branch == branch).unwrap().files.clone();
    assert_eq!(of("feature"), [("a.txt".to_string(), (1, 0)), ("new.txt".to_string(), (2, 0))].into());
    assert_eq!(of("other"), [("b.txt".to_string(), (1, 1))].into());
    let _ = std::fs::remove_dir_all(&side);
    let _ = std::fs::remove_dir_all(&root);
}
