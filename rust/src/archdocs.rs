//! Architecture pages in `docs/architecture/`: a package diagram of the areas
//! and, for each area, its modules and class diagrams of their public types, as
//! Markdown with Mermaid. Made from `repomap`, without AI.
//!
//! Only what lies between a `cockpit:begin` and a `cockpit:end` marker is
//! generated. Everything else in a page is the person's, and is kept.

use crate::repomap::{Module, RepoMap, TypeInfo};
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub const FOLDER: &str = "docs/architecture";
const BEGIN: &str = "<!-- umbr:begin ";
const END: &str = "<!-- umbr:end -->";
// What pages written before the rename say; still read, and rewritten as above.
const OLD_BEGIN: &str = "<!-- cockpit:begin ";
const OLD_END: &str = "<!-- cockpit:end -->";
const MAX_TYPES: usize = 12;
const MAX_FIELDS: usize = 8;
const MAX_METHODS: usize = 5;
const MAX_ARROWS: usize = 20;

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Current,
    Outdated,
    Missing,
    /// Made by an earlier run, for something that is no longer there.
    Orphan,
    /// Its markers are damaged, so it is left alone.
    Broken,
}

#[derive(Serialize, Debug)]
pub struct Page {
    /// Relative to the repository, with `/`.
    pub path: String,
    pub status: Status,
    /// What differs, or what is wrong.
    pub why: Vec<String>,
    /// The page as it is now.
    pub current: Option<String>,
    /// The page as it would be written.
    pub proposed: Option<String>,
    /// What the diagrams of the page as it would be show, for the app to draw.
    pub diagrams: Vec<Diagram>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Diagram {
    /// "packages" or "classes".
    pub kind: &'static str,
    pub title: String,
    /// For classes: each type as its module and name.
    pub types: Vec<(String, String)>,
}

/// One generated block: its name and what goes between its markers.
type Block = (String, String);

struct Draft {
    file: String,
    /// What a new page starts with, before its blocks.
    opening: String,
    blocks: Vec<Block>,
    diagrams: Vec<Diagram>,
}

fn class_diagram(title: String, types: &[(&Module, &TypeInfo)]) -> Diagram {
    Diagram { kind: "classes", title, types: types.iter().map(|(m, t)| (m.id.clone(), t.name.clone())).collect() }
}

fn slug(name: &str) -> String {
    let dashed: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let plain = dashed.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if plain.is_empty() { "area".to_string() } else { plain }
}

fn mermaid_block(body: &str) -> String {
    format!("```mermaid\n{body}\n```")
}

/// A label Mermaid and Markdown tables both take as plain text.
fn label(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '"' | '`' | '|' | '[' | ']' | '{' | '}' | '<' | '>' | '#' | ';' | '\n' | '\r')).collect()
}

fn packages(map: &RepoMap) -> String {
    let area_of: HashMap<&str, &str> = map.modules.iter().map(|m| (m.id.as_str(), m.area.as_str())).collect();
    let mut links: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for m in &map.modules {
        for (to, n) in &m.uses {
            if let Some(&other) = area_of.get(to.as_str()).filter(|a| **a != m.area) {
                *links.entry((m.area.as_str(), other)).or_default() += n;
            }
        }
    }
    let mut strongest: Vec<_> = links.into_iter().collect();
    strongest.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let left_out = strongest.len().saturating_sub(MAX_ARROWS);
    strongest.truncate(MAX_ARROWS);
    let id = |area: &str| format!("a{}", map.areas.iter().position(|a| a == area).unwrap_or(0));
    let mut lines = vec!["flowchart LR".to_string()];
    for area in &map.areas {
        let count = map.modules.iter().filter(|m| &m.area == area).count();
        lines.push(format!("    {}[\"{} ({count})\"]", id(area), label(area)));
    }
    lines.extend(strongest.iter().map(|((from, to), n)| format!("    {} -->|{n}| {}", id(from), id(to))));
    let mut out = mermaid_block(&lines.join("\n"));
    out.push_str("\n\nEach box is an area, with how many modules it has. A number counts references in the code from one area to another.");
    if left_out > 0 {
        out.push_str(&format!(" Only the {MAX_ARROWS} strongest arrows are drawn; {left_out} weaker ones are left out."));
    }
    out
}

