//! The languages the map parses with Tree-sitter: Python and Java here, Go,
//! C and C++, and Zig in their own files.
//!
//! Python: a reference is an import, found wherever it is in the file. A
//! module's name comes from its chain of packages (folders with
//! `__init__.py`); a plain folder of scripts imports its neighbours. A class's
//! fields are its annotated class attributes and what `__init__` sets on
//! `self`.
//!
//! Java: a reference is a use of a type, found through the file's imports and
//! its own package.
//!
//! Neither is run, so what is decided at run time is not seen: `importlib`,
//! reflection, dependency injection. Tests are left out of the map.
//!
//! An item a link names is `function`, `Class`, or `Class::method`; its
//! fingerprint is its syntax tree without comments (nor, in Python,
//! docstrings), so layout does not count, but in Python what is inside which
//! block does.

#[path = "treesit_c.rs"]
mod clike;
#[path = "treesit_go.rs"]
mod go;
#[path = "treesit_zig.rs"]
mod zig;

use crate::repomap::{Field, TypeInfo};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use tree_sitter::{Node, Parser, Tree};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lang {
    Python,
    Java,
    Go,
    /// C, and headers: a `.h` that does not read as C is read as C++.
    C,
    Cpp,
    Zig,
}

pub(crate) fn lang_of(path: &str) -> Option<Lang> {
    match path.rsplit_once('.')?.1 {
        "py" | "pyi" => Some(Lang::Python),
        "java" => Some(Lang::Java),
        "go" => Some(Lang::Go),
        "c" | "h" => Some(Lang::C),
        "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "ipp" | "tpp" => Some(Lang::Cpp),
        "zig" => Some(Lang::Zig),
        _ => None,
    }
}

/// Tests: the map is about the code they test.
pub(crate) fn is_test(path: &str) -> bool {
    let bounded = format!("/{path}");
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    match lang_of(path) {
        Some(Lang::Python) => bounded.contains("/tests/") || bounded.contains("/test/") || file.starts_with("test_") || file.ends_with("_test.py") || file == "conftest.py",
        Some(Lang::Java) => bounded.contains("/src/test/") || bounded.contains("/src/testFixtures/"),
        Some(Lang::Go) => file.ends_with("_test.go") || bounded.contains("/testdata/"),
        Some(Lang::C | Lang::Cpp) => {
            bounded.contains("/test/") || bounded.contains("/tests/") || bounded.contains("/testing/") || matches!(stem, "test" | "tests") || stem.starts_with("test_") || ["_test", "_tests", "_unittest"].iter().any(|s| stem.ends_with(s))
        }
        Some(Lang::Zig) => bounded.contains("/test/") || bounded.contains("/tests/") || stem.ends_with("_test"),
        None => false,
    }
}

/// A header that uses what only C++ has. The C grammar reads much of C++
/// without an error, `namespace x { … }` as an old-style function among it.
pub(crate) fn looks_cpp(text: &str) -> bool {
    static CPP: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    CPP.get_or_init(|| regex::Regex::new(r"(?m)^\s*(namespace\s+\w|template\s*<|class\s+\w+[^;]*\{|(public|private|protected)\s*:)|\w::\w").unwrap()).is_match(text)
}

pub(crate) fn parse(lang: Lang, text: &str) -> Option<Tree> {
    if lang == Lang::C && looks_cpp(text) {
        return parse(Lang::Cpp, text);
    }
    let mut parser = Parser::new();
    let language = match lang {
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::Java => tree_sitter_java::LANGUAGE.into(),
        Lang::Go => tree_sitter_go::LANGUAGE.into(),
        Lang::C => tree_sitter_c::LANGUAGE.into(),
        Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        Lang::Zig => tree_sitter_zig::LANGUAGE.into(),
    };
    parser.set_language(&language).ok()?;
    let tree = parser.parse(text, None)?;
    // A header written for C++.
    if lang == Lang::C && tree.root_node().has_error() {
        if let Some(cpp) = parse(Lang::Cpp, text).filter(|t| !t.root_node().has_error()) {
            return Some(cpp);
        }
    }
    Some(tree)
}

