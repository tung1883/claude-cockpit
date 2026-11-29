//! A repository as a map: its modules, what each one refers to, the types they
//! declare, and what each checkout has changed. Read from the code without
//! running it, and without AI.
//!
//! Rust is parsed (`syn`); each file is a module, and a reference is a path
//! that leads into another file of the repository's own crates, including paths
//! written inside macro calls. Code under `#[cfg(test)]` is left out. Names
//! brought in by glob imports, calls through traits or values, and code made by
//! macros are not seen.
//!
//! JavaScript and TypeScript are matched by text: relative imports; for
//! scripts that import nothing and share one namespace, names that only another
//! script in the same folder declares; and calls to Tauri commands by name.
//! That is rougher than the Rust side.
//!
//! Python and Java are parsed with Tree-sitter (see `pyjava`); their tests are
//! left out.

use anyhow::{anyhow, Result};
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use syn::visit::Visit;

const MAX_FILES: usize = 4000;
const MAX_FILE_BYTES: u64 = 1_500_000;
/// Where a repository can say how its modules group into areas.
pub const AREAS_FILE: &str = ".cockpit/map.json";

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: String,
    /// Names appearing in the type, to link types to each other.
    pub mentions: Vec<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct TypeInfo {
    pub name: String,
    /// "struct", "enum" or "trait".
    pub kind: &'static str,
    pub public: bool,
    pub line: usize,
    pub fields: Vec<Field>,
    pub variants: Vec<String>,
    /// Public methods, or a trait's methods.
    pub methods: Vec<String>,
    /// Traits implemented by hand.
    pub implements: Vec<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Module {
    /// The file's path in the repository, with `/`.
    pub id: String,
    pub name: String,
    pub language: &'static str,
    pub lines: usize,
    pub area: String,
    /// Modules referred to, with how often.
    pub uses: BTreeMap<String, usize>,
    pub types: Vec<TypeInfo>,
}

#[derive(Serialize, Debug)]
pub struct RepoMap {
    pub root: String,
    pub modules: Vec<Module>,
    /// Groups of modules that all reach each other, the largest first.
    pub loops: Vec<Vec<String>>,
    /// Area names in the order to show them.
    pub areas: Vec<String>,
    /// True when the areas come from the repository's own file.
    pub areas_chosen: bool,
    /// True when that file says what order to show them in.
    pub areas_ordered: bool,
    /// Files that could not be read or parsed, with why.
    pub skipped: Vec<String>,
}

#[derive(Deserialize)]
struct AreasFile {
    #[serde(default)]
    areas: Vec<Area>,
    /// Area names in the order to show them; others follow.
    #[serde(default)]
    order: Vec<String>,
}

#[derive(Deserialize)]
struct Area {
    name: String,
    /// Files, or folders ending in `/`.
    paths: Vec<String>,
}

fn language(path: &str) -> Option<&'static str> {
    match path.rsplit_once('.')?.1 {
        "rs" => Some("rust"),
        "js" | "mjs" | "cjs" | "jsx" => Some("javascript"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "py" | "pyi" => Some("python"),
        "java" => Some("java"),
        _ => None,
    }
}

fn is_generated(path: &str) -> bool {
    let bounded = format!("/{path}");
    ["/node_modules/", "/vendor/", "/target/", "/dist/", "/build/gen/"].iter().any(|part| bounded.contains(part)) || path.ends_with(".min.js") || path.ends_with(".d.ts")
}

/// The files git knows about, plus new ones it does not ignore.
fn listed(root: &Path) -> Result<Vec<String>> {
    let out = crate::gitview::stdout(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    let mut files: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
    files.sort();
    files.dedup();
    Ok(files)
}

fn read_source(root: &Path, path: &str) -> std::result::Result<String, String> {
    let full = root.join(path);
    let meta = std::fs::symlink_metadata(&full).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a plain file".to_string());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err("too large to read".to_string());
    }
    let bytes = std::fs::read(&full).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map(|s| s.replace("\r\n", "\n")).map_err(|_| "not text".to_string())
}

// ---------------------------------------------------------------- Rust

/// A crate of the repository: where its modules are.
struct Crate {
    name: String,
    /// The folder of its sources, ending in `/`.
    src: String,
    /// Module path to file.
    modules: HashMap<Vec<String>, String>,
}

/// The name the crate is referred to by, from its manifest.
fn crate_name(manifest: &str) -> Option<String> {
    let (mut section, mut package, mut library) = (String::new(), None, None);
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.to_string();
        } else if let Some(value) = line.strip_prefix("name").map(str::trim_start).and_then(|rest| rest.strip_prefix('=')) {
            let value = value.trim().trim_matches(['"', '\'']).replace('-', "_");
            match section.as_str() {
                "[package]" => package = Some(value),
                "[lib]" => library = Some(value),
                _ => {}
            }
        }
    }
    library.or(package)
}

/// The module path of a source file, from its path below `src/`.
fn module_path(below: &str) -> Vec<String> {
    let mut parts: Vec<String> = below.trim_end_matches(".rs").split('/').map(str::to_string).collect();
    if matches!(parts.last().map(String::as_str), Some("mod")) || (parts.len() == 1 && matches!(parts[0].as_str(), "lib" | "main")) {
        parts.pop();
    }
    parts
}