fn module_table(map: &RepoMap, modules: &[&Module]) -> String {
    let used_by = |id: &str| map.modules.iter().filter(|m| m.uses.contains_key(id)).count();
    let mut out = vec!["| Module | File | Refers to | Referred to by |".to_string(), "|---|---|---:|---:|".to_string()];
    // Line counts are left out: they would make a page outdated at every edit.
    out.extend(modules.iter().map(|m| format!("| {} | `{}` | {} | {} |", label(&m.name), label(&m.id), m.uses.len(), used_by(&m.id))));
    out.join("\n")
}

/// Field types that hold many, in each language the map parses.
const MANY: [&str; 28] = [
    "Vec<", "HashMap<", "BTreeMap<", "HashSet<", "BTreeSet<", "VecDeque<", "[", "list[", "List[", "dict[", "Dict[", "set[", "Set[", "Sequence[", "List<", "Map<", "Set<",
    "Collection<", "Iterable<", "[]",
    // Go's maps, C++'s containers, Zig's lists.
    "map[", "vector<", "deque<", "unordered_map<", "unordered_set<", "std::map<", "std::set<", "ArrayList(",
];

/// `list[X]` as `list<X>`; a Rust array, `[u8; 4]`, or a Java one, `X[]`,
/// stays as it is.
fn python_generics(ty: &str) -> String {
    let mut out = String::new();
    let mut open = Vec::new();
    let mut chars = ty.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '[' => {
                let generic = out.chars().last().is_some_and(|p| p.is_alphanumeric() || p == '_') && chars.peek() != Some(&']');
                open.push(generic);
                out.push(if generic { '<' } else { '[' });
            }
            ']' => out.push(if open.pop().unwrap_or(false) { '>' } else { ']' }),
            _ => out.push(c),
        }
    }
    out
}

/// Mermaid writes generics with `~` and cannot nest or list them, so a type
/// with more than one part is shortened to its outer name.
fn mermaid_type(ty: &str) -> String {
    // Python: `X | None` is an X that may be missing; `list[X]` is generic.
    let ty = match ty.split('|').map(str::trim).filter(|p| *p != "None").collect::<Vec<_>>().as_slice() {
        [one] if ty.contains('|') => one.to_string(),
        _ => python_generics(ty),
    };
    // C, C++, Go and Zig: what a type is made of around its name, such as
    // `const`, `struct`, pointers and slices, is left out.
    let ty = ty.replace(['*', '?', '!'], "").replace("[]", "");
    let ty = ty.split_whitespace().filter(|w| !matches!(*w, "const" | "volatile" | "struct" | "union" | "enum" | "class" | "unsigned" | "signed")).collect::<Vec<_>>().join(" ");
    // `unsigned int`, `struct reading`: plain words, the last of which is the type.
    let words_only = ty.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | ':' | '.'));
    let ty = if words_only { ty.rsplit(' ').next().unwrap_or(&ty).to_string() } else { ty };
    let mut plain = ty.replace('&', "");
    if let Some(rest) = plain.strip_prefix('\'') {
        plain = rest.split_once(' ').map_or(rest, |(_, t)| t).to_string();
    }
    // The last part of a path: `a::B`, or `a.B` in Python, Java, Go and Zig.
    let name = |s: &str| s.rsplit("::").next().unwrap_or(s).rsplit('.').next().unwrap_or(s).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>();
    let out = match plain.split_once('<') {
        Some((outer, rest)) => {
            let inner = rest.strip_suffix('>').unwrap_or(rest);
            if inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                format!("{}~{inner}~", name(outer))
            } else {
                name(outer)
            }
        }
        None => name(&plain),
    };
    if out.is_empty() { "value".to_string() } else { out }
}

