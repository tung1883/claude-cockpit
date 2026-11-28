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