fn crates(root: &Path, files: &[String]) -> Vec<Crate> {
    let mut found: Vec<Crate> = files
        .iter()
        .filter(|f| (*f == "Cargo.toml" || f.ends_with("/Cargo.toml")) && !is_generated(f))
        .filter_map(|manifest| {
            let name = crate_name(&read_source(root, manifest).ok()?)?;
            let src = format!("{}src/", manifest.trim_end_matches("Cargo.toml"));
            Some(Crate { name, src, modules: HashMap::new() })
        })
        .collect();
    for file in files.iter().filter(|f| f.ends_with(".rs")) {
        // The innermost crate whose sources hold the file.
        if let Some(owner) = found.iter_mut().filter(|c| file.starts_with(&c.src)).max_by_key(|c| c.src.len()) {
            let path = module_path(&file[owner.src.len()..]);
            // `lib.rs` is the root when there is one; `main.rs` otherwise.
            if path.is_empty() && file.ends_with("main.rs") && owner.modules.contains_key(&path) {
                continue;
            }
            owner.modules.insert(path, file.clone());
        }
    }
    found
}

fn is_test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test") || (a.path().is_ident("cfg") && a.meta.require_list().is_ok_and(|l| l.tokens.to_string() == "test"))
    })
}

fn item_attrs(item: &syn::Item) -> &[syn::Attribute] {
    use syn::Item::*;
    match item {
        Const(i) => &i.attrs,
        Enum(i) => &i.attrs,
        Fn(i) => &i.attrs,
        Impl(i) => &i.attrs,
        Macro(i) => &i.attrs,
        Mod(i) => &i.attrs,
        Static(i) => &i.attrs,
        Struct(i) => &i.attrs,
        Trait(i) => &i.attrs,
        Type(i) => &i.attrs,
        Use(i) => &i.attrs,
        _ => &[],
    }
}

/// The leaves of a `use` tree: each full path with the name it is known by.
fn use_leaves(tree: &syn::UseTree, prefix: &mut Vec<String>, out: &mut Vec<(Vec<String>, Option<String>)>) {
    match tree {
        syn::UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            use_leaves(&p.tree, prefix, out);
            prefix.pop();
        }
        syn::UseTree::Name(n) => leaf(prefix, &n.ident.to_string(), None, out),
        syn::UseTree::Rename(r) => leaf(prefix, &r.ident.to_string(), Some(r.rename.to_string()), out),
        syn::UseTree::Glob(_) => out.push((prefix.clone(), None)),
        syn::UseTree::Group(g) => g.items.iter().for_each(|t| use_leaves(t, prefix, out)),
    }
}

fn leaf(prefix: &[String], name: &str, rename: Option<String>, out: &mut Vec<(Vec<String>, Option<String>)>) {
    let mut path = prefix.to_vec();
    let known = if name == "self" {
        prefix.last().cloned()
    } else {
        path.push(name.to_string());
        Some(name.to_string())
    };
    out.push((path, rename.or(known)));
}

/// A place in the repository's crates: which crate and the path inside it.
type Place = (usize, Vec<String>);

struct References<'a> {
    crates: &'a [Crate],
    own: usize,
    /// The module being read, deeper inside an inline `mod`.
    here: Vec<String>,
    /// Names that lead into the repository: from `use` and `mod`.
    aliases: HashMap<String, Place>,
    found: BTreeMap<String, usize>,
}