fn classes(types: &[&TypeInfo]) -> String {
    // A name Mermaid can take as a class: a plain identifier.
    let types: Vec<&TypeInfo> = types.iter().copied().filter(|t| !t.name.is_empty() && t.name.chars().all(|c| c.is_alphanumeric() || c == '_')).collect();
    let types = types.as_slice();
    // A diagram cannot have two classes of one name.
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let names: Vec<String> = types
        .iter()
        .map(|t| {
            let n = seen.entry(t.name.as_str()).or_default();
            *n += 1;
            if *n == 1 { t.name.clone() } else { format!("{}_{n}", t.name) }
        })
        .collect();
    let mut lines = vec!["classDiagram".to_string()];
    for (t, name) in types.iter().zip(&names) {
        lines.push(format!("    class {name} {{"));
        lines.push(format!("        <<{}>>", if t.kind == "enum" { "enumeration" } else { t.kind }));
        let members: Vec<String> = if t.kind == "enum" {
            t.variants.clone()
        } else {
            t.fields
                .iter()
                .map(|f| match () {
                    _ if f.name.parse::<usize>().is_ok() => format!("+{}", mermaid_type(&f.ty)),
                    // A Python field set without saying its type.
                    _ if f.ty.is_empty() => format!("+{}", f.name),
                    _ => format!("+{} {}", mermaid_type(&f.ty), f.name),
                })
                .collect()
        };
        lines.extend(members.iter().take(MAX_FIELDS).map(|m| format!("        {m}")));
        lines.extend(t.methods.iter().take(MAX_METHODS).map(|m| format!("        +{m}()")));
        lines.push("    }".to_string());
    }
    let mut arrows = BTreeSet::new();
    for (t, name) in types.iter().zip(&names) {
        for field in &t.fields {
            for (other, other_name) in types.iter().zip(&names) {
                if other_name != name && field.mentions.iter().any(|m| m == &other.name) {
                    let many = MANY.iter().any(|many| field.ty.contains(many));
                    let maybe = ["Option<", "Optional[", "Optional<", "| None", "None |"].iter().any(|m| field.ty.contains(m));
                    let count = if many { "\"*\" " } else if maybe { "\"0..1\" " } else { "" };
                    arrows.insert(format!("    {name} --> {count}{other_name} : {}", field.name));
                }
            }
        }
    }
    lines.extend(arrows);
    mermaid_block(&lines.join("\n"))
}

/// The class diagrams of an area: one for all of it if they fit, else one for
/// each module that has public types.
fn class_blocks(modules: &[&Module]) -> (Vec<Block>, Vec<Diagram>) {
    let public: Vec<(&Module, Vec<&TypeInfo>)> = modules.iter().map(|m| (*m, m.types.iter().filter(|t| t.public).collect::<Vec<_>>())).filter(|(_, t)| !t.is_empty()).collect();
    let total: usize = public.iter().map(|(_, t)| t.len()).sum();
    if total == 0 {
        return (Vec::new(), Vec::new());
    }
    if total <= MAX_TYPES {
        let all: Vec<&TypeInfo> = public.iter().flat_map(|(_, t)| t.iter().copied()).collect();
        let shown: Vec<(&Module, &TypeInfo)> = public.iter().flat_map(|(m, types)| types.iter().map(|t| (*m, *t))).collect();
        return (vec![("classes".to_string(), format!("## Public types\n\n{}", classes(&all)))], vec![class_diagram("Public types".to_string(), &shown)]);
    }
    let diagrams = public
        .iter()
        .map(|(m, types)| class_diagram(format!("Public types in {}", m.name), &types.iter().take(MAX_TYPES).map(|t| (*m, *t)).collect::<Vec<_>>()))
        .collect();
    let blocks = public
        .iter()
        .map(|(m, types)| {
            let shown: Vec<&TypeInfo> = types.iter().take(MAX_TYPES).copied().collect();
            let mut body = format!("## Public types in {}\n\n{}", label(&m.name), classes(&shown));
            if types.len() > shown.len() {
                let rest: Vec<String> = types[shown.len()..].iter().map(|t| format!("`{}`", t.name)).collect();
                body.push_str(&format!("\n\nNot drawn, to keep it readable: {}.", rest.join(", ")));
            }
            (format!("classes {}", m.id), body)
        })
        .collect();
    (blocks, diagrams)
}

