use super::*;
use crate::repomap;

fn uses(map: &repomap::RepoMap, id: &str) -> Vec<String> {
    map.modules.iter().find(|m| m.id == id).unwrap_or_else(|| panic!("{id} is not mapped")).uses.keys().cloned().collect()
}

fn type_of<'a>(map: &'a repomap::RepoMap, id: &str, name: &str) -> &'a TypeInfo {
    map.modules.iter().find(|m| m.id == id).unwrap().types.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} is not in {id}"))
}

#[test]
fn python_imports_lead_to_the_files_they_mean() {
    let root = repomap::tests::repo(
        "py-imports",
        &[
            ("src/shop/__init__.py", "from .cart import Cart\n"),
            ("src/shop/cart.py", "import os\nfrom shop.money import Money\nfrom . import tax\n\nclass Cart:\n    pass\n"),
            ("src/shop/money.py", "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shop.cart import Cart\n"),
            ("src/shop/tax.py", "from ..shop import money\n"),
            ("src/shop/pay/__init__.py", ""),
            ("src/shop/pay/card.py", "from .. import money\nfrom ...shop.cart import Cart\nimport shop.pay\n"),
            ("scripts/run.py", "import helper\nfrom shop import cart as c\nimport shop.money as m\n"),
            ("scripts/helper.py", "import json\n"),
            ("tests/test_cart.py", "from shop.cart import Cart\n"),
            ("src/shop/conftest.py", ""),
        ],
    );
    let map = repomap::scan(&root).unwrap();
    assert_eq!(uses(&map, "src/shop/__init__.py"), ["src/shop/cart.py"]);
    assert_eq!(uses(&map, "src/shop/cart.py"), ["src/shop/money.py", "src/shop/tax.py"]);
    assert_eq!(uses(&map, "src/shop/money.py"), ["src/shop/cart.py"], "an import for type checking still counts");
    assert_eq!(uses(&map, "src/shop/tax.py"), ["src/shop/money.py"]);
    assert_eq!(uses(&map, "src/shop/pay/card.py"), ["src/shop/cart.py", "src/shop/money.py", "src/shop/pay/__init__.py"]);
    assert_eq!(uses(&map, "scripts/run.py"), ["scripts/helper.py", "src/shop/cart.py", "src/shop/money.py"]);
    assert!(!map.modules.iter().any(|m| m.id.contains("test") || m.id.contains("conftest")), "tests are left out");
    assert_eq!(map.modules.iter().find(|m| m.id == "src/shop/pay/__init__.py").unwrap().name, "pay/__init__.py");
    assert!(map.loops.iter().any(|l| l.contains(&"src/shop/cart.py".to_string())));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn python_classes_have_their_fields_methods_and_bases() {
    let root = repomap::tests::repo(
        "py-types",
        &[(
            "app/models.py",
            "from dataclasses import dataclass\nfrom enum import Enum\nfrom typing import Protocol\n\n@dataclass\nclass Item:\n    \"\"\"Doc.\"\"\"\n    name: str\n    price: int = 0\n    LIMIT = 9\n\n    def total(self) -> int:\n        return self.price\n\n    def _hidden(self):\n        pass\n\nclass Cart(Base, Generic[T], metaclass=Meta):\n    def __init__(self, owner: str):\n        self.items: list[Item] = []\n        self.owner = owner\n        if owner:\n            self.note: Item | None = None\n        def inner():\n            self.not_a_field = 1\n\n    @property\n    def size(self):\n        return len(self.items)\n\nclass Colour(Enum):\n    RED = 1\n    GREEN = 2\n    _ignore_ = []\n\nclass Saver(Protocol):\n    def save(self) -> None: ...\n\nclass _Private:\n    pass\n",
        )],
    );
    let map = repomap::scan(&root).unwrap();
    let item = type_of(&map, "app/models.py", "Item");
    assert_eq!((item.kind, item.public, item.line), ("class", true, 5));
    assert_eq!(item.fields.iter().map(|f| (f.name.as_str(), f.ty.as_str())).collect::<Vec<_>>(), [("name", "str"), ("price", "int")]);
    assert_eq!(item.methods, ["total"]);
    let cart = type_of(&map, "app/models.py", "Cart");
    assert_eq!(cart.fields.iter().map(|f| (f.name.as_str(), f.ty.as_str())).collect::<Vec<_>>(), [("items", "list[Item]"), ("owner", ""), ("note", "Item | None")]);
    assert_eq!(cart.fields[0].mentions, ["list", "Item"]);
    assert_eq!((cart.methods.as_slice(), cart.implements.as_slice()), (["size".to_string()].as_slice(), ["Base".to_string(), "Generic".to_string()].as_slice()));
    let colour = type_of(&map, "app/models.py", "Colour");
    assert_eq!((colour.kind, colour.variants.as_slice()), ("enum", ["RED".to_string(), "GREEN".to_string()].as_slice()));
    assert_eq!(type_of(&map, "app/models.py", "Saver").kind, "interface");
    assert!(!type_of(&map, "app/models.py", "_Private").public);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn java_types_are_found_through_imports_and_the_package() {
    let main = "src/main/java/com/acme";
    let files = [
        (format!("{main}/shop/Cart.java"), "package com.acme.shop;\n\nimport com.acme.money.Money;\nimport com.acme.util.*;\nimport static com.acme.util.Strings.trim;\nimport java.util.List;\n\n/** A cart. */\npublic class Cart extends Base<Item> implements Saver, Comparable<Cart> {\n  private final List<Item> items;\n  Money total;\n  static int COUNT;\n  public Cart() {}\n  public void add(Item item) { Log.write(trim(\"x\")); }\n  public void add(Item item, int n) {}\n  void hidden() {}\n}\n"),
        (format!("{main}/shop/Item.java"), "package com.acme.shop;\npublic record Item(String name, Money price) {}\n"),
        (format!("{main}/shop/Base.java"), "package com.acme.shop;\nabstract class Base<T> {}\n"),
        (format!("{main}/shop/Saver.java"), "package com.acme.shop;\npublic interface Saver extends AutoCloseable { void save(); private void no() {} }\n"),
        (format!("{main}/money/Money.java"), "package com.acme.money;\npublic enum Money implements java.io.Serializable { EUR, USD; public int cents() { return 0; } }\n"),
        (format!("{main}/util/Log.java"), "package com.acme.util;\npublic final class Log { public static void write(String s) {} }\n"),
        (format!("{main}/util/Strings.java"), "package com.acme.util;\npublic final class Strings { public static String trim(String s) { return s; } }\n"),
        ("src/test/java/com/acme/shop/CartTest.java".to_string(), "package com.acme.shop;\nclass CartTest { Cart c; }\n"),
    ];
    let borrowed: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let root = repomap::tests::repo("java", &borrowed);
    let map = repomap::scan(&root).unwrap();
    let cart = format!("{main}/shop/Cart.java");
    let others = |name: &str| format!("{main}/{name}.java");
    assert_eq!(uses(&map, &cart), [others("money/Money"), others("shop/Base"), others("shop/Item"), others("shop/Saver"), others("util/Log"), others("util/Strings")]);
    assert_eq!(map.modules.iter().find(|m| m.id == cart).unwrap().uses[&others("shop/Item")], 4, "each use counts");
    assert!(uses(&map, &others("shop/Item")).is_empty(), "Money is in another package and not imported");
    assert!(!map.modules.iter().any(|m| m.id.contains("src/test/")));
    assert_eq!(map.modules.iter().find(|m| m.id == cart).unwrap().area, "com/acme/shop");

    let t = type_of(&map, &cart, "Cart");
    assert_eq!((t.kind, t.public), ("class", true));
    assert_eq!(t.fields.iter().map(|f| (f.name.as_str(), f.ty.as_str())).collect::<Vec<_>>(), [("items", "List<Item>"), ("total", "Money")]);
    assert_eq!(t.methods, ["add"]);
    assert_eq!(t.implements, ["Base", "Saver", "Comparable"]);
    let item = type_of(&map, &others("shop/Item"), "Item");
    assert_eq!((item.kind, item.fields.len()), ("record", 2));
    assert!(!type_of(&map, &others("shop/Base"), "Base").public);
    assert_eq!(type_of(&map, &others("shop/Saver"), "Saver").methods, ["save"]);
    let money = type_of(&map, &others("money/Money"), "Money");
    assert_eq!((money.kind, money.variants.as_slice(), money.methods.as_slice()), ("enum", ["EUR".to_string(), "USD".to_string()].as_slice(), ["cents".to_string()].as_slice()));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_item_is_its_code_without_comments_or_layout() {
    let py = "class Cart:\n    \"\"\"Doc.\"\"\"\n    def add(self, x):\n        if x:\n            self.n = 1\n        return x\n\n@cache\ndef total():\n    return 1\n";
    let same = "class Cart:\n    \"\"\"Other words.\"\"\"\n    # a comment\n    def add(self,   x):\n        if x:  # why\n            self.n = 1\n\n        return x\n\n@cache\ndef total():\n    return 1\n";
    // The return moved inside the `if`: the same words, other code.
    let moved = "class Cart:\n    def add(self, x):\n        if x:\n            self.n = 1\n            return x\n\n@cache\ndef total():\n    return 1\n";
    let m = |text: &str, item: Option<&str>| meaning(Lang::Python, text, item);
    assert_eq!(m(py, Some("Cart::add")), m(same, Some("Cart::add")));
    assert_eq!(m(py, None), m(same, None));
    assert_ne!(m(py, Some("Cart::add")), m(moved, Some("Cart::add")));
    assert_eq!(m(py, Some("total")), m(moved, Some("total")));
    assert!(m(py, Some("Cart::gone")).is_none() && m(py, Some("Nope")).is_none());
    assert_eq!(lines_of(Lang::Python, py, "total"), Some((8, 10)), "with its decorator");
    assert_eq!(lines_of(Lang::Python, py, "Cart::add"), Some((3, 6)));

    let java = "class A {\n  /** Doc. */\n  void run() { go(1); }\n  void run(int n) {}\n}\nenum E { X; void f() {} }\n";
    let other = "class A {\n  // note\n  void run() {\n    go(1);\n  }\n  void run(int n) {}\n}\nenum E { X; void f() {} }\n";
    let j = |text: &str, item: Option<&str>| meaning(Lang::Java, text, item);
    assert_eq!(j(java, Some("A::run")), j(other, Some("A::run")), "both overloads, either way laid out");
    assert_ne!(j(java, Some("A::run")), j(&java.replace("go(1)", "go(2)"), Some("A::run")));
    assert!(j(java, Some("E::f")).is_some() && j(java, Some("A::walk")).is_none());
    assert_eq!(lines_of(Lang::Java, java, "A::run"), Some((3, 3)));
}

#[test]
fn links_to_python_and_java_items_are_fingerprinted_and_shown() {
    let root = repomap::tests::repo("py-links", &[("app/cart.py", "class Cart:\n    def add(self):\n        return 1\n"), ("App.java", "class App { void go() {} }\n")]);
    let before = repomap::fingerprint(&root, "app/cart.py", Some("Cart::add")).unwrap();
    assert!(before.is_some());
    std::fs::write(root.join("app/cart.py"), "# moved\nclass Cart:\n\n    def add(self):\n        return 1\n").unwrap();
    assert_eq!(repomap::fingerprint(&root, "app/cart.py", Some("Cart::add")).unwrap(), before);
    assert_eq!(repomap::excerpt(&root, "app/cart.py", Some("Cart::add")).unwrap(), Some((4, "    def add(self):\n        return 1".to_string())));
    assert!(repomap::fingerprint(&root, "App.java", Some("App::go")).unwrap().is_some());
    assert!(repomap::fingerprint(&root, "App.java", Some("App::stop")).unwrap().is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn go_names_lead_to_the_files_that_declare_them() {
    let root = repomap::tests::repo(
        "go",
        &[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("store/account.go", "package store\n\nimport (\n\t\"fmt\"\n\tq \"example.com/app/quota\"\n\t_ \"example.com/app/plugins\"\n)\n\n// Account is one login.\ntype Account struct {\n\tName  string\n\tUsage *q.Reading\n\tLimits\n\thidden int\n}\n\nfunc (a *Account) Save() error { fmt.Println(a.Name); return q.Check(a.Usage) }\n\nfunc (a Account) mine() {}\n\nfunc New(name string) Account { return Account{Name: name, Limits: Defaults()} }\n"),
            ("store/limits.go", "package store\n\ntype Limits struct{ Max int }\n\nfunc Defaults() Limits { return Limits{Max: 3} }\n"),
            ("store/saver.go", "package store\n\ntype Saver interface {\n\tfmt.Stringer\n\tSave() error\n}\n"),
            ("quota/quota.go", "package quota\n\ntype Reading struct{ Pct int }\n\nfunc Check(r *Reading) error { return nil }\n"),
            ("plugins/plugins.go", "package plugins\n"),
            ("store/account_test.go", "package store\n\nfunc TestNew() { New(\"x\") }\n"),
        ],
    );
    let map = repomap::scan(&root).unwrap();
    assert_eq!(uses(&map, "store/account.go"), ["quota/quota.go", "store/limits.go"]);
    assert_eq!(map.modules.iter().find(|m| m.id == "store/account.go").unwrap().uses["quota/quota.go"], 2, "q.Reading and q.Check");
    assert!(uses(&map, "store/limits.go").is_empty());
    assert!(!map.modules.iter().any(|m| m.id.ends_with("_test.go")), "tests are left out");
    assert_eq!(map.modules.iter().find(|m| m.id == "store/account.go").unwrap().language, "go");

    let account = type_of(&map, "store/account.go", "Account");
    assert_eq!((account.kind, account.public), ("struct", true));
    assert_eq!(account.fields.iter().map(|f| (f.name.as_str(), f.ty.as_str())).collect::<Vec<_>>(), [("Name", "string"), ("Usage", "*q.Reading"), ("Limits", "Limits"), ("hidden", "int")]);
    assert_eq!(account.methods, ["Save"], "exported methods only");
    let saver = type_of(&map, "store/saver.go", "Saver");
    assert_eq!((saver.kind, saver.methods.as_slice(), saver.implements.as_slice()), ("interface", ["Save".to_string()].as_slice(), ["Stringer".to_string()].as_slice()));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn c_and_cpp_includes_lead_to_the_headers_they_mean() {
    let root = repomap::tests::repo(
        "clike",
        &[
            ("src/store/account.c", "#include \"account.h\"\n#include \"../quota/quota.h\"\n#include <stdio.h>\n#ifdef DEBUG\n#include \"debug.h\"\n#endif\nint account_save(account_t *a) { return quota_check(a->usage); }\n"),
            ("src/store/account.h", "#ifndef ACCOUNT_H\n#define ACCOUNT_H\n#include <quota/quota.h>\ntypedef struct { char *name; struct reading *usage; int counts[4]; } account_t;\nenum kind { KIND_A, KIND_B };\nint account_save(account_t *a);\n#endif\n"),
            ("src/quota/quota.h", "struct reading { int pct; };\nint quota_check(struct reading *r);\n"),
            ("src/store/debug.h", "void trace(void);\n"),
            ("src/stdio.h", "/* not the system's */\n"),
            ("app/main.cpp", "#include \"store/account.h\"\n#include \"shop.hpp\"\nint main() { return 0; }\n"),
            ("app/shop.hpp", "#pragma once\n#include <string>\nnamespace shop {\nclass Cart : public Base, private Log {\n  int secret_;\npublic:\n  Cart();\n  ~Cart();\n  void add(const std::string &item);\n  int size() const { return n_; }\n  std::vector<Item> items;\nprivate:\n  void hidden();\n  int n_;\n};\nstruct Item { std::string name; };\nenum class Kind { A, B };\n}\n"),
            ("app/shop.cpp", "#include \"shop.hpp\"\nnamespace shop {\nvoid Cart::add(const std::string &item) { items.push_back({item}); }\n}\n"),
            ("tests/account_test.c", "#include \"../src/store/account.h\"\n"),
        ],
    );
    let map = repomap::scan(&root).unwrap();
    assert_eq!(uses(&map, "src/store/account.c"), ["src/quota/quota.h", "src/store/account.h", "src/store/debug.h"], "a quoted include, beside it first; <stdio.h> is the system's");
    assert_eq!(uses(&map, "src/store/account.h"), ["src/quota/quota.h"], "an angled include with a folder, as through an include folder");
    assert_eq!(uses(&map, "app/main.cpp"), ["app/shop.hpp", "src/store/account.h"]);
    assert_eq!(uses(&map, "app/shop.cpp"), ["app/shop.hpp"]);
    assert!(!map.modules.iter().any(|m| m.id.starts_with("tests/")));
    assert_eq!(map.modules.iter().find(|m| m.id == "app/shop.hpp").unwrap().language, "cpp");
    assert_eq!(map.modules.iter().find(|m| m.id == "src/store/account.h").unwrap().language, "c");

    let account = type_of(&map, "src/store/account.h", "account_t");
    assert_eq!(account.kind, "struct");
    assert_eq!(account.fields.iter().map(|f| (f.name.as_str(), f.ty.as_str())).collect::<Vec<_>>(), [("name", "char*"), ("usage", "struct reading*"), ("counts", "int[]")]);
    assert_eq!(type_of(&map, "src/store/account.h", "kind").variants, ["KIND_A", "KIND_B"]);
    let cart = type_of(&map, "app/shop.hpp", "Cart");
    assert_eq!(cart.kind, "class");
    assert_eq!(cart.methods, ["add", "size"], "public ones, without the constructor and destructor");
    assert_eq!(cart.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["secret_", "items", "n_"]);
    assert_eq!(cart.implements, ["Base", "Log"]);
    assert_eq!(type_of(&map, "app/shop.hpp", "Item").fields[0].ty, "std::string");
    assert_eq!(type_of(&map, "app/shop.hpp", "Kind").variants, ["A", "B"]);
    let tree = parse(Lang::Cpp, "template <typename T> struct box { T v; };\ntemplate <> struct box<int> { int v; };\nstruct ns::outer { int x; };\n").unwrap();
    let names: Vec<String> = clike::types_for_tests(tree.root_node(), "template <typename T> struct box { T v; };\ntemplate <> struct box<int> { int v; };\nstruct ns::outer { int x; };\n").into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["box", "outer"], "a specialization is not a type of its own");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn zig_imports_and_their_uses_count() {
    let root = repomap::tests::repo(
        "zig",
        &[
            ("src/main.zig", "const std = @import(\"std\");\nconst store = @import(\"store/account.zig\");\npub fn main() void { _ = store.Account; _ = store.new(\"x\"); }\ntest \"main\" { _ = store.new(\"y\"); }\n"),
            ("src/store/account.zig", "const quota = @import(\"../quota.zig\");\npub const Account = struct {\n    name: []const u8,\n    usage: quota.Reading,\n    pub fn save(self: *Account) !void { try quota.check(self.usage); }\n    fn hidden() void {}\n};\npub const Kind = enum { a, b };\nconst Private = struct {};\npub fn new(name: []const u8) Account { return .{ .name = name, .usage = undefined }; }\n"),
            ("src/quota.zig", "pub const Reading = struct { pct: u8 };\npub fn check(r: Reading) !void { _ = r; }\n"),
            ("tests/account_test.zig", "const a = @import(\"../src/store/account.zig\");\n"),
        ],
    );
    let map = repomap::scan(&root).unwrap();
    assert_eq!(uses(&map, "src/main.zig"), ["src/store/account.zig"]);
    assert_eq!(map.modules.iter().find(|m| m.id == "src/main.zig").unwrap().uses["src/store/account.zig"], 3, "the import and two uses; not the test block's");
    assert_eq!(uses(&map, "src/store/account.zig"), ["src/quota.zig"]);
    assert!(!map.modules.iter().any(|m| m.id.starts_with("tests/")));
    let account = type_of(&map, "src/store/account.zig", "Account");
    assert_eq!((account.kind, account.public), ("struct", true));
    assert_eq!(account.fields.iter().map(|f| (f.name.as_str(), f.ty.as_str())).collect::<Vec<_>>(), [("name", "[]const u8"), ("usage", "quota.Reading")]);
    assert_eq!(account.methods, ["save"]);
    assert_eq!(type_of(&map, "src/store/account.zig", "Kind").variants, ["a", "b"]);
    assert!(!type_of(&map, "src/store/account.zig", "Private").public);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn go_c_cpp_and_zig_items_are_their_code_without_comments_or_layout() {
    let go = "package store\n\n// Save keeps it.\nfunc (a *Account) Save() error { return nil }\n\nfunc New() Account { return Account{} }\n\ntype Saver interface { Save() error }\n\nconst Max = 3\n";
    let go2 = "package store\n\nfunc (a *Account) Save() error {\n\treturn nil // done\n}\n\nfunc New() Account { return Account{} }\n\ntype Saver interface { Save() error }\n\nconst Max = 3\n";
    let g = |text: &str, item: &str| meaning(Lang::Go, text, Some(item));
    assert_eq!(g(go, "Account::Save"), g(go2, "Account::Save"));
    assert_ne!(g(go, "Account::Save"), g(&go.replace("return nil }", "return err }"), "Account::Save"));
    assert!(g(go, "New").is_some() && g(go, "Saver::Save").is_some() && g(go, "Max").is_some() && g(go, "Account::Gone").is_none());
    assert_eq!(lines_of(Lang::Go, go, "Account::Save"), Some((4, 4)));

    let cpp = "namespace shop {\nclass Cart {\npublic:\n  void add(int n);\n  int size() const { return n_; }\n};\n/* out of line */\nvoid Cart::add(int n) { n_ += n; }\n}\nint total() { return 0; }\n";
    let c = |text: &str, item: &str| meaning(Lang::Cpp, text, Some(item));
    assert_eq!(c(cpp, "Cart::add"), c(&cpp.replace("/* out of line */\n", "").replace("{ n_ += n; }", "{\n  n_ += n;\n}"), "Cart::add"));
    assert_ne!(c(cpp, "Cart::add"), c(&cpp.replace("n_ += n", "n_ -= n"), "Cart::add"));
    assert_eq!(lines_of(Lang::Cpp, cpp, "Cart::add"), Some((8, 8)), "the definition, not the declaration");
    assert_eq!(lines_of(Lang::Cpp, cpp, "Cart::size"), Some((5, 5)));
    assert_eq!(lines_of(Lang::Cpp, cpp, "Cart"), Some((2, 6)));
    assert_eq!(lines_of(Lang::Cpp, cpp, "shop::Cart"), Some((2, 6)));
    assert!(c(cpp, "total").is_some() && c(cpp, "Cart::gone").is_none());
    let header = "typedef struct { int pct; } reading_t;\nint check(reading_t *r);\n";
    let hooks = "typedef struct { void *(*allocate)(size_t size); void (*deallocate)(void *p); } hooks;\n";
    let tree = parse(Lang::C, hooks).unwrap();
    let found = clike::types_for_tests(tree.root_node(), hooks);
    assert_eq!(found[0].fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["allocate", "deallocate"], "pointers to functions are fields");
    assert!(found[0].methods.is_empty());
    assert_eq!(lines_of(Lang::C, header, "check"), Some((2, 2)), "a declaration when there is no definition");
    assert_eq!(lines_of(Lang::C, header, "reading_t"), Some((1, 1)));

    let zig = "const std = @import(\"std\");\npub const Account = struct {\n    name: []const u8,\n    // keeps it\n    pub fn save(self: *Account) void { _ = self; }\n};\npub fn new() Account { return undefined; }\n";
    let z = |text: &str, item: &str| meaning(Lang::Zig, text, Some(item));
    assert_eq!(z(zig, "Account::save"), z(&zig.replace("    // keeps it\n", ""), "Account::save"));
    assert!(z(zig, "new").is_some() && z(zig, "Account").is_some() && z(zig, "Account::gone").is_none());
    assert_eq!(lines_of(Lang::Zig, zig, "Account::save"), Some((5, 5)));
}

#[test]
fn a_c_header_written_for_cpp_is_read_as_cpp() {
    let header = "#pragma once\nnamespace shop { class Cart { public: void add(); }; }\n";
    assert_eq!(lang_of("app/shop.h"), Some(Lang::C));
    assert!(looks_cpp(header) && !looks_cpp("typedef struct { int pct; } reading_t;\n"));
    assert!(is_test("test.c") && is_test("src/tests/a.cc") && is_test("x/foo_unittest.cc") && !is_test("src/testing.c") && !is_test("src/contest.c"));
    assert!(!parse(Lang::C, header).unwrap().root_node().has_error());
    assert_eq!(lines_of(Lang::C, header, "Cart::add"), Some((2, 2)));
}