impl References<'_> {
    fn place(&self, path: &[String]) -> Option<Place> {
        let (first, rest) = path.split_first()?;
        let (krate, mut at) = match first.as_str() {
            "crate" => (self.own, Vec::new()),
            "self" => (self.own, self.here.clone()),
            "super" => {
                let mut up = self.here.clone();
                up.pop()?;
                (self.own, up)
            }
            name => {
                if let Some((krate, at)) = self.aliases.get(name) {
                    (*krate, at.clone())
                } else {
                    (self.crates.iter().position(|c| c.name == name)?, Vec::new())
                }
            }
        };
        for part in rest {
            if part == "super" {
                at.pop()?;
            } else if part != "self" {
                at.push(part.clone());
            }
        }
        Some((krate, at))
    }

    /// Counts a reference to whichever file holds the deepest module on the way.
    fn refer(&mut self, (krate, at): &Place) {
        let modules = &self.crates[*krate].modules;
        let file = (0..=at.len()).rev().find_map(|n| modules.get(&at[..n]));
        if let Some(file) = file {
            *self.found.entry(file.clone()).or_default() += 1;
        }
    }

    fn written(&mut self, segments: &[String]) {
        // A name on its own is a local or an imported item, counted at its `use`.
        if segments.len() > 1 {
            if let Some(place) = self.place(segments) {
                self.refer(&place);
            }
        }
    }

    /// Paths inside a macro call, which the parser leaves as plain tokens.
    fn tokens(&mut self, tokens: TokenStream) {
        let (mut path, mut colons): (Vec<String>, u8) = (Vec::new(), 0);
        for token in tokens {
            match token {
                TokenTree::Ident(ident) => {
                    if colons < 2 {
                        self.written(&std::mem::take(&mut path));
                    }
                    path.push(ident.to_string());
                    colons = 0;
                }
                TokenTree::Punct(p) if p.as_char() == ':' && !path.is_empty() => colons += 1,
                other => {
                    self.written(&std::mem::take(&mut path));
                    colons = 0;
                    if let TokenTree::Group(group) = other {
                        self.tokens(group.stream());
                    }
                }
            }
        }
        self.written(&path);
    }

    /// The names this module can use to reach others, before reading its code.
    fn declare(&mut self, items: &[syn::Item]) {
        for item in items {
            if let syn::Item::Mod(m) = item {
                let mut at = self.here.clone();
                at.push(m.ident.to_string());
                if m.content.is_none() {
                    self.aliases.insert(m.ident.to_string(), (self.own, at));
                }
            }
        }
        // Twice, so one `use` can build on a name another brought in.
        for _ in 0..2 {
            for item in items {
                let syn::Item::Use(u) = item else { continue };
                if is_test_only(&u.attrs) {
                    continue;
                }
                let mut leaves = Vec::new();
                use_leaves(&u.tree, &mut Vec::new(), &mut leaves);
                for (path, known) in leaves {
                    let (Some(known), Some(place)) = (known, self.place(&path)) else { continue };
                    if path != [known.clone()] {
                        self.aliases.insert(known, place);
                    }
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for References<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if !is_test_only(item_attrs(item)) {
            syn::visit::visit_item(self, item);
        }
    }

    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        let Some((_, items)) = &m.content else { return };
        self.here.push(m.ident.to_string());
        let outer = self.aliases.clone();
        self.declare(items);
        items.iter().for_each(|item| self.visit_item(item));
        self.aliases = outer;
        self.here.pop();
    }

    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        let mut leaves = Vec::new();
        use_leaves(&u.tree, &mut Vec::new(), &mut leaves);
        for (path, _) in leaves {
            if let Some(place) = self.place(&path) {
                self.refer(&place);
            }
        }
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let segments: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        self.written(&segments);
        syn::visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.visit_path(&m.path);
        self.tokens(m.tokens.clone());
    }

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}
}

/// A type as it would be written, without the spaces tokens come apart with.
fn type_text(ty: &syn::Type) -> String {
    let mut out = ty.to_token_stream().to_string();
    for (spaced, plain) in [(" :: ", "::"), (":: ", "::"), (" <", "<"), ("< ", "<"), (" >", ">"), (" ,", ","), ("& ", "&"), (" ;", ";"), ("[ ", "["), (" ]", "]"), ("( ", "("), (" )", ")")] {
        out = out.replace(spaced, plain);
    }
    out
}

fn idents(tokens: TokenStream, out: &mut BTreeSet<String>) {
    for token in tokens {
        match token {
            TokenTree::Ident(i) => {
                out.insert(i.to_string());
            }
            TokenTree::Group(g) => idents(g.stream(), out),
            _ => {}
        }
    }
}

fn field(name: String, ty: &syn::Type) -> Field {
    let mut mentions = BTreeSet::new();
    idents(ty.to_token_stream(), &mut mentions);
    Field { name, ty: type_text(ty), mentions: mentions.into_iter().collect() }
}

fn is_public(vis: &syn::Visibility) -> bool {
    !matches!(vis, syn::Visibility::Inherited)
}

fn fields_of(fields: &syn::Fields) -> Vec<Field> {
    fields.iter().enumerate().map(|(i, f)| field(f.ident.as_ref().map_or_else(|| i.to_string(), ToString::to_string), &f.ty)).collect()
}

/// The types declared in `items` and its inline modules, then what the `impl`
/// blocks beside them add.
fn types_of(items: &[syn::Item], out: &mut Vec<TypeInfo>) {
    let start = |ident: &syn::Ident, kind: &'static str, public: bool| TypeInfo {
        name: ident.to_string(),
        kind,
        public,
        line: ident.span().start().line,
        fields: Vec::new(),
        variants: Vec::new(),
        methods: Vec::new(),
        implements: Vec::new(),
    };
    for item in items.iter().filter(|i| !is_test_only(item_attrs(i))) {
        match item {
            syn::Item::Struct(s) => out.push(TypeInfo { fields: fields_of(&s.fields), ..start(&s.ident, "struct", is_public(&s.vis)) }),
            syn::Item::Enum(e) => {
                let variants = e.variants.iter().map(|v| v.ident.to_string()).collect();
                // What the variants carry links types as fields do.
                let fields = e.variants.iter().flat_map(|v| v.fields.iter().map(|f| field(v.ident.to_string(), &f.ty))).collect();
                out.push(TypeInfo { variants, fields, ..start(&e.ident, "enum", is_public(&e.vis)) });
            }
            syn::Item::Trait(t) => {
                let methods = t.items.iter().filter_map(|i| if let syn::TraitItem::Fn(f) = i { Some(f.sig.ident.to_string()) } else { None }).collect();
                out.push(TypeInfo { methods, ..start(&t.ident, "trait", is_public(&t.vis)) });
            }
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    types_of(inner, out);
                }
            }
            _ => {}
        }
    }
    for item in items.iter().filter(|i| !is_test_only(item_attrs(i))) {
        let syn::Item::Impl(i) = item else { continue };
        let syn::Type::Path(of) = &*i.self_ty else { continue };
        let Some(name) = of.path.segments.last().map(|s| s.ident.to_string()) else { continue };
        let Some(target) = out.iter_mut().find(|t| t.name == name) else { continue };
        match &i.trait_ {
            Some((_, path, _)) => {
                if let Some(last) = path.segments.last() {
                    target.implements.push(last.ident.to_string());
                }
            }
            None => target.methods.extend(i.items.iter().filter_map(|item| match item {
                syn::ImplItem::Fn(f) if is_public(&f.vis) && !is_test_only(&f.attrs) => Some(f.sig.ident.to_string()),
                _ => None,
            })),
        }
    }
}

