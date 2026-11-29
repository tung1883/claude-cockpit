//! C and C++ for the map, read together since each includes the other's
//! headers. A reference is an `#include` of a file in the repository: a
//! quoted one is looked for beside the file first, then, like an angled one
//! with a folder in it, as the end of a path anywhere in the repository (as
//! through include folders), the nearest one winning. What the preprocessor
//! decides is not run, so every include counts, whichever `#if` it is under.

use super::{field, folder, join, named, normalize, simple, text, walk, Read};
use crate::repomap::TypeInfo;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::{Node, Tree};

/// How many leading characters two paths share.
fn shared(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

/// The file `#include` means, from `from`.
fn resolve(from: &str, include: &str, known: &BTreeSet<&str>, quoted: bool) -> Option<String> {
    if quoted {
        if let Some(beside) = normalize(&join(folder(from), include)).filter(|p| known.contains(p.as_str())) {
            return Some(beside);
        }
    } else if !include.contains('/') {
        // `<stdio.h>` is the system's, even if the repository has one too.
        return None;
    }
    let tail = format!("/{include}");
    known.iter().filter(|k| k.ends_with(&tail) || **k == include).max_by_key(|k| shared(k, from)).map(|k| k.to_string())
}

pub(super) fn read(sources: &BTreeMap<String, String>, trees: &BTreeMap<String, Tree>) -> BTreeMap<String, Read> {
    let known: BTreeSet<&str> = sources.keys().map(String::as_str).collect();
    let mut out = BTreeMap::new();
    for (path, tree) in trees {
        let src = &sources[path];
        let top = tree.root_node();
        let mut uses: BTreeMap<String, usize> = BTreeMap::new();
        walk(
            top,
            |n| {
                if n.kind() == "preproc_include" {
                    if let Some(spec) = n.child_by_field_name("path") {
                        let quoted = spec.kind() == "string_literal";
                        let include = text(spec, src).trim_matches(['"', '<', '>']);
                        if let Some(target) = resolve(path, include, &known, quoted).filter(|t| t != path) {
                            *uses.entry(target).or_default() += 1;
                        }
                    }
                    return false;
                }
                !matches!(n.kind(), "function_definition" | "comment")
            },
            |_| {},
        );
        out.insert(path.clone(), Read { uses, types: types(top, src), rough: top.has_error() });
    }
    out
}

/// The name a declarator declares, and what it adds to the type: `*p` is a
/// pointer, `xs[4]` an array.
fn declared(declarator: Node, src: &str) -> Option<(String, String)> {
    let mut node = declarator;
    let mut extra = String::new();
    loop {
        match node.kind() {
            "field_identifier" | "identifier" | "type_identifier" => return Some((text(node, src).to_string(), extra)),
            "pointer_declarator" => extra.insert(0, '*'),
            "reference_declarator" => extra.insert(0, '&'),
            "array_declarator" => extra.push_str("[]"),
            "function_declarator" => extra.push_str("()"),
            "init_declarator" | "attributed_declarator" | "parenthesized_declarator" => {}
            _ => return None,
        }
        node = node.child_by_field_name("declarator").or_else(|| named(node).into_iter().find(|c| c.kind().ends_with("declarator") || c.kind().ends_with("identifier")))?;
    }
}

/// The name of the function a declarator declares, if it declares one; a
/// pointer to a function, `(*allocate)(size_t)`, declares a variable.
fn function_name<'t>(declarator: Node<'t>) -> Option<Node<'t>> {
    let mut node = declarator;
    loop {
        if node.kind() == "function_declarator" {
            return node.child_by_field_name("declarator").filter(|n| n.kind() != "parenthesized_declarator");
        }
        node = node.child_by_field_name("declarator")?;
    }
}