fn text<'a>(node: Node, src: &'a str) -> &'a str {
    &src[node.byte_range()]
}

/// Visits `top` and what is under it, without recursion: `enter` says whether
/// to go inside a node, and `leave` is called once its inside is done.
fn walk<'t>(top: Node<'t>, mut enter: impl FnMut(Node<'t>) -> bool, mut leave: impl FnMut(Node<'t>)) {
    let mut cursor = top.walk();
    'next: loop {
        let node = cursor.node();
        if enter(node) {
            if cursor.goto_first_child() {
                continue;
            }
            leave(node);
        }
        loop {
            if cursor.node() == top {
                break 'next;
            }
            if cursor.goto_next_sibling() {
                continue 'next;
            }
            if !cursor.goto_parent() {
                break 'next;
            }
            leave(cursor.node());
        }
    }
}

fn named<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn join(dir: &str, rest: &str) -> String {
    if dir.is_empty() { rest.to_string() } else { format!("{dir}/{rest}") }
}

/// `a/b/../c.h` as `a/c.h`; None when it climbs out of the repository.
fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Go's and Zig's rule for what other files may use: a capital letter.
fn exported_type(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

fn mentions(ty: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in ty.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| w.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')) {
        if !out.iter().any(|o| o == word) {
            out.push(word.to_string());
        }
    }
    out
}

fn field(name: &str, ty: &str) -> Field {
    Field { name: name.to_string(), ty: ty.to_string(), mentions: mentions(ty) }
}

/// The last part of a dotted or generic name: `a.b.C[T]` is `C`.
fn simple(name: &str) -> String {
    let plain = name.split(['[', '<', '(']).next().unwrap_or(name).trim();
    plain.rsplit('.').next().unwrap_or(plain).to_string()
}

/// What the map learns from one file.
pub(crate) struct Read {
    pub uses: BTreeMap<String, usize>,
    pub types: Vec<TypeInfo>,
    /// Set when the parser had to skip over something it could not read.
    pub rough: bool,
}

// ------------------------------------------------------------------ Python

/// A Python definition, through its decorators.
fn python_definition(node: Node) -> Option<Node> {
    match node.kind() {
        "class_definition" | "function_definition" => Some(node),
        "decorated_definition" => node.child_by_field_name("definition"),
        _ => None,
    }
}

fn python_name(node: Node, src: &str) -> String {
    python_definition(node).and_then(|d| d.child_by_field_name("name")).map(|n| text(n, src).to_string()).unwrap_or_default()
}