/// Files that are only compiled for tests: those a `#[cfg(test)] mod` names,
/// and the modules inside them.
fn test_files(sources: &BTreeMap<String, String>) -> BTreeSet<String> {
    let mut found: Vec<String> = Vec::new();
    for (path, text) in sources {
        // Most files declare none: do not parse them twice.
        if !text.contains("cfg(test)") {
            continue;
        }
        let Ok(file) = syn::parse_file(text) else { continue };
        for item in &file.items {
            let syn::Item::Mod(m) = item else { continue };
            if m.content.is_some() || !is_test_only(&m.attrs) {
                continue;
            }
            let given = m.attrs.iter().find(|a| a.path().is_ident("path")).and_then(|a| match &a.meta {
                syn::Meta::NameValue(pair) => match &pair.value {
                    syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
                    _ => None,
                },
                _ => None,
            });
            // Beside the file for `lib.rs` and `mod.rs`; else in its folder.
            let stem = path.trim_end_matches(".rs");
            let own = ["/lib", "/main", "/mod"].iter().find_map(|end| stem.strip_suffix(end)).unwrap_or(stem);
            let beside = folder(path);
            let candidates = match given {
                Some(given) => vec![format!("{beside}/{given}")],
                None => vec![format!("{own}/{}.rs", m.ident), format!("{own}/{}/mod.rs", m.ident)],
            };
            found.extend(candidates.into_iter().map(|c| c.trim_start_matches('/').to_string()).filter(|c| sources.contains_key(c)));
        }
    }
    let folders: Vec<String> = found.iter().map(|f| format!("{}/", f.trim_end_matches("/mod.rs").trim_end_matches(".rs"))).collect();
    sources.keys().filter(|f| found.contains(f) || folders.iter().any(|d| f.starts_with(d.as_str()))).cloned().collect()
}

// ---------------------------------------------------------------- JavaScript

struct Patterns {
    import: Regex,
    declare: Regex,
    quoted: Regex,
    block_comment: Regex,
    line_comment: Regex,
    command: Regex,
    invoke: Regex,
}

