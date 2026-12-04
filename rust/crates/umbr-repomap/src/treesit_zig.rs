//! Zig for the map. A reference is an `@import` of a `.zig` file in the
//! repository, and each use of the name it is given (`quota.check`). Imports
//! of packages named in `build.zig` (`@import("std")`) are not followed, and
//! `test` blocks are left out.

use super::{field, folder, join, named, normalize, text, walk, Read};
use crate::repomap::TypeInfo;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tree_sitter::{Node, Tree};

/// The file an `@import(…)` names, when it is a `.zig` file of the repository.
fn imported(node: Node, from: &str, src: &str, known: &BTreeSet<&str>) -> Option<String> {
    if node.kind() != "builtin_function" || named(node).first().map(|b| text(*b, src)) != Some("@import") {
        return None;
    }
    let arguments = named(node).into_iter().find(|c| c.kind() == "arguments")?;
    let spec = named(arguments).into_iter().find(|a| a.kind() == "string")?;
    let spec = text(spec, src).trim_matches('"');
    let path = normalize(&join(folder(from), spec)).filter(|p| p.ends_with(".zig"))?;
    known.contains(path.as_str()).then_some(path)
}

/// A declaration's name and its value: `const quota = @import(…)`.
fn binding(node: Node) -> Option<(Node, Node)> {
    if node.kind() != "variable_declaration" {
        return None;
    }
    let parts = named(node);
    let name = parts.iter().copied().find(|p| p.kind() == "identifier")?;
    let value = parts.last().copied().filter(|v| *v != name)?;
    Some((name, value))
}

pub(super) fn read(sources: &BTreeMap<String, String>, trees: &BTreeMap<String, Tree>) -> BTreeMap<String, Read> {
    let known: BTreeSet<&str> = sources.keys().map(String::as_str).collect();
    let mut out = BTreeMap::new();
    for (path, tree) in trees {
        let src = &sources[path];
        let top = tree.root_node();
        let mut uses: BTreeMap<String, usize> = BTreeMap::new();
        let mut names: HashMap<String, String> = HashMap::new();
        // The imports, wherever they are, and the names they are given.
        walk(
            top,
            |n| {
                if n.kind() == "test_declaration" {
                    return false;
                }
                if let Some((name, value)) = binding(n) {
                    if let Some(target) = imported(value, path, src, &known) {
                        names.insert(text(name, src).to_string(), target);
                    }
                }
                if let Some(target) = imported(n, path, src, &known).filter(|t| t != path) {
                    *uses.entry(target).or_default() += 1;
                    return false;
                }
                true
            },
            |_| {},
        );
        // Each use of an imported name.
        walk(
            top,
            |n| {
                if matches!(n.kind(), "test_declaration" | "comment") {
                    return false;
                }
                if n.kind() == "field_expression" {
                    if let Some(target) = n.child_by_field_name("object").filter(|o| o.kind() == "identifier").and_then(|o| names.get(text(o, src))).filter(|t| *t != path) {
                        *uses.entry(target.clone()).or_default() += 1;
                    }
                }
                true
            },
            |_| {},
        );
        out.insert(path.clone(), Read { uses, types: types(top, src), rough: top.has_error() });
    }
    out
}

fn is_pub(node: Node, src: &str) -> bool {
    text(node, src).starts_with("pub ")
}

fn types(root: Node, src: &str) -> Vec<TypeInfo> {
    let mut out = Vec::new();
    for node in named(root) {
        let Some((name, value)) = binding(node) else { continue };
        let kind = match value.kind() {
            "struct_declaration" => "struct",
            "enum_declaration" => "enum",
            "union_declaration" => "union",
            _ => continue,
        };
        let name = text(name, src).to_string();
        let mut info = TypeInfo { name, kind, public: is_pub(node, src), line: node.start_position().row + 1, fields: Vec::new(), variants: Vec::new(), methods: Vec::new(), implements: Vec::new() };
        for member in named(value) {
            match member.kind() {
                "container_field" => {
                    let Some(field_name) = member.child_by_field_name("name").map(|n| text(n, src)) else { continue };
                    if kind == "enum" {
                        info.variants.push(field_name.to_string());
                    } else {
                        info.fields.push(field(field_name, member.child_by_field_name("type").map_or("", |t| text(t, src))));
                    }
                }
                "function_declaration" if is_pub(member, src) => info.methods.extend(member.child_by_field_name("name").map(|n| text(n, src).to_string())),
                _ => {}
            }
        }
        out.push(info);
    }
    out
}

/// The declarations in `container` called `name`: functions, and constants
/// such as `const Account = struct { … }`.
fn items_in<'t>(container: Node<'t>, name: &str, src: &str) -> Vec<Node<'t>> {
    named(container)
        .into_iter()
        .filter(|n| match n.kind() {
            "function_declaration" => n.child_by_field_name("name").is_some_and(|x| text(x, src) == name),
            _ => binding(*n).is_some_and(|(x, _)| text(x, src) == name),
        })
        .collect()
}

/// `function`, `Type`, or `Type::function`.
pub(super) fn find<'t>(root: Node<'t>, item: &str, src: &str) -> Vec<Node<'t>> {
    match item.rsplit_once("::") {
        None => items_in(root, item, src),
        Some((owner, name)) => items_in(root, owner, src).into_iter().filter_map(binding).flat_map(|(_, value)| items_in(value, name, src)).collect(),
    }
}