fn drafts(map: &RepoMap, flows: &[(String, String)]) -> Vec<Draft> {
    let mut slugs: BTreeSet<String> = ["readme", "packages"].iter().map(|s| s.to_string()).collect();
    let pages: Vec<(String, String)> = map
        .areas
        .iter()
        .map(|area| {
            let base = slug(area);
            let name = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}"))).find(|s| !slugs.contains(s)).expect("the numbers do not run out");
            slugs.insert(name.clone());
            (area.clone(), format!("{name}.md"))
        })
        .collect();
    let yours = "_Say here what this is for and why it is built this way. This text is yours: updating the diagrams keeps it._";
    let mut index = vec!["- [Packages](packages.md): the areas and how they refer to each other".to_string()];
    index.extend(pages.iter().map(|(area, file)| format!("- [{}]({file})", label(area))));
    let mut limits = "The diagrams are read from the code without running it. In Rust, names brought in by `use x::*`, calls through traits or values and code made by macros are not seen.".to_string();
    let has = |language: &str| map.modules.iter().any(|m| m.language == language);
    if has("javascript") || has("typescript") {
        limits.push_str(" JavaScript and TypeScript are matched by text, which is rougher.");
    }
    if has("python") {
        limits.push_str(" In Python, a reference is an import; imports made while running, and a class's fields set outside `__init__`, are not seen.");
    }
    if has("java") {
        limits.push_str(" In Java, a reference is a use of a type through the imports and the package; reflection and generated code are not seen.");
    }
    if has("go") {
        limits.push_str(" In Go, a file refers to the files that declare the names it uses, through its imports and its own package; a local that shadows a package's name is not told apart from it.");
    }
    if has("c") || has("cpp") {
        limits.push_str(" In C and C++, a reference is an `#include` of a file here, whichever `#if` it is under; uses of what a header declares are not counted one by one.");
    }
    if has("zig") {
        limits.push_str(" In Zig, a reference is an `@import` of a file here and each use of its name; packages from `build.zig` are not followed.");
    }
    if ["python", "java", "go", "c", "cpp", "zig"].iter().any(|l| has(l)) {
        limits.push_str(" Their tests are left out.");
    }
    if !flows.is_empty() {
        index.push("\n## Processes\n\nWritten or drafted by hand; each page says whether a person has reviewed it.\n".to_string());
        index.extend(flows.iter().map(|(name, title)| format!("- [{}](flows/{name}.md)", label(title))));
    }
    index.push(String::new());
    index.push(limits);
    let mut out = vec![
        Draft { file: "README.md".to_string(), opening: format!("# Architecture\n\n{yours}\n"), blocks: vec![("index".to_string(), index.join("\n"))], diagrams: Vec::new() },
        Draft {
            file: "packages.md".to_string(),
            opening: format!("# Packages\n\n{yours}\n"),
            blocks: vec![("packages".to_string(), packages(map))],
            diagrams: vec![Diagram { kind: "packages", title: "Packages".to_string(), types: Vec::new() }],
        },
    ];
    for (area, file) in pages {
        let modules: Vec<&Module> = map.modules.iter().filter(|m| m.area == area).collect();
        let mut blocks = vec![("modules".to_string(), format!("## Modules\n\n{}", module_table(map, &modules)))];
        let (class_blocks, diagrams) = class_blocks(&modules);
        blocks.extend(class_blocks);
        out.push(Draft { file, opening: format!("# {}\n\n{yours}\n", label(&area)), blocks, diagrams });
    }
    out
}

enum Part {
    Text(String),
    Block(String, String),
}

/// A page cut at its markers. Lines end in `\n`.
fn parts(page: &str) -> Result<Vec<Part>> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut open: Option<(String, Vec<&str>)> = None;
    for line in page.split_inclusive('\n') {
        let bare = line.trim_end_matches('\n').trim();
        if let Some(rest) = bare.strip_prefix(BEGIN).or_else(|| bare.strip_prefix(OLD_BEGIN)) {
            if open.is_some() {
                bail!("a block begins before the one above it ends");
            }
            let name = rest.strip_suffix("-->").ok_or_else(|| anyhow!("a begin marker is not finished"))?.trim().to_string();
            out.push(Part::Text(std::mem::take(&mut text)));
            open = Some((name, Vec::new()));
        } else if bare == END || bare == OLD_END {
            let (name, body) = open.take().ok_or_else(|| anyhow!("an end marker has no begin marker"))?;
            out.push(Part::Block(name, body.join("").trim_end_matches('\n').to_string()));
        } else if let Some((_, body)) = &mut open {
            body.push(line);
        } else {
            text.push_str(line);
        }
    }
    if let Some((name, _)) = open {
        bail!("the block `{name}` has no end marker");
    }
    out.push(Part::Text(text));
    Ok(out)
}

fn wrapped((name, body): &Block) -> String {
    format!("{BEGIN}{name} -->\n{body}\n{END}\n")
}

/// The page with its blocks brought up to date, and which of them differed.
/// None for `old` makes a new page.
fn merge(draft: &Draft, old: Option<&str>) -> Result<(String, Vec<String>)> {
    let Some(old) = old else {
        let blocks: Vec<String> = draft.blocks.iter().map(wrapped).collect();
        return Ok((format!("{}\n{}", draft.opening, blocks.join("\n")), draft.blocks.iter().map(|b| b.0.clone()).collect()));
    };
    let (mut out, mut differing, mut placed) = (String::new(), Vec::new(), BTreeSet::new());
    for part in parts(old)? {
        match part {
            Part::Text(text) => out.push_str(&text),
            Part::Block(name, body) => match draft.blocks.iter().find(|b| b.0 == name) {
                Some(block) if placed.insert(name.clone()) => {
                    if block.1 != body {
                        differing.push(format!("{name}: changed"));
                    }
                    out.push_str(&wrapped(block));
                }
                // What it showed is gone, or it is there twice.
                _ => differing.push(format!("{name}: no longer applies")),
            },
        }
    }
    for block in draft.blocks.iter().filter(|b| !placed.contains(&b.0)) {
        differing.push(format!("{}: new", block.0));
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
        }
        out.push_str(&wrapped(block));
    }
    Ok((out, differing))
}