impl Patterns {
    fn new() -> Patterns {
        let re = |p: &str| Regex::new(p).expect("a fixed pattern");
        Patterns {
            import: re(r#"(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*)['"]([^'"\n]+)['"]"#),
            declare: re(r"(?m)^(?:async )?(?:function\*?|const|let|var|class) +([A-Za-z_$][\w$]*)"),
            quoted: re(r#"'(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*""#),
            block_comment: re(r"(?s)/\*.*?\*/"),
            line_comment: re(r"(?m)(?:^|\s)//.*$"),
            command: re(r"#\[tauri::command[^\]]*\]\s*(?:pub(?:\([a-z]+\))? )?(?:async )?fn (\w+)"),
            invoke: re(r#"\b(?:invoke|call|\w+Call)\(\s*['"](\w+)['"]"#),
        }
    }

    fn without_comments(&self, text: &str) -> String {
        self.line_comment.replace_all(&self.block_comment.replace_all(text, " "), " ").into_owned()
    }
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The repository file a relative import means, if it is one of `known`.
fn resolve_import(from: &str, spec: &str, known: &BTreeSet<&str>) -> Option<String> {
    if !spec.starts_with('.') {
        return None;
    }
    let mut parts: Vec<&str> = folder(from).split('/').filter(|p| !p.is_empty()).collect();
    for part in spec.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let base = parts.join("/");
    let stem = base.strip_suffix(".js").unwrap_or(&base);
    let endings = ["", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", "/index.ts", "/index.tsx", "/index.js"];
    [&base[..], stem].iter().flat_map(|root| endings.iter().map(move |end| format!("{root}{end}"))).find(|candidate| known.contains(candidate.as_str()))
}

fn script_references(sources: &BTreeMap<String, String>, rust: &BTreeMap<String, String>) -> BTreeMap<String, BTreeMap<String, usize>> {
    let patterns = Patterns::new();
    let known: BTreeSet<&str> = sources.keys().map(String::as_str).collect();
    let code: BTreeMap<&str, String> = sources.iter().map(|(f, s)| (f.as_str(), patterns.without_comments(s))).collect();
    let mut out: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    // Folders whose scripts import nothing share the page's one namespace.
    let modular: BTreeSet<&str> = code.iter().filter(|(_, c)| patterns.import.is_match(c) || c.contains("\nexport ") || c.starts_with("export ")).map(|(f, _)| folder(f)).collect();
    let mut declared: BTreeMap<(&str, String), Vec<&str>> = BTreeMap::new();
    for (file, text) in &code {
        if !modular.contains(folder(file)) {
            for found in patterns.declare.captures_iter(text) {
                declared.entry((folder(file), found[1].to_string())).or_default().push(file);
            }
        }
    }
    let commands: HashMap<String, &str> = rust.iter().flat_map(|(file, text)| patterns.command.captures_iter(text).map(move |c| (c[1].to_string(), file.as_str()))).collect();
    let word = Regex::new(r"(?:^|[^.\w$])([A-Za-z_$][\w$]*)").expect("a fixed pattern");
    for (file, text) in &code {
        let uses = out.entry(file.to_string()).or_default();
        if modular.contains(folder(file)) {
            for found in patterns.import.captures_iter(text) {
                if let Some(target) = resolve_import(file, &found[1], &known).filter(|t| t != file) {
                    *uses.entry(target).or_default() += 1;
                }
            }
        } else {
            let bare = patterns.quoted.replace_all(text, " ");
            for found in word.captures_iter(&bare) {
                let name = &found[1];
                // Short names are too likely to be someone's local.
                if name.len() > 3 {
                    if let Some([home]) = declared.get(&(folder(file), name.to_string())).map(Vec::as_slice) {
                        if home != file {
                            *uses.entry(home.to_string()).or_default() += 1;
                        }
                    }
                }
            }
        }
        for found in patterns.invoke.captures_iter(text) {
            if let Some(target) = commands.get(&found[1]) {
                *uses.entry(target.to_string()).or_default() += 1;
            }
        }
    }
    out
}

// ---------------------------------------------------------------- the whole

/// Groups of two or more that all reach each other (Tarjan's, without
/// recursion: a long chain of modules must not overflow the stack).
fn loops(modules: &[Module]) -> Vec<Vec<String>> {
    let index_of: HashMap<&str, usize> = modules.iter().enumerate().map(|(i, m)| (m.id.as_str(), i)).collect();
    let next: Vec<Vec<usize>> = modules.iter().map(|m| m.uses.keys().filter_map(|k| index_of.get(k.as_str()).copied()).collect()).collect();
    let (mut seen, mut low) = (vec![usize::MAX; modules.len()], vec![0; modules.len()]);
    let (mut stack, mut on, mut count) = (Vec::new(), vec![false; modules.len()], 0);
    let mut out = Vec::new();
    for start in 0..modules.len() {
        if seen[start] != usize::MAX {
            continue;
        }
        let mut walk = vec![(start, 0)];
        while let Some(&(v, at)) = walk.last() {
            if at == 0 && seen[v] == usize::MAX {
                (seen[v], low[v]) = (count, count);
                count += 1;
                stack.push(v);
                on[v] = true;
            }
            if let Some(&w) = next[v].get(at) {
                walk.last_mut().expect("just read").1 += 1;
                if seen[w] == usize::MAX {
                    walk.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(seen[w]);
                }
                continue;
            }
            walk.pop();
            if let Some(&(parent, _)) = walk.last() {
                low[parent] = low[parent].min(low[v]);
            }
            if low[v] == seen[v] {
                let mut group = Vec::new();
                while let Some(w) = stack.pop() {
                    on[w] = false;
                    group.push(modules[w].id.clone());
                    if w == v {
                        break;
                    }
                }
                if group.len() > 1 {
                    group.sort();
                    out.push(group);
                }
            }
        }
    }
    out.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    out
}

/// The area a file is in when the repository does not say: its folder.
fn folder_area(path: &str) -> String {
    let dir = folder(path);
    // A Java package, without the build's folders around it: `src/main/java/`,
    // or another kind of source there.
    let dir = format!("/{dir}/").split_once("/src/main/").and_then(|(_, rest)| rest.split_once('/')).map_or(dir.to_string(), |(_, package)| package.trim_end_matches('/').to_string());
    let dir = dir.as_str();
    let dir = if dir == "src" { "" } else { dir.strip_suffix("/src").unwrap_or(dir) };
    if dir.is_empty() { "(top)".to_string() } else { dir.to_string() }
}

fn short_name(path: &str) -> String {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or(path);
    let plain = file.strip_suffix(".rs").unwrap_or(file);
    // `mod.rs` and `index.ts` are named by their folder.
    match (plain, parts.next()) {
        ("mod" | "index.ts" | "index.js" | "index.tsx" | "__init__.py", Some(dir)) => format!("{dir}/{plain}"),
        _ => plain.to_string(),
    }
}

/// The repository holding `dir`.
pub fn root_of(dir: &Path) -> Result<PathBuf> {
    crate::worktree::repo_root(dir).ok_or_else(|| anyhow!("{} is not in a git repository", dir.display()))
}

/// Maps the checkout at `root`.
pub fn scan(root: &Path) -> Result<RepoMap> {
    let files = listed(root)?;
    let crates = crates(root, &files);
    let mut skipped = Vec::new();
    let (mut rust, mut scripts, mut parsed_elsewhere) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    let wanted: Vec<&String> = files.iter().filter(|f| language(f).is_some() && !is_generated(f) && !crate::pyjava::is_test(f)).collect();
    if wanted.len() > MAX_FILES {
        skipped.push(format!("{} files beyond the first {MAX_FILES}", wanted.len() - MAX_FILES));
    }
    for path in wanted.into_iter().take(MAX_FILES) {
        // Rust outside a crate's sources (examples, build scripts) is left out.
        if path.ends_with(".rs") && !crates.iter().any(|c| c.modules.values().any(|f| f == path)) {
            continue;
        }
        // A file deleted but still listed is simply gone.
        if !root.join(path).exists() {
            continue;
        }
        match read_source(root, path) {
            Ok(text) if path.ends_with(".rs") => rust.insert(path.clone(), text),
            Ok(text) if crate::pyjava::lang_of(path).is_some() => parsed_elsewhere.insert(path.clone(), text),
            Ok(text) => scripts.insert(path.clone(), text),
            Err(why) => {
                skipped.push(format!("{path}: {why}"));
                None
            }
        };
    }

    let only_tests = test_files(&rust);
    rust.retain(|path, _| !only_tests.contains(path));
    let mut modules = Vec::new();
    for (path, text) in &rust {
        let parsed = syn::parse_file(text);
        let (mut uses, mut types) = (BTreeMap::new(), Vec::new());
        match &parsed {
            Ok(file) => {
                let (own, here) = crates.iter().enumerate().find_map(|(i, c)| c.modules.iter().find(|(_, f)| *f == path).map(|(m, _)| (i, m.clone()))).expect("only crate sources are read");
                let mut references = References { crates: &crates, own, here, aliases: HashMap::new(), found: BTreeMap::new() };
                references.declare(&file.items);
                file.items.iter().for_each(|item| references.visit_item(item));
                uses = references.found;
                uses.remove(path);
                types_of(&file.items, &mut types);
            }
            Err(why) => skipped.push(format!("{path}: not parsed ({why})")),
        }
        modules.push(Module { id: path.clone(), name: short_name(path), language: "rust", lines: text.lines().count(), area: String::new(), uses, types });
    }
    let mut script_uses = script_references(&scripts, &rust);
    for (path, text) in &scripts {
        modules.push(Module {
            id: path.clone(),
            name: short_name(path),
            language: language(path).unwrap_or("javascript"),
            lines: text.lines().count(),
            area: String::new(),
            uses: script_uses.remove(path).unwrap_or_default(),
            types: Vec::new(),
        });
    }
    for lang in [crate::pyjava::Lang::Python, crate::pyjava::Lang::Java] {
        let sources: BTreeMap<String, String> = parsed_elsewhere.iter().filter(|(p, _)| crate::pyjava::lang_of(p) == Some(lang)).map(|(p, t)| (p.clone(), t.clone())).collect();
        let mut trees = BTreeMap::new();
        for (path, text) in &sources {
            match crate::pyjava::parse(lang, text) {
                Some(tree) => {
                    trees.insert(path.clone(), tree);
                }
                None => skipped.push(format!("{path}: not parsed")),
            }
        }
        let read = match lang {
            crate::pyjava::Lang::Python => crate::pyjava::python(&sources, &trees),
            crate::pyjava::Lang::Java => crate::pyjava::java(&sources, &trees),
        };
        for (path, found) in read {
            if found.rough {
                skipped.push(format!("{path}: read in part, some of it did not parse"));
            }
            let text = &sources[&path];
            modules.push(Module { id: path.clone(), name: short_name(&path), language: language(&path).unwrap_or("python"), lines: text.lines().count(), area: String::new(), uses: found.uses, types: found.types });
        }
    }
    let present: BTreeSet<String> = modules.iter().map(|m| m.id.clone()).collect();
    for m in &mut modules {
        m.uses.retain(|target, _| present.contains(target));
    }

    // Areas: the repository's own grouping, and folders for the rest.
    let chosen: Option<AreasFile> = match read_source(root, AREAS_FILE) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(parsed) => Some(parsed),
            Err(why) => {
                skipped.push(format!("{AREAS_FILE}: {why}"));
                None
            }
        },
        Err(_) => None,
    };
    let mut areas: Vec<String> = Vec::new();
    for m in &mut modules {
        let named = chosen.as_ref().and_then(|file| file.areas.iter().find(|a| a.paths.iter().any(|p| m.id == *p || (p.ends_with('/') && m.id.starts_with(p.as_str())))));
        m.area = named.map_or_else(|| folder_area(&m.id), |a| a.name.clone());
    }
    for name in chosen.iter().flat_map(|f| f.areas.iter().map(|a| a.name.clone())).chain(modules.iter().map(|m| m.area.clone()).collect::<BTreeSet<_>>()) {
        if !areas.contains(&name) && modules.iter().any(|m| m.area == name) {
            areas.push(name);
        }
    }
    let order = chosen.as_ref().map(|f| f.order.clone()).unwrap_or_default();
    areas.sort_by_key(|a| order.iter().position(|o| o == a).unwrap_or(usize::MAX));
    let loops = loops(&modules);
    let areas_chosen = chosen.as_ref().is_some_and(|f| !f.areas.is_empty());
    Ok(RepoMap { root: root.display().to_string(), modules, loops, areas, areas_chosen, areas_ordered: !order.is_empty(), skipped })
}

/// Keeps the order to show areas in, in the repository's `.cockpit/map.json`;
/// an empty one forgets it. The rest of the file stays as it is.
pub fn save_order(root: &Path, order: &[String]) -> Result<()> {
    if order.len() > 500 || order.iter().any(|a| a.is_empty() || a.len() > 200 || a.chars().any(char::is_control)) {
        return Err(anyhow!("that is not an order of areas tayson can keep"));
    }
    let dir = root.join(".cockpit");
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) {
        return Err(anyhow!("{} is not a plain folder", dir.display()));
    }
    let path = root.join(AREAS_FILE);
    let mut file = match std::fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => return Err(anyhow!("{AREAS_FILE} is not a plain file")),
        Ok(_) => {
            let text = read_source(root, AREAS_FILE).map_err(|why| anyhow!("{AREAS_FILE}: {why}"))?;
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(serde_json::Value::Object(map)) => map,
                _ => return Err(anyhow!("{AREAS_FILE} is not valid, so it is left as it is")),
            }
        }
        Err(_) => serde_json::Map::new(),
    };
    if order.is_empty() {
        file.remove("order");
    } else {
        file.insert("order".to_string(), serde_json::json!(order));
    }
    std::fs::create_dir_all(&dir)?;
    let partial = dir.join(format!(".map-{}.partial", uuid::Uuid::new_v4().simple()));
    std::fs::write(&partial, serde_json::to_string_pretty(&file)? + "\n")?;
    if let Err(e) = std::fs::rename(&partial, &path) {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    Ok(())
}

// ---------------------------------------------------------------- changes

#[derive(Serialize, Debug)]
pub struct Checkout {
    pub path: String,
    pub branch: String,
    pub main: bool,
    /// The commit its changes are counted from: where it left the base.
    pub from: String,
    /// Lines added and removed in each file since the checkout left the base
    /// branch, committed or not.
    pub files: BTreeMap<String, (u64, u64)>,
}

#[derive(Serialize, Debug)]
pub struct Changes {
    pub base: String,
    pub checkouts: Vec<Checkout>,
}

pub fn changes(root: &Path) -> Result<Changes> {
    let (base, worktrees) = crate::gitview::worktrees_and_base(root)?;
    let mut checkouts = Vec::new();
    for w in worktrees {
        let dir = PathBuf::from(&w.path);
        if !dir.is_dir() {
            continue;
        }
        let mut files = BTreeMap::new();
        // Without a base to compare with, only uncommitted work shows.
        let from = crate::gitview::stdout(&dir, &["merge-base", &base, "HEAD"]).map_or_else(|_| "HEAD".to_string(), |s| s.trim().to_string());
        if let Ok(out) = crate::gitview::stdout(&dir, &["diff", "--numstat", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", &from, "--"]) {
            for entry in out.split('\0').filter(|e| !e.is_empty()) {
                let mut parts = entry.splitn(3, '\t');
                if let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next()) {
                    files.insert(path.to_string(), (added.parse().unwrap_or(0), removed.parse().unwrap_or(0)));
                }
            }
        }
        let new = crate::gitview::stdout(&dir, &["ls-files", "-z", "--others", "--exclude-standard"]).unwrap_or_default();
        for path in new.split('\0').filter(|p| !p.is_empty()).take(MAX_FILES) {
            let lines = read_source(&dir, path).map_or(0, |t| t.lines().count() as u64);
            files.insert(path.to_string(), (lines, 0));
        }
        checkouts.push(Checkout { branch: w.branch.unwrap_or_else(|| w.head.chars().take(7).collect()), path: w.path, main: w.main, from, files });
    }
    Ok(Changes { base, checkouts })
}

// ---------------------------------------------------------------- fingerprints

/// Tokens as text, without doc comments, which parse as attributes.
fn plain_tokens(tokens: TokenStream, out: &mut String) {
    let list: Vec<TokenTree> = tokens.into_iter().collect();
    let mut i = 0;
    while i < list.len() {
        if matches!(&list[i], TokenTree::Punct(p) if p.as_char() == '#') {
            let at = if matches!(list.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!') { i + 2 } else { i + 1 };
            if let Some(TokenTree::Group(g)) = list.get(at) {
                if g.stream().into_iter().next().is_some_and(|t| t.to_string() == "doc") {
                    i = at + 1;
                    continue;
                }
            }
        }
        match &list[i] {
            TokenTree::Group(g) => {
                out.push_str(&format!("{:?}(", g.delimiter()));
                plain_tokens(g.stream(), out);
                out.push_str(") ");
            }
            other => {
                out.push_str(&other.to_string());
                out.push(' ');
            }
        }
        i += 1;
    }
}

/// Every item of `items` called `name`; `Type::name` looks only inside that
/// type's `impl` blocks and trait.
fn named_items(items: &[syn::Item], of: Option<&str>, name: &str, out: &mut Vec<TokenStream>) {
    for item in items.iter().filter(|i| !is_test_only(item_attrs(i))) {
        let here = |ident: &syn::Ident| of.is_none() && ident == name;
        match item {
            syn::Item::Fn(i) if here(&i.sig.ident) => out.push(i.to_token_stream()),
            syn::Item::Struct(i) if here(&i.ident) => out.push(i.to_token_stream()),
            syn::Item::Enum(i) if here(&i.ident) => out.push(i.to_token_stream()),
            syn::Item::Const(i) if here(&i.ident) => out.push(i.to_token_stream()),
            syn::Item::Static(i) if here(&i.ident) => out.push(i.to_token_stream()),
            syn::Item::Type(i) if here(&i.ident) => out.push(i.to_token_stream()),
            syn::Item::Trait(i) => {
                if here(&i.ident) {
                    out.push(i.to_token_stream());
                } else if of.is_some_and(|of| i.ident == of) {
                    out.extend(i.items.iter().filter(|m| matches!(m, syn::TraitItem::Fn(f) if f.sig.ident == name)).map(ToTokens::to_token_stream));
                }
            }
            syn::Item::Impl(i) => {
                let target = match &*i.self_ty {
                    syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
                    _ => None,
                };
                if of.map_or(true, |of| target.as_deref() == Some(of)) {
                    for member in &i.items {
                        if matches!(member, syn::ImplItem::Fn(f) if f.sig.ident == name && !is_test_only(&f.attrs)) {
                            out.push(member.to_token_stream());
                        }
                    }
                }
            }
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    named_items(inner, of, name, out);
                }
            }
            _ => {}
        }
    }
}

