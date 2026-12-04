//! Go for the map. A package is a folder; the repository's `go.mod` files say
//! which import paths are its own. A file refers to another through a name
//! the other declares: `pkg.Name` through an import, or a bare `Name` from
//! another file of its own package. Locals that shadow a package's name are
//! not told apart from it, so a few of those references can be wrong.

use super::{exported_type, field, folder, join, named, simple, text, walk, Read};
use crate::repomap::TypeInfo;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use tree_sitter::{Node, Tree};

/// The module paths of the repository's `go.mod` files, with their folders.
fn modules(root: &Path, files: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for file in files.iter().filter(|f| *f == "go.mod" || f.ends_with("/go.mod")) {
        let Ok(text) = std::fs::read_to_string(root.join(file)) else { continue };
        if let Some(path) = text.lines().map(str::trim).find_map(|l| l.strip_prefix("module ")) {
            out.push((path.trim().trim_matches('"').to_string(), folder(file).to_string()));
        }
    }
    out
}

/// The folder an import path means, when it is one of the repository's own.
fn folder_of(import: &str, modules: &[(String, String)]) -> Option<String> {
    let (module, dir) = modules.iter().filter(|(m, _)| import == m || import.starts_with(&format!("{m}/"))).max_by_key(|(m, _)| m.len())?;
    let below = import[module.len()..].trim_start_matches('/');
    Some(if below.is_empty() { dir.clone() } else { join(dir, below) })
}

fn package_name(root: Node, src: &str) -> String {
    named(root).into_iter().find(|n| n.kind() == "package_clause").and_then(|p| named(p).into_iter().next()).map(|n| text(n, src).to_string()).unwrap_or_default()
}

/// The names a file declares at its top level.
fn declared(root: Node, src: &str) -> Vec<String> {
    let mut out = Vec::new();
    for node in named(root) {
        match node.kind() {
            "function_declaration" => out.extend(node.child_by_field_name("name").map(|n| text(n, src).to_string())),
            "type_declaration" | "const_declaration" | "var_declaration" => walk(
                node,
                |n| {
                    if matches!(n.kind(), "type_spec" | "type_alias" | "const_spec" | "var_spec") {
                        let mut cursor = n.walk();
                        out.extend(n.children_by_field_name("name", &mut cursor).map(|x| text(x, src).to_string()));
                        return false;
                    }
                    true
                },
                |_| {},
            ),
            _ => {}
        }
    }
    out
}

struct Package {
    name: String,
    /// Each name the package declares, and the file that declares it.
    owners: HashMap<String, String>,
}

pub(super) fn read(root: &Path, files: &[String], sources: &BTreeMap<String, String>, trees: &BTreeMap<String, Tree>) -> BTreeMap<String, Read> {
    let modules = modules(root, files);
    let mut packages: HashMap<String, Package> = HashMap::new();
    for (path, tree) in trees {
        let src = &sources[path];
        let top = tree.root_node();
        let package = packages.entry(folder(path).to_string()).or_insert_with(|| Package { name: package_name(top, src), owners: HashMap::new() });
        for name in declared(top, src) {
            package.owners.entry(name).or_insert_with(|| path.clone());
        }
    }
    let mut out = BTreeMap::new();
    for (path, tree) in trees {
        let src = &sources[path];
        let top = tree.root_node();
        // What each import is called here; `.` imports are used without a name.
        let mut imported: HashMap<String, &Package> = HashMap::new();
        let mut bare: Vec<&Package> = packages.get(folder(path)).into_iter().collect();
        walk(
            top,
            |n| {
                if n.kind() != "import_spec" {
                    return matches!(n.kind(), "source_file" | "import_declaration" | "import_spec_list");
                }
                let Some(spec) = n.child_by_field_name("path").map(|p| text(p, src).trim_matches(['"', '`']).to_string()) else { return false };
                let Some(package) = folder_of(&spec, &modules).and_then(|dir| packages.get(&dir)) else { return false };
                match n.child_by_field_name("name").map(|a| text(a, src)) {
                    Some("_") => {}
                    Some(".") => bare.push(package),
                    Some(alias) => {
                        imported.insert(alias.to_string(), package);
                    }
                    None => {
                        imported.insert(package.name.clone(), package);
                    }
                }
                false
            },
            |_| {},
        );
        let mut uses: BTreeMap<String, usize> = BTreeMap::new();
        let mut refer = |target: Option<&String>| {
            if let Some(target) = target.filter(|t| *t != path) {
                *uses.entry(target.clone()).or_default() += 1;
            }
        };
        walk(
            top,
            |n| {
                let through = |package: Node, name: Node| imported.get(text(package, src)).map(|p| p.owners.get(text(name, src)));
                match n.kind() {
                    "comment" | "package_clause" | "import_declaration" => false,
                    "selector_expression" => match (n.child_by_field_name("operand"), n.child_by_field_name("field")) {
                        (Some(op), Some(name)) if op.kind() == "identifier" && imported.contains_key(text(op, src)) => {
                            refer(through(op, name).flatten());
                            false
                        }
                        _ => true,
                    },
                    "qualified_type" => {
                        if let (Some(package), Some(name)) = (n.child_by_field_name("package"), n.child_by_field_name("name")) {
                            refer(through(package, name).flatten());
                        }
                        false
                    }
                    "identifier" | "type_identifier" => {
                        refer(bare.iter().find_map(|p| p.owners.get(text(n, src))));
                        false
                    }
                    _ => true,
                }
            },
            |_| {},
        );
        out.insert(path.clone(), Read { uses, types: types(top, src), rough: top.has_error() });
    }
    out
}