/// The folder pages go in, refusing a link that could lead outside the
/// repository.
fn folder_of(root: &Path) -> Result<std::path::PathBuf> {
    let mut at = root.to_path_buf();
    for part in FOLDER.split('/') {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| !m.is_dir()) {
            bail!("{} is not a plain folder", at.display());
        }
    }
    Ok(at)
}

/// Every page, as it is and as it would be.
pub fn plan(root: &Path, map: &RepoMap) -> Result<Vec<Page>> {
    let folder = folder_of(root)?;
    let mut pages = Vec::new();
    let drafted = drafts(map, &crate::flows::titles(root));
    for draft in &drafted {
        let path = format!("{FOLDER}/{}", draft.file);
        let file = folder.join(&draft.file);
        let old = match std::fs::symlink_metadata(&file) {
            Ok(meta) if !meta.is_file() => {
                pages.push(Page { path, status: Status::Broken, why: vec!["not a plain file".to_string()], current: None, proposed: None, diagrams: Vec::new() });
                continue;
            }
            Ok(_) => Some(std::fs::read_to_string(&file)?.replace("\r\n", "\n")),
            Err(_) => None,
        };
        pages.push(match merge(draft, old.as_deref()) {
            Ok((proposed, why)) => {
                let status = match &old {
                    None => Status::Missing,
                    Some(_) if why.is_empty() => Status::Current,
                    Some(_) => Status::Outdated,
                };
                // Nothing differs: leave the page exactly as it is.
                let proposed = if status == Status::Current { old.clone() } else { Some(proposed) };
                Page { path, status, why, current: old, proposed, diagrams: draft.diagrams.clone() }
            }
            Err(why) => Page { path, status: Status::Broken, why: vec![why.to_string()], current: old, proposed: None, diagrams: Vec::new() },
        });
    }
    let mut stray: Vec<String> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md") && !drafted.iter().any(|d| &d.file == name))
        .filter(|name| std::fs::read_to_string(folder.join(name)).is_ok_and(|t| t.contains(BEGIN) || t.contains(OLD_BEGIN)))
        .collect();
    stray.sort();
    for name in stray {
        let current = std::fs::read_to_string(folder.join(&name)).ok().map(|t| t.replace("\r\n", "\n"));
        pages.push(Page { path: format!("{FOLDER}/{name}"), status: Status::Orphan, why: vec!["what it described is gone; delete or move it yourself".to_string()], current, proposed: None, diagrams: Vec::new() });
    }
    Ok(pages)
}

/// Writes the pages that are missing or outdated and returns their paths. A
/// page that changed on disk since `pages` were planned is left alone.
pub fn write(root: &Path, pages: &[Page]) -> Result<Vec<String>> {
    let folder = folder_of(root)?;
    let mut written = Vec::new();
    for page in pages.iter().filter(|p| matches!(p.status, Status::Missing | Status::Outdated)) {
        let Some(proposed) = &page.proposed else { continue };
        let name = page.path.strip_prefix(FOLDER).and_then(|n| n.strip_prefix('/')).filter(|n| !n.contains(['/', '\\'])).ok_or_else(|| anyhow!("{} is not a page", page.path))?;
        let file = folder.join(name);
        let raw = std::fs::read_to_string(&file).ok();
        if raw.as_ref().map(|t| t.replace("\r\n", "\n")) != page.current {
            bail!("{} changed while it was being updated, so it was left alone", page.path);
        }
        std::fs::create_dir_all(&folder)?;
        let text = if raw.is_some_and(|t| t.contains("\r\n")) { proposed.replace('\n', "\r\n") } else { proposed.clone() };
        let partial = folder.join(format!(".umbr-{}", uuid::Uuid::new_v4().simple()));
        std::fs::write(&partial, text)?;
        if let Err(e) = std::fs::rename(&partial, &file) {
            let _ = std::fs::remove_file(&partial);
            return Err(e.into());
        }
        written.push(page.path.clone());
    }
    Ok(written)
}

#[cfg(test)]
#[path = "archdocs_tests.rs"]
mod tests;