/// What the code a link points at amounts to, as a hash: None if it is not
/// there. For Rust, Python and Java, layout and comments do not count (nor
/// tests in Rust); a link can name one item (`function`, `Type`, or
/// `Type::method`). Other files are taken whole, with either kind of line
/// ending.
pub fn fingerprint(root: &Path, path: &str, item: Option<&str>) -> Result<Option<String>> {
    if !root.join(path).exists() {
        return Ok(None);
    }
    let text = read_source(root, path).map_err(|why| anyhow!("{path}: {why}"))?;
    fingerprint_text(path, &text, item)
}

/// The most lines of an excerpt.
const EXCERPT_LINES: usize = 60;

/// Where a link points, to be shown: its first line's number and its text. For
/// a whole file, the start of it.
pub fn excerpt(root: &Path, path: &str, item: Option<&str>) -> Result<Option<(usize, String)>> {
    if !root.join(path).exists() {
        return Ok(None);
    }
    let text = read_source(root, path).map_err(|why| anyhow!("{path}: {why}"))?;
    let lines: Vec<&str> = text.lines().collect();
    let (first, last) = match item {
        None => (1, lines.len()),
        Some(item) if crate::pyjava::lang_of(path).is_some() => {
            let lang = crate::pyjava::lang_of(path).expect("checked above");
            let Some(found) = crate::pyjava::lines_of(lang, &text, item) else { return Ok(None) };
            found
        }
        Some(item) => {
            let file = syn::parse_file(&text).map_err(|why| anyhow!("{path} does not parse: {why}"))?;
            let mut found = Vec::new();
            let (of, name) = item.rsplit_once("::").map_or((None, item), |(of, name)| (Some(of), name));
            named_items(&file.items, of, name, &mut found);
            let Some(tokens) = found.into_iter().next() else { return Ok(None) };
            let all: Vec<TokenTree> = tokens.into_iter().collect();
            let (Some(a), Some(b)) = (all.first(), all.last()) else { return Ok(None) };
            (a.span().start().line, b.span().end().line)
        }
    };
    let shown: Vec<&str> = lines.iter().skip(first.saturating_sub(1)).take((last + 1).saturating_sub(first).min(EXCERPT_LINES)).copied().collect();
    let more = if last + 1 > first + EXCERPT_LINES { "\n…" } else { "" };
    Ok(Some((first.max(1), format!("{}{more}", shown.join("\n")))))
}