fn python_class(node: Node, src: &str) -> Option<TypeInfo> {
    let class = python_definition(node).filter(|d| d.kind() == "class_definition")?;
    let name = text(class.child_by_field_name("name")?, src).to_string();
    let bases: Vec<String> = class
        .child_by_field_name("superclasses")
        .map(|list| named(list).into_iter().filter(|b| b.kind() != "keyword_argument" && b.kind() != "comment").map(|b| text(b, src).to_string()).filter(|b| b != "object").collect())
        .unwrap_or_default();
    let base_names: Vec<String> = bases.iter().map(|b| simple(b)).collect();
    let is_enum = base_names.iter().any(|b| matches!(b.as_str(), "Enum" | "IntEnum" | "StrEnum" | "Flag" | "IntFlag"));
    let kind = if is_enum {
        "enum"
    } else if base_names.iter().any(|b| b == "Protocol") {
        "interface"
    } else {
        "class"
    };
    let mut info = TypeInfo { name: name.clone(), kind, public: !name.starts_with('_'), line: node.start_position().row + 1, fields: Vec::new(), variants: Vec::new(), methods: Vec::new(), implements: base_names };
    let Some(body) = class.child_by_field_name("body") else { return Some(info) };
    let add = |info: &mut TypeInfo, name: &str, ty: &str| {
        if !info.fields.iter().any(|f| f.name == name) {
            info.fields.push(field(name, ty));
        }
    };
    for statement in named(body) {
        if let Some(assign) = (statement.kind() == "expression_statement").then(|| named(statement).into_iter().next()).flatten().filter(|a| a.kind() == "assignment") {
            let Some(left) = assign.child_by_field_name("left").filter(|l| l.kind() == "identifier") else { continue };
            let target = text(left, src);
            if is_enum {
                if !target.starts_with('_') {
                    info.variants.push(target.to_string());
                }
            } else if let Some(ty) = assign.child_by_field_name("type") {
                add(&mut info, target, text(ty, src));
            }
            continue;
        }
        let Some(def) = python_definition(statement).filter(|d| d.kind() == "function_definition") else { continue };
        let method = python_name(statement, src);
        if method == "__init__" {
            // What it sets on `self`, anywhere inside it.
            walk(
                def,
                |n| {
                    if n.kind() == "assignment" {
                        if let Some(left) = n.child_by_field_name("left").filter(|l| l.kind() == "attribute") {
                            let on_self = left.child_by_field_name("object").is_some_and(|o| text(o, src) == "self");
                            if let (true, Some(attr)) = (on_self, left.child_by_field_name("attribute")) {
                                let ty = n.child_by_field_name("type").map_or("", |t| text(t, src));
                                add(&mut info, text(attr, src), ty);
                            }
                        }
                    }
                    // Not into functions defined inside it.
                    n == def || n.kind() != "function_definition"
                },
                |_| {},
            );
        } else if !method.starts_with('_') && !info.methods.contains(&method) {
            info.methods.push(method);
        }
    }
    Some(info)
}