/// The last part of a name: `ns::Account::save` is `save`.
fn last(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

const SPECIFIERS: [&str; 4] = ["struct_specifier", "class_specifier", "union_specifier", "enum_specifier"];

/// A struct, class, union or enum with a body.
fn type_of(node: Node, src: &str) -> Option<TypeInfo> {
    let kind = match node.kind() {
        "struct_specifier" => "struct",
        "class_specifier" => "class",
        "union_specifier" => "union",
        "enum_specifier" => "enum",
        _ => return None,
    };
    let body = node.child_by_field_name("body")?;
    // `struct formatter<int>` specializes a template: it is not a type of its own.
    let mut name_node = node.child_by_field_name("name");
    while let Some(n) = name_node.filter(|n| n.kind() == "qualified_identifier") {
        name_node = n.child_by_field_name("name");
    }
    if name_node.is_some_and(|n| n.kind() == "template_type") {
        return None;
    }
    // `typedef struct { … } account;` is called by its typedef.
    let name = name_node.map(|n| text(n, src).to_string()).or_else(|| {
        let typedef = node.parent().filter(|p| p.kind() == "type_definition")?;
        let mut cursor = typedef.walk();
        let first = typedef.children_by_field_name("declarator", &mut cursor).next();
        first.and_then(|d| declared(d, src)).map(|(n, _)| n)
    })?;
    if !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let mut info = TypeInfo { name, kind, public: true, line: node.start_position().row + 1, fields: Vec::new(), variants: Vec::new(), methods: Vec::new(), implements: Vec::new() };
    if kind == "enum" {
        info.variants = named(body).into_iter().filter(|e| e.kind() == "enumerator").filter_map(|e| e.child_by_field_name("name")).map(|n| text(n, src).to_string()).collect();
        return Some(info);
    }
    for base in named(node).into_iter().filter(|c| c.kind() == "base_class_clause") {
        info.implements.extend(named(base).into_iter().filter(|b| matches!(b.kind(), "type_identifier" | "qualified_identifier" | "template_type")).map(|b| simple(last(text(b, src)))));
    }
    // A class's members are private until said otherwise; a struct's public.
    let mut open = kind != "class";
    let mut members = named(body);
    while let Some(member) = (!members.is_empty()).then(|| members.remove(0)) {
        let method = |info: &mut TypeInfo, declarator: Node| {
            if let Some(name) = function_name(declarator).map(|n| last(text(n, src)).to_string()) {
                if !info.methods.contains(&name) && !name.starts_with('~') && name != info.name {
                    info.methods.push(name);
                }
            }
        };
        match member.kind() {
            "access_specifier" => open = text(member, src).trim_end_matches(':').trim() == "public",
            "template_declaration" => {
                members.splice(0..0, named(member));
            }
            "field_declaration" => {
                let ty = member.child_by_field_name("type").map_or(String::new(), |t| text(t, src).to_string());
                let mut cursor = member.walk();
                for declarator in member.children_by_field_name("declarator", &mut cursor) {
                    if function_name(declarator).is_some() {
                        if open {
                            method(&mut info, declarator);
                        }
                    } else if let Some((name, extra)) = declared(declarator, src) {
                        info.fields.push(field(&name, &format!("{ty}{extra}")));
                    }
                }
            }
            "function_definition" | "declaration" if open => {
                if let Some(declarator) = member.child_by_field_name("declarator") {
                    method(&mut info, declarator);
                }
            }
            _ => {}
        }
    }
    Some(info)
}

#[cfg(test)]
pub(super) fn types_for_tests(root: Node, src: &str) -> Vec<TypeInfo> {
    types(root, src)
}

fn types(root: Node, src: &str) -> Vec<TypeInfo> {
    let mut out: Vec<TypeInfo> = Vec::new();
    walk(
        root,
        |n| {
            if SPECIFIERS.contains(&n.kind()) {
                if let Some(info) = type_of(n, src).filter(|i| !out.iter().any(|o| o.name == i.name)) {
                    out.push(info);
                }
                return false;
            }
            !matches!(n.kind(), "function_definition" | "compound_statement" | "comment" | "parameter_list")
        },
        |_| {},
    );
    out
}

/// Namespaces, `extern "C"` blocks, templates and `#if` blocks: what holds
/// top-level declarations.
fn holds_declarations(kind: &str) -> bool {
    matches!(kind, "translation_unit" | "namespace_definition" | "declaration_list" | "linkage_specification" | "template_declaration" | "preproc_if" | "preproc_ifdef" | "preproc_else" | "preproc_elif")
}

/// `function`, `Type`, or `Type::method` (also `namespace::function`), with
/// out-of-line definitions such as `void Account::save() { … }`.
pub(super) fn find<'t>(root: Node<'t>, item: &str, src: &str) -> Vec<Node<'t>> {
    let (owner, name) = item.rsplit_once("::").map_or((None, item), |(o, n)| (Some(o), n));
    let (mut definitions, mut declarations) = (Vec::new(), Vec::new());
    // The names a node's enclosing namespaces and classes give it.
    let scope_of = |node: Node| -> Vec<String> {
        let mut scope = Vec::new();
        let mut at = node.parent();
        while let Some(p) = at {
            if matches!(p.kind(), "namespace_definition" | "class_specifier" | "struct_specifier" | "union_specifier") {
                if let Some(n) = p.child_by_field_name("name") {
                    scope.insert(0, text(n, src).to_string());
                }
            }
            at = p.parent();
        }
        scope
    };
    let matches = |found: &str, node: Node| -> bool {
        let mut full = scope_of(node);
        full.extend(found.split("::").map(str::to_string));
        full.last().is_some_and(|l| l == name) && owner.is_none_or(|o| full.len() >= 2 && full[full.len() - 2] == last(o))
    };
    walk(
        root,
        |n| {
            match n.kind() {
                "function_definition" | "declaration" | "field_declaration" => {
                    if let Some(f) = n.child_by_field_name("declarator").and_then(function_name) {
                        if matches(text(f, src), n) {
                            if n.kind() == "function_definition" { definitions.push(n) } else { declarations.push(n) }
                        }
                    }
                    false
                }
                kind if SPECIFIERS.contains(&kind) => {
                    if n.child_by_field_name("body").is_some() && n.child_by_field_name("name").is_some_and(|x| matches(text(x, src), n)) {
                        definitions.push(n);
                    }
                    // A method declared in a class body.
                    n.child_by_field_name("body").is_some()
                }
                "type_definition" => {
                    let mut cursor = n.walk();
                    if owner.is_none() && n.children_by_field_name("declarator", &mut cursor).any(|d| declared(d, src).is_some_and(|(x, _)| x == name)) {
                        definitions.push(n);
                        return false;
                    }
                    true
                }
                "field_declaration_list" | "enumerator_list" => true,
                kind => holds_declarations(kind),
            }
        },
        |_| {},
    );
    if definitions.is_empty() { declarations } else { definitions }
}