/// The same for a file as it was in `commit`.
pub fn fingerprint_at(root: &Path, commit: &str, path: &str, item: Option<&str>) -> Result<Option<String>> {
    match crate::gitview::stdout(root, &["show", "--no-textconv", &format!("{commit}:{path}")]) {
        Ok(text) => fingerprint_text(path, &text.replace("\r\n", "\n"), item),
        // It was not there then.
        Err(_) => Ok(None),
    }
}

fn fingerprint_text(path: &str, text: &str, item: Option<&str>) -> Result<Option<String>> {
    use sha1::{Digest, Sha1};
    let meaning = if path.ends_with(".rs") {
        let file = syn::parse_file(text).map_err(|why| anyhow!("{path} does not parse: {why}"))?;
        let mut found = Vec::new();
        match item {
            Some(item) => {
                let (of, name) = item.rsplit_once("::").map_or((None, item), |(of, name)| (Some(of), name));
                named_items(&file.items, of, name, &mut found);
                if found.is_empty() {
                    return Ok(None);
                }
            }
            None => found.extend(file.items.iter().filter(|i| !is_test_only(item_attrs(i))).map(ToTokens::to_token_stream)),
        }
        let mut out = String::new();
        found.into_iter().for_each(|tokens| plain_tokens(tokens, &mut out));
        out
    } else if let Some(lang) = crate::pyjava::lang_of(path) {
        match crate::pyjava::meaning(lang, text, item) {
            Some(meaning) => meaning,
            None if item.is_some() => return Ok(None),
            None => return Err(anyhow!("{path} could not be parsed")),
        }
    } else if item.is_some() {
        return Err(anyhow!("{path}: one item of a file can be linked only in Rust, Python and Java; link the whole file"));
    } else {
        text.to_string()
    };
    Ok(Some(Sha1::digest(meaning.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()))
}

#[cfg(test)]
#[path = "repomap_tests.rs"]
pub(crate) mod tests;