/// The names a Python module goes by: through its packages, and from the top
/// of the repository (for folders without `__init__.py`).
fn python_names(path: &str, known: &BTreeSet<&str>) -> Vec<String> {
    let stem = path.rsplit('/').next().unwrap_or(path);
    let stem = stem.strip_suffix(".pyi").or_else(|| stem.strip_suffix(".py")).unwrap_or(stem);
    let mut parts: Vec<&str> = if stem == "__init__" { Vec::new() } else { vec![stem] };
    let mut dir = folder(path);
    while !dir.is_empty() && known.contains(join(dir, "__init__.py").as_str()) {
        let (above, name) = dir.rsplit_once('/').unwrap_or(("", dir));
        parts.insert(0, name);
        dir = above;
    }
    let mut out = Vec::new();
    if !parts.is_empty() {
        out.push(parts.join("."));
    }
    let whole = path.strip_suffix(".pyi").or_else(|| path.strip_suffix(".py")).unwrap_or(path);
    let whole = whole.strip_suffix("/__init__").unwrap_or(whole).replace('/', ".");
    for name in [whole.clone(), whole.strip_prefix("src.").unwrap_or(&whole).to_string()] {
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

struct PythonIndex<'a> {
    known: BTreeSet<&'a str>,
    /// Dotted name to the files going by it.
    names: HashMap<String, Vec<&'a str>>,
}

impl<'a> PythonIndex<'a> {
    fn new(files: impl Iterator<Item = &'a str>) -> PythonIndex<'a> {
        let known: BTreeSet<&str> = files.collect();
        let mut names: HashMap<String, Vec<&str>> = HashMap::new();
        for file in &known {
            for name in python_names(file, &known) {
                let list = names.entry(name).or_default();
                if !list.contains(file) {
                    list.push(file);
                }
            }
        }
        PythonIndex { known, names }
    }

    /// The module file or package in `dir` called `name`.
    fn in_folder(&self, dir: &str, dotted: &str) -> Option<String> {
        let base = join(dir, &dotted.replace('.', "/"));
        [format!("{base}.py"), format!("{base}/__init__.py"), format!("{base}.pyi"), format!("{base}/__init__.pyi")].into_iter().find(|f| self.known.contains(f.as_str()))
    }

    /// The file an absolute module name means, seen from `from`.
    fn absolute(&self, from: &str, dotted: &str) -> Option<String> {
        // A script's neighbour, as when it is run from its own folder.
        if !dotted.contains('.') {
            if let Some(found) = self.in_folder(folder(from), dotted) {
                return Some(found);
            }
        }
        match self.names.get(dotted).map(Vec::as_slice) {
            Some([one]) => Some(one.to_string()),
            _ => None,
        }
    }

    /// The deepest module of `dotted` that is in the repository.
    fn deepest(&self, from: &str, dotted: &str) -> Option<String> {
        let parts: Vec<&str> = dotted.split('.').collect();
        (1..=parts.len()).rev().find_map(|n| self.absolute(from, &parts[..n].join(".")))
    }
}

fn python_imports(from: &str, root: Node, src: &str, index: &PythonIndex, uses: &mut BTreeMap<String, usize>) {
    let mut found: Vec<String> = Vec::new();
    walk(
        root,
        |n| {
            match n.kind() {
                "import_statement" => {
                    let mut cursor = n.walk();
                    for name in n.children_by_field_name("name", &mut cursor) {
                        let dotted = if name.kind() == "aliased_import" { name.child_by_field_name("name").map_or("", |d| text(d, src)) } else { text(name, src) };
                        found.extend(index.deepest(from, dotted));
                    }
                }
                "import_from_statement" => {
                    let Some(module) = n.child_by_field_name("module_name") else { return false };
                    let mut cursor = n.walk();
                    let names: Vec<String> = n
                        .children_by_field_name("name", &mut cursor)
                        .map(|name| if name.kind() == "aliased_import" { name.child_by_field_name("name").map_or("", |d| text(d, src)) } else { text(name, src) }.to_string())
                        .collect();
                    if module.kind() == "relative_import" {
                        let dots = named(module).into_iter().find(|c| c.kind() == "import_prefix").map_or(1, |p| text(p, src).len());
                        let mut dir = folder(from).to_string();
                        for _ in 1..dots {
                            dir = folder(&dir).to_string();
                        }
                        let below = named(module).into_iter().find(|c| c.kind() == "dotted_name").map(|d| text(d, src).to_string());
                        let base = below.as_ref().map(|b| join(&dir, &b.replace('.', "/"))).unwrap_or(dir.clone());
                        let module_file = match &below {
                            Some(b) => index.in_folder(&dir, b),
                            None => index.in_folder(&dir, "__init__").or_else(|| Some(join(&dir, "__init__.py")).filter(|f| index.known.contains(f.as_str()))),
                        };
                        if names.is_empty() {
                            found.extend(module_file.clone());
                        }
                        for name in &names {
                            found.extend(index.in_folder(&base, name).or_else(|| module_file.clone()));
                        }
                    } else {
                        let dotted = text(module, src);
                        if names.is_empty() {
                            found.extend(index.deepest(from, dotted));
                        }
                        for name in &names {
                            found.extend(index.absolute(from, &format!("{dotted}.{name}")).or_else(|| index.deepest(from, dotted)));
                        }
                    }
                }
                _ => return true,
            }
            false
        },
        |_| {},
    );
    for target in found.into_iter().filter(|t| t != from) {
        *uses.entry(target).or_default() += 1;
    }
}

pub(crate) fn python(sources: &BTreeMap<String, String>, trees: &BTreeMap<String, Tree>) -> BTreeMap<String, Read> {
    let index = PythonIndex::new(sources.keys().map(String::as_str));
    let mut out = BTreeMap::new();
    for (path, tree) in trees {
        let src = &sources[path];
        let root = tree.root_node();
        let mut uses = BTreeMap::new();
        python_imports(path, root, src, &index, &mut uses);
        let types = named(root).into_iter().filter_map(|n| python_class(n, src)).collect();
        out.insert(path.clone(), Read { uses, types, rough: root.has_error() });
    }
    out
}

// ------------------------------------------------------------------ Java

fn java_modifiers(node: Node, src: &str) -> Vec<String> {
    named(node).into_iter().filter(|c| c.kind() == "modifiers").flat_map(|m| {
        let mut cursor = m.walk();
        m.children(&mut cursor).map(|c| text(c, src).to_string()).collect::<Vec<_>>()
    }).collect()
}

const JAVA_TYPES: [&str; 4] = ["class_declaration", "interface_declaration", "enum_declaration", "record_declaration"];

/// A type's members: what is in its body, and in an enum's declarations.
fn java_members(declaration: Node) -> Vec<Node> {
    let Some(body) = declaration.child_by_field_name("body") else { return Vec::new() };
    named(body).into_iter().flat_map(|m| if m.kind() == "enum_body_declarations" { named(m) } else { vec![m] }).collect()
}

fn java_type(node: Node, src: &str) -> Option<TypeInfo> {
    let kind = match node.kind() {
        "class_declaration" => "class",
        "interface_declaration" => "interface",
        "enum_declaration" => "enum",
        "record_declaration" => "record",
        _ => return None,
    };
    let name = text(node.child_by_field_name("name")?, src).to_string();
    let mut implements = Vec::new();
    for part in named(node) {
        if matches!(part.kind(), "superclass" | "super_interfaces" | "extends_interfaces") {
            walk(part, |n| {
                if matches!(n.kind(), "type_identifier" | "scoped_type_identifier") && n.parent().is_some_and(|p| p.kind() != "type_arguments" && p.kind() != "scoped_type_identifier") {
                    implements.push(simple(text(n, src)));
                    return false;
                }
                true
            }, |_| {});
        }
    }
    let mut info = TypeInfo { name, kind, public: java_modifiers(node, src).iter().any(|m| m == "public"), line: node.start_position().row + 1, fields: Vec::new(), variants: Vec::new(), methods: Vec::new(), implements };
    if kind == "record" {
        if let Some(params) = node.child_by_field_name("parameters") {
            for p in named(params).into_iter().filter(|p| p.kind() == "formal_parameter") {
                if let (Some(ty), Some(n)) = (p.child_by_field_name("type"), p.child_by_field_name("name")) {
                    info.fields.push(field(text(n, src), text(ty, src)));
                }
            }
        }
    }
    if kind == "enum" {
        if let Some(body) = node.child_by_field_name("body") {
            info.variants = named(body).into_iter().filter(|c| c.kind() == "enum_constant").filter_map(|c| c.child_by_field_name("name")).map(|n| text(n, src).to_string()).collect();
        }
    }
    for member in java_members(node) {
        let modifiers = java_modifiers(member, src);
        match member.kind() {
            "field_declaration" if !modifiers.iter().any(|m| m == "static") => {
                let ty = member.child_by_field_name("type").map_or("", |t| text(t, src));
                let mut cursor = member.walk();
                for declarator in member.children_by_field_name("declarator", &mut cursor) {
                    if let Some(n) = declarator.child_by_field_name("name") {
                        info.fields.push(field(text(n, src), ty));
                    }
                }
            }
            "method_declaration" => {
                let open = if kind == "interface" { !modifiers.iter().any(|m| m == "private") } else { modifiers.iter().any(|m| m == "public") };
                if let Some(n) = member.child_by_field_name("name").filter(|_| open) {
                    let n = text(n, src).to_string();
                    if !info.methods.contains(&n) {
                        info.methods.push(n);
                    }
                }
            }
            _ => {}
        }
    }
    Some(info)
}

fn java_package(root: Node, src: &str) -> String {
    named(root).into_iter().find(|n| n.kind() == "package_declaration").and_then(|p| named(p).into_iter().find(|c| matches!(c.kind(), "scoped_identifier" | "identifier"))).map(|n| text(n, src).to_string()).unwrap_or_default()
}

pub(crate) fn java(sources: &BTreeMap<String, String>, trees: &BTreeMap<String, Tree>) -> BTreeMap<String, Read> {
    // Every top-level type, by its full name and by package.
    let mut full: HashMap<String, String> = HashMap::new();
    let mut packages: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut types: BTreeMap<String, Vec<TypeInfo>> = BTreeMap::new();
    for (path, tree) in trees {
        let src = &sources[path];
        let root = tree.root_node();
        let package = java_package(root, src);
        for node in named(root).into_iter().filter(|n| JAVA_TYPES.contains(&n.kind())) {
            if let Some(info) = java_type(node, src) {
                let name = if package.is_empty() { info.name.clone() } else { format!("{package}.{}", info.name) };
                full.insert(name, path.clone());
                packages.entry(package.clone()).or_default().insert(info.name.clone(), path.clone());
                types.entry(path.clone()).or_default().push(info);
            }
        }
    }
    let mut out = BTreeMap::new();
    for (path, tree) in trees {
        let src = &sources[path];
        let root = tree.root_node();
        let package = java_package(root, src);
        let mut by_name: HashMap<String, String> = packages.get(&package).cloned().unwrap_or_default();
        let mut wildcards: Vec<&HashMap<String, String>> = Vec::new();
        for import in named(root).into_iter().filter(|n| n.kind() == "import_declaration") {
            let Some(name) = named(import).into_iter().find(|c| matches!(c.kind(), "scoped_identifier" | "identifier")).map(|n| text(n, src)) else { continue };
            let all = named(import).iter().any(|c| c.kind() == "asterisk");
            if all {
                if let Some(names) = packages.get(name) {
                    wildcards.push(names);
                    continue;
                }
            }
            // A type, or a member of one (`import static`).
            let parts: Vec<&str> = name.split('.').collect();
            if let Some(file) = (1..=parts.len()).rev().find_map(|n| full.get(&parts[..n].join("."))) {
                by_name.insert(parts.last().map(|s| s.to_string()).unwrap_or_default(), file.clone());
                if let Some(owner) = (1..=parts.len()).rev().find(|n| full.contains_key(&parts[..*n].join("."))) {
                    by_name.insert(parts[owner - 1].to_string(), file.clone());
                }
            }
        }
        let mut uses: BTreeMap<String, usize> = BTreeMap::new();
        walk(root, |n| {
            if matches!(n.kind(), "line_comment" | "block_comment" | "package_declaration") {
                return false;
            }
            let word = matches!(n.kind(), "type_identifier") || (n.kind() == "identifier" && text(n, src).chars().next().is_some_and(char::is_uppercase));
            if word {
                let name = text(n, src);
                let target = by_name.get(name).or_else(|| wildcards.iter().find_map(|w| w.get(name)));
                if let Some(target) = target.filter(|t| *t != path) {
                    *uses.entry(target.clone()).or_default() += 1;
                }
            }
            true
        }, |_| {});
        out.insert(path.clone(), Read { uses, types: types.remove(path).unwrap_or_default(), rough: root.has_error() });
    }
    out
}

// ------------------------------------------------------------------ all

/// Reads every file in `sources` this module parses. Returns what each file
/// refers to and declares, and the files that could not be parsed.
pub(crate) fn read_all(root: &Path, files: &[String], sources: &BTreeMap<String, String>) -> (BTreeMap<String, Read>, Vec<String>) {
    let mut out = BTreeMap::new();
    let mut skipped = Vec::new();
    // C and C++ are read together: each includes the other's headers.
    let families: [&[Lang]; 5] = [&[Lang::Python], &[Lang::Java], &[Lang::Go], &[Lang::C, Lang::Cpp], &[Lang::Zig]];
    for family in families {
        let own: BTreeMap<String, String> = sources.iter().filter(|(p, _)| lang_of(p).is_some_and(|l| family.contains(&l))).map(|(p, t)| (p.clone(), t.clone())).collect();
        if own.is_empty() {
            continue;
        }
        let mut trees = BTreeMap::new();
        for (path, text) in &own {
            match lang_of(path).and_then(|lang| parse(lang, text)) {
                Some(tree) => {
                    trees.insert(path.clone(), tree);
                }
                None => skipped.push(format!("{path}: not parsed")),
            }
        }
        out.extend(match family[0] {
            Lang::Python => python(&own, &trees),
            Lang::Java => java(&own, &trees),
            Lang::Go => go::read(root, files, &own, &trees),
            Lang::C | Lang::Cpp => clike::read(&own, &trees),
            Lang::Zig => zig::read(&own, &trees),
        });
    }
    (out, skipped)
}

// ------------------------------------------------------------------ items

/// The definitions in `node`'s body called `name`, with their decorators.
fn items_in<'t>(lang: Lang, container: Node<'t>, name: &str, src: &str) -> Vec<Node<'t>> {
    match lang {
        Lang::Python => {
            let body = if container.kind() == "module" { Some(container) } else { python_definition(container).and_then(|d| d.child_by_field_name("body")) };
            body.map(named).unwrap_or_default().into_iter().filter(|n| python_definition(*n).is_some() && python_name(*n, src) == name).collect()
        }
        _ => {
            let members = if container.kind() == "program" { named(container) } else { java_members(container) };
            members
                .into_iter()
                .filter(|n| JAVA_TYPES.contains(&n.kind()) || matches!(n.kind(), "method_declaration" | "constructor_declaration"))
                .filter(|n| n.child_by_field_name("name").is_some_and(|x| text(x, src) == name))
                .collect()
        }
    }
}