/// The type a method's receiver is: `(a *Account)` is `Account`.
fn receiver(method: Node, src: &str) -> Option<String> {
    let list = method.child_by_field_name("receiver")?;
    let ty = named(list).into_iter().find(|p| p.kind() == "parameter_declaration")?.child_by_field_name("type")?;
    Some(simple(text(ty, src).trim_start_matches('*')))
}

fn types(root: Node, src: &str) -> Vec<TypeInfo> {
    let mut out: Vec<TypeInfo> = Vec::new();
    for declaration in named(root).into_iter().filter(|n| n.kind() == "type_declaration") {
        for spec in named(declaration).into_iter().filter(|s| s.kind() == "type_spec") {
            let (Some(name), Some(ty)) = (spec.child_by_field_name("name"), spec.child_by_field_name("type")) else { continue };
            let name = text(name, src).to_string();
            let mut info = TypeInfo { name: name.clone(), kind: "struct", public: exported_type(&name), line: spec.start_position().row + 1, fields: Vec::new(), variants: Vec::new(), methods: Vec::new(), implements: Vec::new() };
            match ty.kind() {
                "struct_type" => {
                    for list in named(ty).into_iter().filter(|l| l.kind() == "field_declaration_list") {
                        for declaration in named(list).into_iter().filter(|f| f.kind() == "field_declaration") {
                            let ty = declaration.child_by_field_name("type").map_or("", |t| text(t, src));
                            let mut cursor = declaration.walk();
                            let names: Vec<String> = declaration.children_by_field_name("name", &mut cursor).map(|n| text(n, src).to_string()).collect();
                            if names.is_empty() {
                                // Embedded: the field is called after its type.
                                info.fields.push(field(&simple(ty.trim_start_matches('*')), ty));
                            }
                            info.fields.extend(names.iter().map(|n| field(n, ty)));
                        }
                    }
                }
                "interface_type" => {
                    info.kind = "interface";
                    for member in named(ty) {
                        match member.kind() {
                            "method_elem" => info.methods.extend(member.child_by_field_name("name").map(|n| text(n, src).to_string())),
                            "type_elem" => info.implements.push(simple(text(member, src))),
                            _ => {}
                        }
                    }
                }
                _ => continue,
            }
            out.push(info);
        }
    }
    for method in named(root).into_iter().filter(|n| n.kind() == "method_declaration") {
        let Some(name) = method.child_by_field_name("name").map(|n| text(n, src).to_string()).filter(|n| exported_type(n)) else { continue };
        let Some(owner) = receiver(method, src) else { continue };
        if let Some(info) = out.iter_mut().find(|t| t.name == owner) {
            if !info.methods.contains(&name) {
                info.methods.push(name);
            }
        }
    }
    out
}

/// `Function`, `Type`, `NAME` (a constant or variable), or `Type::Method`.
pub(super) fn find<'t>(root: Node<'t>, item: &str, src: &str) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    match item.rsplit_once("::") {
        Some((owner, name)) => {
            for node in named(root) {
                match node.kind() {
                    "method_declaration" if node.child_by_field_name("name").is_some_and(|n| text(n, src) == name) && receiver(node, src).as_deref() == Some(owner) => out.push(node),
                    // A method an interface asks for.
                    "type_declaration" => walk(
                        node,
                        |n| {
                            if n.kind() == "type_spec" && n.child_by_field_name("name").is_some_and(|x| text(x, src) == owner) {
                                if let Some(ty) = n.child_by_field_name("type") {
                                    out.extend(named(ty).into_iter().filter(|m| m.kind() == "method_elem" && m.child_by_field_name("name").is_some_and(|x| text(x, src) == name)));
                                }
                            }
                            n.kind() == "type_declaration"
                        },
                        |_| {},
                    ),
                    _ => {}
                }
            }
        }
        None => {
            for node in named(root) {
                match node.kind() {
                    "function_declaration" if node.child_by_field_name("name").is_some_and(|n| text(n, src) == item) => out.push(node),
                    "type_declaration" | "const_declaration" | "var_declaration" => walk(
                        node,
                        |n| {
                            if matches!(n.kind(), "type_spec" | "type_alias" | "const_spec" | "var_spec") {
                                let mut cursor = n.walk();
                                if n.children_by_field_name("name", &mut cursor).any(|x| text(x, src) == item) {
                                    out.push(n);
                                }
                                return false;
                            }
                            true
                        },
                        |_| {},
                    ),
                    _ => {}
                }
            }
        }
    }
    out
}