/// `function`, `Class` or `Class::method` in the file.
fn find<'t>(lang: Lang, root: Node<'t>, item: &str, src: &str) -> Vec<Node<'t>> {
    match lang {
        Lang::Go => return go::find(root, item, src),
        Lang::C | Lang::Cpp => return clike::find(root, item, src),
        Lang::Zig => return zig::find(root, item, src),
        Lang::Python | Lang::Java => {}
    }
    match item.rsplit_once("::") {
        None => items_in(lang, root, item, src),
        Some((of, name)) => items_in(lang, root, of, src).into_iter().flat_map(|owner| items_in(lang, owner, name, src)).collect(),
    }
}

/// A Python docstring: a string alone as the first statement of a body.
fn docstring(node: Node) -> bool {
    node.kind() == "expression_statement"
        && named(node).iter().map(|c| c.kind()).eq(["string"])
        && node.parent().is_some_and(|p| matches!(p.kind(), "block" | "module") && named(p).first() == Some(&node))
}

/// The tree under `node` as text, without comments or Python's docstrings.
fn shape(lang: Lang, node: Node, src: &str, out: &mut String) {
    let out = std::cell::RefCell::new(out);
    walk(
        node,
        |n| {
            if n.is_extra() || n.kind() == "comment" || (lang == Lang::Python && docstring(n)) {
                return false;
            }
            let mut out = out.borrow_mut();
            out.push('(');
            out.push_str(n.kind());
            if n.child_count() == 0 {
                out.push(' ');
                out.push_str(text(n, src));
            }
            true
        },
        |_| out.borrow_mut().push(')'),
    );
}

/// What a link amounts to, for its fingerprint: None if the item is not there.
pub(crate) fn meaning(lang: Lang, text: &str, item: Option<&str>) -> Option<String> {
    let tree = parse(lang, text)?;
    let root = tree.root_node();
    let nodes = match item {
        Some(item) => find(lang, root, item, text),
        None => vec![root],
    };
    if nodes.is_empty() {
        return None;
    }
    let mut out = String::new();
    nodes.into_iter().for_each(|n| shape(lang, n, text, &mut out));
    Some(out)
}

/// The first and last line of an item, from 1.
pub(crate) fn lines_of(lang: Lang, text: &str, item: &str) -> Option<(usize, usize)> {
    let tree = parse(lang, text)?;
    let found = find(lang, tree.root_node(), item, text);
    let first = found.first()?;
    Some((first.start_position().row + 1, first.end_position().row + 1))
}

#[cfg(test)]
#[path = "treesit_tests.rs"]
mod tests;
