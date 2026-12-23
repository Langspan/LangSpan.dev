//! What is extracted from each supported language, and what a change to an
//! exported symbol looks like.
use langspan_graph::{Change, FileGraph, Language, SymbolChange, SymbolKind, diff, extract};

fn names(graph: &FileGraph) -> Vec<(&str, SymbolKind, bool)> {
    graph
        .symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.exported))
        .collect()
}

/// The graph of `source`, which must parse whole and define exactly what
/// `expected` lists, a row each: first and last line, whether another file
/// can reach it, kind, name and signature.
fn defines(language: Language, source: &str, expected: &str) -> FileGraph {
    let graph = extract(language, source.as_bytes()).unwrap();
    assert!(!graph.partial, "{language:?}");
    let found: Vec<String> = graph
        .symbols
        .iter()
        .map(|symbol| {
            let reach = if symbol.exported {
                "exported"
            } else {
                "hidden"
            };
            format!(
                "{}-{} {reach} {} {}: {}",
                symbol.line,
                symbol.end_line,
                symbol.kind.name(),
                symbol.name,
                symbol.signature
            )
        })
        .collect();
    let expected: Vec<&str> = expected.trim().lines().map(str::trim).collect();
    assert_eq!(found, expected, "{language:?}");
    graph
}

fn imports(graph: &FileGraph) -> Vec<&str> {
    graph.imports.iter().map(|i| i.name.as_str()).collect()
}

/// What `diff` says of two versions of one file.
fn changed(language: Language, before: &str, after: &str) -> Vec<SymbolChange> {
    diff(
        &extract(language, before.as_bytes()).unwrap(),
        &extract(language, after.as_bytes()).unwrap(),
    )
}

/// The change of one signature, as `diff` reports it.
fn resigned(name: &str, kind: SymbolKind, before: &str, after: &str) -> [SymbolChange; 1] {
    [SymbolChange {
        name: name.into(),
        kind,
        change: Change::SignatureChanged {
            before: before.into(),
            after: after.into(),
        },
    }]
}

fn refers(graph: &FileGraph, name: &str) -> bool {
    graph
        .references
        .iter()
        .any(|reference| reference.name == name)
}

#[test]
fn rust_definitions_references_and_imports() {
    let source = r#"
use crate::store::Store;
pub struct Upload { pub path: String }
pub trait Gate { fn allow(&self, user: &str) -> bool; }
impl Upload {
    pub fn send(&self, store: &Store) -> bool { store.put(&self.path) }
    fn private(&self) {}
}
pub fn upload(path: &str, retries: u32) -> bool { helper(path) }
fn helper(_: &str) -> bool { true }
pub const LIMIT: usize = 255;
"#;
    let graph = extract(Language::Rust, source.as_bytes()).unwrap();
    assert!(!graph.partial);
    assert_eq!(
        names(&graph),
        [
            ("Upload", SymbolKind::Type, true),
            ("Gate", SymbolKind::Interface, true),
            ("allow", SymbolKind::Method, false),
            ("send", SymbolKind::Method, true),
            ("private", SymbolKind::Method, false),
            ("upload", SymbolKind::Function, true),
            ("helper", SymbolKind::Function, false),
            ("LIMIT", SymbolKind::Constant, true),
        ]
    );
    let upload = graph.symbols.iter().find(|s| s.name == "upload").unwrap();
    assert_eq!(
        upload.signature,
        "pub fn upload(path: &str, retries: u32) -> bool"
    );
    assert_eq!((upload.line, upload.end_line), (9, 9));
    assert!(refers(&graph, "helper") && refers(&graph, "Store") && refers(&graph, "put"));
    assert_eq!(graph.imports[0].name, "crate::store::Store");
    assert_eq!(
        graph
            .references
            .iter()
            .filter(|r| r.name == "upload")
            .count(),
        0
    );
}

#[test]
fn python_typescript_and_go_follow_their_own_export_rules() {
    let python = extract(
        Language::Python,
        b"from app.store import Store\nclass Upload:\n    def send(self, store):\n        return store.put(self)\ndef _hidden():\n    pass\ndef upload(path, retries=3):\n    return _hidden()\n",
    )
    .unwrap();
    assert_eq!(
        names(&python),
        [
            ("Upload", SymbolKind::Type, true),
            ("send", SymbolKind::Method, true),
            ("_hidden", SymbolKind::Function, false),
            ("upload", SymbolKind::Function, true),
        ]
    );
    assert_eq!(python.symbols[3].signature, "def upload(path, retries=3)");
    assert_eq!(python.imports[0].name, "app.store");

    let typescript = extract(
        Language::TypeScript,
        b"import { Store } from './store';\nexport interface Gate { allow(user: string): boolean }\nexport function upload(path: string, retries: number): boolean { return helper(path) }\nfunction helper(p: string) { return true }\nexport const send = async (store: Store) => store.put();\nexport class Uploader { run(): void {} }\n",
    )
    .unwrap();
    assert_eq!(
        names(&typescript),
        [
            ("Gate", SymbolKind::Interface, true),
            ("allow", SymbolKind::Method, true),
            ("upload", SymbolKind::Function, true),
            ("helper", SymbolKind::Function, false),
            ("send", SymbolKind::Function, true),
            ("Uploader", SymbolKind::Type, true),
            ("run", SymbolKind::Method, true),
        ]
    );
    assert_eq!(typescript.imports[0].name, "./store");
    assert!(refers(&typescript, "helper") && refers(&typescript, "Store"));

    let go = extract(
        Language::Go,
        b"package app\nimport \"fmt\"\ntype Upload struct{ Path string }\nfunc (u Upload) Send() bool { return helper(u.Path) }\nfunc helper(p string) bool { fmt.Println(p); return true }\nfunc Upload2(path string, retries int) bool { return true }\n",
    )
    .unwrap();
    assert_eq!(
        names(&go),
        [
            ("Upload", SymbolKind::Type, true),
            ("Send", SymbolKind::Method, true),
            ("helper", SymbolKind::Function, false),
            ("Upload2", SymbolKind::Function, true),
        ]
    );
    assert_eq!(go.imports[0].name, "fmt");
    assert!(Language::for_path("src/app.tsx") == Some(Language::Tsx));
    assert!(Language::for_path("README.md").is_none() && Language::for_path("Makefile").is_none());
}

/// A Java source file as a Maven or Gradle project lays it out, with every
/// kind of definition the language has. Java has no free functions: every
/// method and constructor belongs to a type.
const ORDERS_JAVA: &str = r#"package shop;

import java.util.List;
import java.util.*;
import static java.util.Objects.requireNonNull;

/** Places orders. */
@Service
public class Orders extends Base implements Placer {
    public static final int LIMIT = 255;
    static final String PREFIX = "o-", SUFFIX = "-x";
    private int count;

    public Orders(Cart cart) {
        this.count = 0;
    }

    @Override
    public Order place(Cart cart) {
        return helper(cart);
    }

    protected <T> List<T> history(int limit) throws java.io.IOException {
        return List.of();
    }

    private Order helper(Cart cart) {
        return new Order(requireNonNull(cart));
    }

    void packagePrivate() {}

    public enum Status {
        OPEN,
        CLOSED;

        public boolean done() {
            return this == CLOSED;
        }
    }

    public record Line(String sku, int quantity) {}

    public void run() {
        Runnable task = new Runnable() {
            public void tick() {}
        };
    }
}

interface Placer {
    int MAX = 3;

    Order place(Cart cart);

    private void secret() {}
}

public @interface Audited {
    String value();
}
"#;

/// Exported is what another package can reach: `protected` members, which
/// subclasses elsewhere see, and annotation elements, which are public, but
/// not package-private ones, and no member of an anonymous class.
#[test]
fn java_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::Java,
        ORDERS_JAVA,
        r#"
        9-49 exported type Orders: public class Orders extends Base implements Placer
        10-10 exported constant LIMIT: public static final int LIMIT
        11-11 hidden constant PREFIX: static final String PREFIX
        11-11 hidden constant SUFFIX: static final String SUFFIX
        14-16 exported method Orders: public Orders(Cart cart)
        19-21 exported method place: public Order place(Cart cart)
        23-25 exported method history: protected <T> List<T> history(int limit) throws java.io.IOException
        27-29 hidden method helper: private Order helper(Cart cart)
        31-31 hidden method packagePrivate: void packagePrivate()
        33-40 exported type Status: public enum Status
        34-34 exported constant OPEN: OPEN
        35-35 exported constant CLOSED: CLOSED
        37-39 exported method done: public boolean done()
        42-42 exported type Line: public record Line(String sku, int quantity)
        44-48 exported method run: public void run()
        46-46 hidden method tick: public void tick()
        51-57 hidden interface Placer: interface Placer
        52-52 exported constant MAX: int MAX
        54-54 exported method place: Order place(Cart cart)
        56-56 hidden method secret: private void secret()
        59-61 exported interface Audited: public @interface Audited
        60-60 exported method value: String value()
        "#,
    );
    let place = &graph.symbols[5];
    assert!(ORDERS_JAVA[place.bytes.clone()].starts_with("public Order place(Cart cart) {"));
    assert!(ORDERS_JAVA[place.bytes.clone()].ends_with('}'));
    assert!(refers(&graph, "helper") && refers(&graph, "Cart") && refers(&graph, "requireNonNull"));
    assert!(
        graph.references.iter().all(|r| r.name != "packagePrivate"),
        "a definition's own name is not a reference to it"
    );
    assert_eq!(
        imports(&graph),
        [
            "java.util.List",
            "java.util.*",
            "java.util.Objects.requireNonNull"
        ]
    );

    let module = extract(
        Language::Java,
        b"module shop.core {\n    requires java.sql;\n    exports shop;\n}\n",
    )
    .unwrap();
    assert_eq!(
        names(&module),
        [("shop.core", SymbolKind::Module, true)],
        "{module:?}"
    );
    assert_eq!(module.symbols[0].signature, "module shop.core");
    assert_eq!(
        Language::for_path("src/main/java/shop/Orders.java"),
        Some(Language::Java)
    );
    assert_eq!(Language::Java.name(), "java");
}

#[test]
fn a_java_rewrap_or_annotation_is_not_a_signature_change_and_a_type_change_is() {
    let one_line = "public class Orders {\n    public Order place(Cart cart, Coupon coupon, int quantity) {\n        return null;\n    }\n}\n";
    let wrapped = "public class Orders {\n  public Order place(\n      Cart cart,\n      Coupon coupon,\n      int quantity) {\n    return null;\n  }\n}\n";
    assert_eq!(
        changed(Language::Java, one_line, wrapped),
        [],
        "google-java-format"
    );
    let annotated = "public class Orders {\n    @Deprecated\n    @Override public Order place(Cart cart, Coupon coupon, int quantity) {\n        return null;\n    }\n}\n";
    assert_eq!(
        changed(Language::Java, one_line, annotated),
        [],
        "annotation"
    );
    let retyped = "public class Orders {\n    public Order place(Basket cart, Coupon coupon, int quantity) {\n        return null;\n    }\n}\n";
    assert_eq!(
        changed(Language::Java, one_line, retyped),
        resigned(
            "place",
            SymbolKind::Method,
            "public Order place(Cart cart, Coupon coupon, int quantity)",
            "public Order place(Basket cart, Coupon coupon, int quantity)"
        )
    );
    let before = "public class Orders {\n    public Order place(Cart cart) { return null; }\n}\n";
    let after = "public class Orders {\n    public Order place(Cart cart, Coupon coupon) { return null; }\n}\n";
    assert_eq!(
        changed(Language::Java, before, after)[0].change,
        Change::SignatureChanged {
            before: "public Order place(Cart cart)".into(),
            after: "public Order place(Cart cart, Coupon coupon)".into(),
        }
    );
    let body = "public class Orders {\n    public Order place(Cart cart) { return cart.order(); }\n    private void hidden(int a) {}\n}\n";
    let body_after = "public class Orders {\n    public Order place(Cart cart) { return null; }\n    private void hidden(long a) {}\n}\n";
    assert_eq!(changed(Language::Java, body, body_after), []);
}

#[test]
fn a_java_constant_array_dimension_after_its_name_is_part_of_its_signature() {
    let signatures = |source: &str| -> Vec<(String, String)> {
        extract(Language::Java, source.as_bytes())
            .unwrap()
            .symbols
            .into_iter()
            .map(|symbol| (symbol.name, symbol.signature))
            .collect()
    };
    let pair = |name: &str, signature: &str| (name.to_owned(), signature.to_owned());
    let before = "public class Ids {\n    public static final int IDS[] = null;\n}\n";
    let after = "public class Ids {\n    public static final int IDS[][] = null;\n}\n";
    assert_eq!(
        signatures(before)[1],
        pair("IDS", "public static final int IDS[]")
    );
    let changes = diff(
        &extract(Language::Java, before.as_bytes()).unwrap(),
        &extract(Language::Java, after.as_bytes()).unwrap(),
    );
    assert_eq!(
        changes,
        resigned(
            "IDS",
            SymbolKind::Constant,
            "public static final int IDS[]",
            "public static final int IDS[][]"
        )
    );
    let mixed =
        "public class Ids {\n    public static final int A = 1, B[] = null, C[][] = null;\n}\n";
    assert_eq!(
        signatures(mixed)[1..],
        [
            pair("A", "public static final int A"),
            pair("B", "public static final int B[]"),
            pair("C", "public static final int C[][]"),
        ]
    );
}

#[test]
fn a_java_annotation_element_change_or_removal_is_an_interface_change() {
    let graph = |source: &str| extract(Language::Java, source.as_bytes()).unwrap();
    let before =
        graph("public @interface Audited {\n    String value();\n    int level() default 1;\n}\n");
    let level = before.symbols.iter().find(|s| s.name == "level").unwrap();
    assert_eq!(
        (level.kind, level.exported, level.signature.as_str()),
        (SymbolKind::Method, true, "int level()"),
        "the default value is not what a caller writes"
    );
    let retyped = graph(
        "public @interface Audited {\n    String[] value();\n    int level() default 1;\n}\n",
    );
    assert_eq!(
        diff(&before, &retyped),
        resigned(
            "value",
            SymbolKind::Method,
            "String value()",
            "String[] value()"
        )
    );
    let removed = graph("public @interface Audited {\n    int level() default 1;\n}\n");
    let changes = diff(&before, &removed);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "value");
    assert!(matches!(changes[0].change, Change::Removed), "{changes:?}");
}

/// `langspan doctor` lists `Language::ALL`: each entry is chosen by its
/// own extension and named once. The match makes a new variant name its
/// extension here.
#[test]
fn every_listed_language_is_chosen_by_its_extension_and_named_once() {
    let extension = |language: Language| match language {
        Language::Rust => "rs",
        Language::Python => "py",
        Language::TypeScript => "ts",
        Language::Tsx => "tsx",
        Language::Go => "go",
        Language::Java => "java",
        Language::CSharp => "cs",
        Language::C => "c",
        Language::CHeader => "h",
        Language::Ruby => "rb",
        Language::Php => "php",
        Language::Cpp => "cpp",
        Language::CppHeader => "hpp",
        Language::Kotlin => "kt",
        Language::Swift => "swift",
    };
    for language in Language::ALL {
        assert_eq!(
            Language::for_path(&format!("src/a.{}", extension(language))),
            Some(language)
        );
    }
    let mut names: Vec<&str> = Language::ALL.iter().map(|l| l.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Language::ALL.len());
}

#[test]
fn a_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    for (language, whole, source) in [
        (
            Language::Java,
            "fine",
            "public class Ok {\n    public void fine() {}\n}\nclass Broken {\n    void half( {{{\n",
        ),
        (
            Language::CSharp,
            "Fine",
            "public class Ok\n{\n    public void Fine() { }\n}\nclass Broken\n{\n    void Half( {{{\n",
        ),
        (
            Language::C,
            "fine",
            "int fine(void) { return 0; }\nint half( {{{\n",
        ),
        (
            Language::Ruby,
            "fine",
            "def fine(a)\n  a\nend\ndef half(( {{{\n",
        ),
        (
            Language::Php,
            "fine",
            "<?php\nfunction fine($a) { return $a; }\nfunction half(( {{{\n",
        ),
        (
            Language::Cpp,
            "fine",
            "int fine(int a) { return a; }\nclass Half { void f( {{{\n",
        ),
        (
            Language::Kotlin,
            "fine",
            "fun fine(a: Int) = a\nfun half(( {{{\n",
        ),
        (
            Language::Swift,
            "fine",
            "func fine(a: Int) {}\nfunc half(( {{{\n",
        ),
    ] {
        let graph = extract(language, source.as_bytes()).unwrap();
        assert!(graph.partial, "{language:?}");
        let mut symbols = graph.symbols.iter();
        assert!(
            symbols.any(|symbol| symbol.name == whole),
            "{language:?}: {whole}"
        );
    }
}

/// A C# source file as an SDK-style project lays it out, with every kind of
/// definition the language has. C# has no free functions: every method,
/// constructor and property belongs to a type.
const ORDERS_CS: &str = r#"using System;
using System.Collections.Generic;
using static System.Math;
using Json = System.Text.Json;

namespace Shop.Orders;

/// <summary>Places orders.</summary>
[Serializable]
public sealed class Orders : Base, IPlacer
{
    public const int Limit = 255;
    internal const string Prefix = "o-", Suffix = "-x";
    public static readonly TimeSpan Timeout = TimeSpan.FromSeconds(5);
    private int count;

    public Orders(Cart cart) : base(cart)
    {
        count = 0;
    }

    [Obsolete("Use PlaceAsync")]
    public Order Place(Cart cart)
    {
        return Helper(cart);
    }

    protected internal async Task<IList<T>> HistoryAsync<T>(int limit = 10) where T : class
    {
        return await Task.FromResult(new List<T>());
    }

    private protected Order Helper(Cart cart) => new Order(Max(1, 2), cart);

    internal void Reset() { }

    public int Count { get; private set; }

    public string Label => "orders";

    public enum Status
    {
        Open,
        Closed = 2,
    }

    public record Line(string Sku, int Quantity);

    public delegate void Changed(object sender, EventArgs e);

    void IPlacer.Cancel(Order order) { }
}

interface IPlacer
{
    const int Max = 3;

    Order Place(Cart cart);

    void Cancel(Order order);

    private void Secret() { }
}

public struct Cart
{
    public decimal Total;
}
"#;

/// Exported is what another assembly can reach: `protected internal`, which
/// subclasses elsewhere see, but not `private protected`, a top-level type
/// (internal by default) or an explicit implementation, which is reached
/// through its interface.
#[test]
fn csharp_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::CSharp,
        ORDERS_CS,
        r#"
        10-52 exported type Orders: public sealed class Orders : Base, IPlacer
        12-12 exported constant Limit: public const int Limit
        13-13 hidden constant Prefix: internal const string Prefix
        13-13 hidden constant Suffix: internal const string Suffix
        14-14 exported constant Timeout: public static readonly TimeSpan Timeout
        17-20 exported method Orders: public Orders(Cart cart)
        23-26 exported method Place: public Order Place(Cart cart)
        28-31 exported method HistoryAsync: protected internal async Task<IList<T>> HistoryAsync<T>(int limit = 10) where T : class
        33-33 hidden method Helper: private protected Order Helper(Cart cart)
        35-35 hidden method Reset: internal void Reset()
        37-37 exported method Count: public int Count { get; private set; }
        39-39 exported method Label: public string Label { get; }
        41-45 exported type Status: public enum Status
        43-43 exported constant Open: Open
        44-44 exported constant Closed: Closed
        47-47 exported type Line: public record Line(string Sku, int Quantity)
        49-49 exported type Changed: public delegate void Changed(object sender, EventArgs e)
        51-51 hidden method Cancel: void IPlacer.Cancel(Order order)
        54-63 hidden interface IPlacer: interface IPlacer
        56-56 exported constant Max: const int Max
        58-58 exported method Place: Order Place(Cart cart)
        60-60 exported method Cancel: void Cancel(Order order)
        62-62 hidden method Secret: private void Secret()
        65-68 exported type Cart: public struct Cart
        "#,
    );
    let place = &graph.symbols[6];
    assert!(ORDERS_CS[place.bytes.clone()].starts_with("public Order Place(Cart cart)\n"));
    assert!(ORDERS_CS[place.bytes.clone()].ends_with('}'));
    assert!(refers(&graph, "Helper") && refers(&graph, "Cart") && refers(&graph, "Max"));
    assert!(
        graph.references.iter().all(|r| r.name != "Reset"),
        "a definition's own name is not a reference to it"
    );
    assert!(graph.symbols.iter().all(|s| s.kind != SymbolKind::Module));
    assert!(
        !refers(&graph, "Shop"),
        "a namespace's own name is not a mention"
    );
    assert_eq!(
        imports(&graph),
        [
            "System",
            "System.Collections.Generic",
            "System.Math",
            "System.Text.Json"
        ]
    );
    assert_eq!(
        Language::for_path("src/Shop/Orders.cs"),
        Some(Language::CSharp)
    );
    assert_eq!(Language::CSharp.name(), "csharp");
}

#[test]
fn a_csharp_interface_member_is_exported_unless_it_is_explicit_or_internal() {
    let derived = extract(
        Language::CSharp,
        b"public interface IDerived : IBase\n{\n    void IBase.Run() { }\n    internal void Tune();\n    protected internal void Reach();\n}\n",
    )
    .unwrap();
    assert_eq!(
        names(&derived),
        [
            ("IDerived", SymbolKind::Interface, true),
            ("Run", SymbolKind::Method, false),
            ("Tune", SymbolKind::Method, false),
            ("Reach", SymbolKind::Method, true),
        ]
    );
}

#[test]
fn a_csharp_rewrap_attribute_or_initializer_is_not_a_signature_change_and_a_type_change_is() {
    let one_line = "public class Orders\n{\n    public Order Place(Cart cart, Coupon coupon, int quantity)\n    {\n        return null;\n    }\n}\n";
    let wrapped = "public class Orders\n{\n    public Order Place(\n        Cart cart,\n        Coupon coupon,\n        int quantity)\n    {\n        return null;\n    }\n}\n";
    assert_eq!(changed(Language::CSharp, one_line, wrapped), [], "a rewrap");
    let attributed = "public class Orders\n{\n    [Obsolete]\n    [return: NotNull] public Order Place(Cart cart, Coupon coupon, int quantity)\n    {\n        return null;\n    }\n}\n";
    assert_eq!(
        changed(Language::CSharp, one_line, attributed),
        [],
        "attribute"
    );
    let retyped = "public class Orders\n{\n    public Order Place(Basket cart, Coupon coupon, int quantity)\n    {\n        return null;\n    }\n}\n";
    assert_eq!(
        changed(Language::CSharp, one_line, retyped),
        resigned(
            "Place",
            SymbolKind::Method,
            "public Order Place(Cart cart, Coupon coupon, int quantity)",
            "public Order Place(Basket cart, Coupon coupon, int quantity)"
        )
    );
    let before = "public class Orders\n{\n    public Order Place(Cart cart) => null;\n}\n";
    let after =
        "public class Orders\n{\n    public Order Place(Cart cart, Coupon coupon) => null;\n}\n";
    assert_eq!(
        changed(Language::CSharp, before, after)[0].change,
        Change::SignatureChanged {
            before: "public Order Place(Cart cart)".into(),
            after: "public Order Place(Cart cart, Coupon coupon)".into(),
        }
    );
    let body = "public class Orders\n{\n    public Orders() : base() { }\n    public Order Place(Cart cart) { return cart.Order(); }\n    public int Count { get; set; } = 1;\n    private void Hidden(int a) { }\n}\n";
    let body_after = "public class Orders\n{\n    public Orders() : this(1) { }\n    public Order Place(Cart cart) => null;\n    public int Count { get; set; } = 2;\n    private void Hidden(long a) { }\n}\n";
    assert_eq!(changed(Language::CSharp, body, body_after), []);
    let read_only = "public class Orders\n{\n    public Orders() : base() { }\n    public Order Place(Cart cart) { return cart.Order(); }\n    public int Count { get; } = 1;\n    private void Hidden(int a) { }\n}\n";
    assert_eq!(
        changed(Language::CSharp, body, read_only),
        resigned(
            "Count",
            SymbolKind::Method,
            "public int Count { get; set; }",
            "public int Count { get; }"
        )
    );
    let bodied = "public class Orders\n{\n    public Orders() : base() { }\n    public Order Place(Cart cart) { return cart.Order(); }\n    public int Count { get { return 1; } set { } }\n    private void Hidden(int a) { }\n}\n";
    assert_eq!(
        changed(Language::CSharp, body, bodied),
        [],
        "accessor bodies"
    );
}

/// A C header as a library lays it out, with every kind of definition C
/// has: functions (and function-like macros), types, constants. C has no
/// methods, interfaces or modules.
const ORDERS_H: &str = r#"#ifndef SHOP_ORDERS_H
#define SHOP_ORDERS_H

#include <stddef.h>
#include "cart.h"

#define MAX_ITEMS 8
#define CLAMP(x, lo, hi) ((x) < (lo) ? (lo) : (x) > (hi) ? (hi) : (x))

/* An order in progress. */
struct order {
    int id;
    size_t count;
};

typedef struct order order_t;

typedef int (*order_cb)(struct order *order, void *data);

enum status { OPEN, CLOSED = 2 };

extern const int ORDER_LIMIT;

struct order *place(struct cart *cart, int quantity);

static inline int is_open(const struct order *order)
{
    return order->id > 0;
}

#endif
"#;

/// The source file that implements `ORDERS_H`.
const ORDERS_C: &str = r#"#include "orders.h"

#define LOCAL_LIMIT 4

const int ORDER_LIMIT = 100;
static const char *const PREFIX = "o-";
const char *greeting = "hi";
int placed;

struct ledger { int total; };

static int count_items(struct cart *cart);

struct order *place(struct cart *cart, int quantity)
{
    static const int retries = 3;
    struct order *order = new_order(count_items(cart), CLAMP(quantity, 1, MAX_ITEMS));
    placed++;
    return order;
}

static int count_items(struct cart *cart)
{
    return cart->size;
}

int (*picker(void))(int)
{
    return 0;
}
"#;

/// In a header everything is exported: every file that includes it can use
/// it, `static inline` functions and macros included.
#[test]
fn c_header_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::CHeader,
        ORDERS_H,
        r#"
        2-2 exported constant SHOP_ORDERS_H: #define SHOP_ORDERS_H
        7-7 exported constant MAX_ITEMS: #define MAX_ITEMS
        8-8 exported function CLAMP: #define CLAMP(x, lo, hi)
        11-14 exported type order: struct order
        16-16 exported type order_t: typedef struct order order_t
        18-18 exported type order_cb: typedef int (*order_cb)(struct order *order, void *data)
        20-20 exported constant CLOSED: CLOSED
        20-20 exported constant OPEN: OPEN
        20-20 exported type status: enum status
        22-22 exported constant ORDER_LIMIT: extern const int ORDER_LIMIT
        24-24 exported function place: struct order *place(struct cart *cart, int quantity)
        26-29 exported function is_open: static inline int is_open(const struct order *order)
        "#,
    );
    assert_eq!(imports(&graph), ["<stddef.h>", "cart.h"]);
    assert!(refers(&graph, "cart") && refers(&graph, "id"));
    for own in ["place", "is_open", "order_t", "CLAMP", "OPEN"] {
        assert!(
            !refers(&graph, own),
            "{own}: a definition's own name is not a reference to it"
        );
    }
    assert_eq!(
        Language::for_path("include/shop/orders.h"),
        Some(Language::CHeader)
    );
    assert_eq!(Language::for_path("src/orders.c"), Some(Language::C));
    assert_eq!(
        (Language::C.name(), Language::CHeader.name()),
        ("c", "c_header")
    );
}

/// In a source file, C's own rule: a function or object is exported when it
/// has external linkage, so another translation unit can call or read it:
/// not `static`. Types, macros and enumerators have no linkage and reach no
/// other file from a `.c` file.
#[test]
fn c_source_exports_what_another_translation_unit_can_reach() {
    let graph = defines(
        Language::C,
        ORDERS_C,
        r#"
        3-3 hidden constant LOCAL_LIMIT: #define LOCAL_LIMIT
        5-5 exported constant ORDER_LIMIT: const int ORDER_LIMIT
        6-6 hidden constant PREFIX: static const char *const PREFIX
        10-10 hidden type ledger: struct ledger
        12-12 hidden function count_items: static int count_items(struct cart *cart)
        14-20 exported function place: struct order *place(struct cart *cart, int quantity)
        22-25 hidden function count_items: static int count_items(struct cart *cart)
        27-30 exported function picker: int (*picker(void))(int)
        "#,
    );
    assert!(graph.symbols.iter().all(|symbol| symbol.name != "retries"));
    assert!(refers(&graph, "new_order") && refers(&graph, "MAX_ITEMS") && refers(&graph, "size"));
    assert!(refers(&graph, "greeting") && refers(&graph, "placed"));
    let place = &graph.symbols[5];
    assert!(ORDERS_C[place.bytes.clone()].starts_with("struct order *place("));
    assert!(ORDERS_C[place.bytes.clone()].ends_with('}'));
    assert_eq!(graph.imports[0].name, "orders.h");
}

#[test]
fn a_c_rewrap_is_not_a_signature_change_and_a_type_change_is() {
    let one_line = "struct order *place(struct cart *cart, int quantity, const char *note);\n";
    let wrapped = "struct order* place(struct cart* cart,\n                    int quantity,\n                    const char* note);\n";
    assert_eq!(
        changed(Language::CHeader, one_line, wrapped),
        [],
        "a rewrap"
    );
    let retyped = "struct order *place(struct cart *cart, long quantity, const char *note);\n";
    assert_eq!(
        changed(Language::CHeader, one_line, retyped),
        resigned(
            "place",
            SymbolKind::Function,
            "struct order *place(struct cart *cart, int quantity, const char *note)",
            "struct order *place(struct cart *cart, long quantity, const char *note)"
        )
    );
    let before = "#define LIMIT 1\n#define TWICE(x) ((x) * 2)\nstruct cart { int size; };\nstatic inline int f(int a) { return a; }\n";
    let after = "#define LIMIT 2\n#define TWICE(x) ((x) + (x))\nstruct cart { long size; int n; };\nstatic inline int f(int a) { return a + 1; }\n";
    assert_eq!(changed(Language::CHeader, before, after), []);
    let changes = changed(
        Language::CHeader,
        before,
        &before.replace("TWICE(x)", "TWICE(x, y)"),
    );
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "TWICE");
}

#[test]
fn a_signature_change_a_removal_and_a_rename_are_told_apart_from_a_body_edit() {
    let version = |source: &str| extract(Language::Rust, source.as_bytes()).unwrap();
    let before = version(
        "pub fn upload(path: &str) -> bool { true }\npub fn gate(user: &str) -> bool { user == \"a\" }\npub fn old_name() {}\nfn private(a: u8) {}\n",
    );
    let body_only = version(
        "pub fn upload(path: &str) -> bool { false }\npub fn gate(user: &str) -> bool { user == \"b\" }\npub fn old_name() {}\nfn private(a: u8) {}\n",
    );
    assert!(
        diff(&before, &body_only).is_empty(),
        "bodies are not interfaces"
    );

    let after = version(
        "pub fn upload(path: &str, retries: u32) -> bool { true }\npub fn new_name() {}\nfn private(a: u16) {}\n",
    );
    let changes = diff(&before, &after);
    let find = |name: &str| changes.iter().find(|change| change.name == name).unwrap();
    assert_eq!(
        find("upload").change,
        Change::SignatureChanged {
            before: "pub fn upload(path: &str) -> bool".into(),
            after: "pub fn upload(path: &str, retries: u32) -> bool".into(),
        }
    );
    assert_eq!(find("gate").change, Change::Removed);
    assert_eq!(find("old_name").change, Change::Removed);
    assert_eq!(find("new_name").change, Change::Added);
    assert!(
        changes.iter().all(|change| change.name != "private"),
        "a private symbol is not an interface"
    );
}

#[test]
fn a_second_same_named_definition_is_an_addition_and_losing_one_is_a_removal() {
    let version = |source: &str| extract(Language::Rust, source.as_bytes()).unwrap();
    let one = version(
        "pub struct A;\npub struct B;\nimpl A {\n    pub fn text(&self) -> String { String::new() }\n}\n",
    );
    let two = version(
        "pub struct A;\npub struct B;\nimpl A {\n    pub fn text(&self) -> String { String::new() }\n}\nimpl B {\n    pub fn text(&self) -> String { \"b\".into() }\n}\n",
    );
    let text = |changes: Vec<SymbolChange>| {
        changes
            .into_iter()
            .filter(|change| change.name == "text")
            .map(|change| change.change)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        text(diff(&one, &two)),
        [Change::DefinitionsAdded {
            signatures: "pub fn text(&self) -> String".into(),
            before: 1,
            after: 2,
        }]
    );
    assert_eq!(
        text(diff(&two, &one)),
        [Change::DefinitionsRemoved {
            signatures: "pub fn text(&self) -> String".into(),
            before: 2,
            after: 1,
        }]
    );
    let swapped = version(
        "pub struct A;\npub struct B;\nimpl B {\n    pub fn text(&self) -> String { String::new() }\n}\nimpl A {\n    pub fn text(&self) -> String { \"x\".into() }\n}\n",
    );
    assert_eq!(text(diff(&two, &swapped)), []);
    let other = version(
        "pub struct A;\npub struct B;\nimpl A {\n    pub fn text(&self) -> String { String::new() }\n}\nimpl B {\n    pub fn text(&self, limit: usize) -> String { String::new() }\n}\n",
    );
    assert_eq!(
        text(diff(&one, &other)),
        [Change::DefinitionsAdded {
            signatures: "pub fn text(&self, limit: usize) -> String".into(),
            before: 1,
            after: 2,
        }]
    );
    let changed = version(
        "pub struct A;\npub struct B;\nimpl A {\n    pub fn text(&self) -> String { String::new() }\n}\nimpl B {\n    pub fn text(&self, limit: usize) -> String { String::new() }\n}\n",
    );
    assert_eq!(
        text(diff(&two, &changed)),
        [Change::SignatureChanged {
            before: "pub fn text(&self) -> String | pub fn text(&self) -> String".into(),
            after: "pub fn text(&self) -> String | pub fn text(&self, limit: usize) -> String"
                .into(),
        }]
    );
    let none = version("pub struct A;\npub struct B;\n");
    assert_eq!(text(diff(&two, &none)), [Change::Removed]);
}

#[test]
fn broken_oversized_and_hostile_input_is_bounded_and_never_panics() {
    let broken = extract(Language::Rust, b"pub fn ok() {}\npub fn broken( {{{ \n").unwrap();
    assert!(broken.partial, "a syntax error is reported");
    assert!(broken.symbols.iter().any(|symbol| symbol.name == "ok"));
    assert!(
        extract(
            Language::Python,
            &vec![b'x'; langspan_graph::MAX_SOURCE_BYTES + 1]
        )
        .is_err()
    );
    let deep = format!("fn f() {{ {} {} }}", "(".repeat(20_000), ")".repeat(20_000));
    extract(Language::Rust, deep.as_bytes()).unwrap();
    let many: String = (0..30_000).map(|n| format!("a{n};")).collect();
    let graph = extract(Language::TypeScript, many.as_bytes()).unwrap();
    assert!(graph.partial && graph.references.len() <= langspan_graph::MAX_REFERENCES + 16);
    for language in Language::ALL {
        extract(language, &[0xff, 0xfe, 0x00, b'{', 0x80]).unwrap();
        extract(language, b"").unwrap();
    }
    let long = format!("pub fn f({}) {{}}", "a: u8, ".repeat(200));
    let graph = extract(Language::Rust, long.as_bytes()).unwrap();
    assert!(graph.symbols[0].signature.len() <= 244);
}

#[test]
fn a_formatter_rewrap_of_a_signature_is_not_a_signature_change_and_a_parameter_change_is() {
    let rust =
        "pub fn upload<T: AsRef<str>>(path: T, retries: u32) -> bool where T: Clone { true }\n";
    let rustfmt = "pub fn upload<T: AsRef<str>>(\n    path: T,\n    retries: u32,\n) -> bool\nwhere\n    T: Clone,\n{\n    true\n}\n";
    assert_eq!(changed(Language::Rust, rust, rustfmt), [], "rustfmt");
    let python = "def upload(path: str, retries: int = 3) -> bool:\n    return True\n";
    let black = "def upload(\n    path: str,\n    retries: int = 3,\n) -> bool:\n    return True\n";
    assert_eq!(changed(Language::Python, python, black), [], "black");
    let typescript =
        "export function upload(path: string, opts: {retries: number}): boolean { return true; }\n";
    let prettier = "export function upload(\n  path: string,\n  opts: { retries: number },\n): boolean {\n  return true;\n}\n";
    assert_eq!(
        changed(Language::TypeScript, typescript, prettier),
        [],
        "prettier"
    );
    let go = "package p\n\nfunc Upload(path string, retries int) bool { return true }\n";
    let gofmt =
        "package p\n\nfunc Upload(\n\tpath string,\n\tretries int,\n) bool {\n\treturn true\n}\n";
    assert_eq!(changed(Language::Go, go, gofmt), [], "gofmt");

    let python_changed = "def upload(\n    path: str,\n    retries: int = 3,\n    timeout: float = 1.0,\n) -> bool:\n    return True\n";
    let changes = changed(Language::Python, python, python_changed);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(
        changes[0].change,
        Change::SignatureChanged {
            before: "def upload(path: str, retries: int = 3) -> bool".into(),
            after: "def upload( path: str, retries: int = 3, timeout: float = 1.0, ) -> bool"
                .into(),
        }
    );
    let renamed = "pub fn upload(path: &str, n: u32) -> bool { true }\n";
    let retyped = "pub fn upload(path: &str, n: u64) -> bool { true }\n";
    assert_eq!(changed(Language::Rust, renamed, retyped).len(), 1);
}

#[test]
fn a_one_element_tuple_losing_its_comma_is_a_signature_change_and_a_wrapped_one_is_not() {
    let tuple = "def upload(values=(1,)):\n    return values\n";
    let scalar = "def upload(values=(1)):\n    return values\n";
    assert_eq!(changed(Language::Python, tuple, scalar).len(), 1, "python");
    let rust_tuple = "pub fn f(x: (u32,)) -> (u8,) { (0,) }\n";
    let rust_plain = "pub fn f(x: (u32)) -> (u8,) { (0,) }\n";
    let rust_return = "pub fn f(x: (u32,)) -> (u8) { 0 }\n";
    assert_eq!(changed(Language::Rust, rust_tuple, rust_plain).len(), 1);
    assert_eq!(changed(Language::Rust, rust_tuple, rust_return).len(), 1);
    let black = "def upload(\n    values=(1,),\n):\n    return values\n";
    assert_eq!(changed(Language::Python, tuple, black), [], "black");
    let pair = "def upload(values=(1, 2)):\n    return values\n";
    let pair_wrapped = "def upload(values=(\n    1,\n    2,\n)):\n    return values\n";
    assert_eq!(changed(Language::Python, pair, pair_wrapped), []);
}

/// Review finding 4704176293: every name extracted is within the bound an
/// import of the index accepts, including a TypeScript arrow-function or
/// function-expression variable.
#[test]
fn an_over_long_function_variable_name_is_left_out_like_any_other() {
    let long = "a".repeat(langspan_graph::NAME_BYTES + 1);
    let fits = "b".repeat(langspan_graph::NAME_BYTES);
    let source = format!(
        "export const {long} = (x: number) => x;\nexport const {long}2 = function () {{}};\nexport const {fits} = () => 1;\nexport function plain(): void {{}}\n"
    );
    let graph = extract(Language::TypeScript, source.as_bytes()).unwrap();
    assert_eq!(
        names(&graph),
        [
            (fits.as_str(), SymbolKind::Function, true),
            ("plain", SymbolKind::Function, true),
        ]
    );
}

const RUBY: &str = r#"require_relative "cart"
require 'json'

module Shop
  MAX = 3
  HIDDEN = 1
  private_constant :HIDDEN

  class Orders < Base
    # Places an order.
    def place(cart, coupon = nil)
      cart.total(coupon)
    end

    def self.build(cart) = new(cart)

    def audit; end

    private

    def secret(x); end

    protected def guarded; end

    public

    def open_again; end

    def named; end
    private :named
  end

  class Shop::Orders::Line; end
end

def helper(a, b)
  a + b
end
"#;

#[test]
fn ruby_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::Ruby,
        RUBY,
        r#"
        4-34 exported module Shop: module Shop
        5-5 exported constant MAX: MAX
        6-6 hidden constant HIDDEN: HIDDEN
        9-31 exported type Orders: class Orders < Base
        11-13 exported method place: def place(cart, coupon = nil)
        15-15 exported method build: def self.build(cart)
        17-17 exported method audit: def audit
        21-21 hidden method secret: def secret(x)
        23-23 hidden method guarded: def guarded
        27-27 exported method open_again: def open_again
        29-29 hidden method named: def named
        33-33 exported type Line: class Shop::Orders::Line
        36-38 exported function helper: def helper(a, b)
        "#,
    );
    assert_eq!(imports(&graph), ["./cart", "json"]);
    assert!(refers(&graph, "Base") && refers(&graph, "total"));
    assert!(!refers(&graph, "helper"));
}

/// A rewrap with a new body is no change; each other version, with a type, a
/// parameter or a label of its own, changes the signature of `place`.
#[test]
fn a_rewrap_is_not_a_signature_change_in_ruby_php_kotlin_or_swift_and_a_parameter_change_is() {
    let cases: [(Language, &str, &str, &[&str]); 4] = [
        (
            Language::Ruby,
            "def place(cart, coupon = nil)\n  1\nend\n",
            "def place(cart,\n          coupon = nil)\n  2\nend\n",
            &["def place(cart, coupon = nil, note)\n  1\nend\n"],
        ),
        (
            Language::Php,
            "<?php\nclass O { public function place(Cart $cart, int $n): Order { return 1; } }\n",
            "<?php\nclass O { public function place(\n    Cart $cart,\n    int $n\n): Order { return 2; } }\n",
            &[
                "<?php\nclass O { public function place(Cart $cart, string $n): Order { return 1; } }\n",
            ],
        ),
        (
            Language::Kotlin,
            "class O {\n    fun place(cart: Cart, n: Int): Order { return a }\n}\n",
            "class O {\n    fun place(\n        cart: Cart,\n        n: Int\n    ): Order { return b }\n}\n",
            &["class O {\n    fun place(cart: Cart, n: Long): Order { return a }\n}\n"],
        ),
        (
            Language::Swift,
            "struct O {\n    func place(cart: Cart, n: Int) -> Order { a }\n}\n",
            "struct O {\n    func place(\n        cart: Cart,\n        n: Int\n    ) -> Order { b }\n}\n",
            &[
                "struct O {\n    func place(cart: Cart, n: Int64) -> Order { a }\n}\n",
                "struct O {\n    func place(cart: Cart, count n: Int) -> Order { a }\n}\n",
            ],
        ),
    ];
    for (language, one_line, wrapped, others) in cases {
        assert_eq!(changed(language, one_line, wrapped), [], "{language:?}");
        for other in others {
            let changes = changed(language, one_line, other);
            assert_eq!(changes.len(), 1, "{language:?} {other}: {changes:?}");
            assert_eq!(changes[0].name, "place", "{language:?} {other}");
            let resigned = matches!(changes[0].change, Change::SignatureChanged { .. });
            assert!(resigned, "{language:?} {other}: {changes:?}");
        }
    }
}

const PHP: &str = r#"<?php
namespace Shop;

use Shop\Cart;
use Shop\Util\{Money, Tax};
require_once __DIR__ . '/helpers.php';
include 'other.php';

const LIMIT = 5;

function helper(int $a, string ...$rest): int { return $a; }

interface Placer { public function cancel(Order $o): void; }

abstract class Orders extends Base implements Placer {
    public const MAX = 3;
    private const SECRET = 4;
    public int $count = 0;
    public function __construct(private Cart $cart) {}
    public function place(Cart $cart, ?Coupon $coupon = null): Order { return $this->total($cart); }
    private function hidden() {}
    protected static function guarded(): void {}
}

enum Suit: string { case Hearts = 'H'; }
"#;

#[test]
fn php_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::Php,
        PHP,
        r#"
        9-9 exported constant LIMIT: LIMIT
        11-11 exported function helper: function helper(int $a, string ...$rest): int
        13-13 exported interface Placer: interface Placer
        13-13 exported method cancel: public function cancel(Order $o): void
        15-23 exported type Orders: abstract class Orders extends Base implements Placer
        16-16 exported constant MAX: MAX
        17-17 hidden constant SECRET: SECRET
        19-19 exported method __construct: public function __construct(private Cart $cart)
        20-20 exported method place: public function place(Cart $cart, ?Coupon $coupon = null): Order
        21-21 hidden method hidden: private function hidden()
        22-22 exported method guarded: protected static function guarded(): void
        25-25 exported constant Hearts: case Hearts = 'H'
        25-25 exported type Suit: enum Suit: string
        "#,
    );
    assert_eq!(
        imports(&graph),
        [
            "Shop\\Cart",
            "Shop\\Util\\Money",
            "Shop\\Util\\Tax",
            "./helpers.php",
            "./other.php"
        ]
    );
    assert!(refers(&graph, "Base") && refers(&graph, "total"));
    assert!(!refers(&graph, "helper") && !refers(&graph, "cart") && !refers(&graph, "a"));
}

const ORDERS_HPP: &str = r#"#include "cart.hpp"
namespace shop {
constexpr int MAX_ITEMS = 8;
using Id = long;
template <typename T>
T first(const T& items, int n = 1);
class Orders {
  int audit();
public:
  Orders(int limit);
  virtual Order place(Cart cart) const;
  static int count() { int local = 1; return local; }
protected:
  void guard();
};
struct Point { int x; };
enum class Color { Red };
}
"#;

/// In a C++ header everything is exported but a class's `private` and
/// `protected` members: a `class` starts private, a `struct` public.
#[test]
fn cpp_header_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::CppHeader,
        ORDERS_HPP,
        r#"
        2-18 exported module shop: namespace shop
        3-3 exported constant MAX_ITEMS: constexpr int MAX_ITEMS
        4-4 exported type Id: using Id = long
        5-6 exported function first: template <typename T> T first(const T& items, int n = 1)
        7-15 exported type Orders: class Orders
        8-8 hidden method audit: int audit()
        10-10 exported method Orders: Orders(int limit)
        11-11 exported method place: virtual Order place(Cart cart) const
        12-12 exported method count: static int count()
        14-14 hidden method guard: void guard()
        16-16 exported type Point: struct Point
        17-17 exported type Color: enum class Color
        17-17 exported constant Red: Red
        "#,
    );
    assert_eq!(graph.imports[0].name, "cart.hpp");
    assert!(refers(&graph, "Cart") && refers(&graph, "Order"));
    assert!(graph.symbols.iter().all(|symbol| symbol.name != "local"));
    for (path, language) in [
        ("src/orders.cpp", Language::Cpp),
        ("src/orders.cc", Language::Cpp),
        ("src/orders.cxx", Language::Cpp),
        ("include/orders.hpp", Language::CppHeader),
        ("include/orders.hh", Language::CppHeader),
        ("include/orders.h", Language::CHeader),
    ] {
        assert_eq!(Language::for_path(path), Some(language), "{path}");
    }
}

const ORDERS_CPP: &str = r#"#include "orders.hpp"
namespace {
int helper(int x) { return x; }
}
static int local_count() { return 0; }
const int LIMIT = 3;
extern const int SHARED = 4;
class Hidden { public: void run(); };
Order shop::Orders::place(Cart cart) const {
  return make(cart);
}
int total(int a, int b) { return a + b; }
"#;

/// In a C++ source file, what has external linkage: not `static`, not in an
/// anonymous namespace, and a constant only when `extern`, since a `const`
/// object has internal linkage. A method defined under its class's name
/// (`Orders::place`) is exported; a member of a class in the file is not.
#[test]
fn cpp_source_exports_what_another_translation_unit_can_reach() {
    let graph = defines(
        Language::Cpp,
        ORDERS_CPP,
        r#"
        3-3 hidden function helper: int helper(int x)
        5-5 hidden function local_count: static int local_count()
        6-6 hidden constant LIMIT: const int LIMIT
        7-7 exported constant SHARED: extern const int SHARED
        8-8 hidden type Hidden: class Hidden
        8-8 hidden method run: void run()
        9-11 exported method place: Order shop::Orders::place(Cart cart) const
        12-12 exported function total: int total(int a, int b)
        "#,
    );
    assert!(refers(&graph, "Orders") && refers(&graph, "make"));
    assert!(!refers(&graph, "place"));
}

#[test]
fn a_cpp_rewrap_is_not_a_signature_change_and_a_type_change_is() {
    let one_line = "class Orders {\npublic:\n  Order place(const Cart& cart, int quantity);\n};\ntemplate <typename T> T first(T items);\n";
    let wrapped = "class Orders {\npublic:\n  Order place(const Cart &cart,\n              int quantity);\n};\ntemplate<typename T>\nT first(T items);\n";
    assert_eq!(
        changed(Language::CppHeader, one_line, wrapped),
        [],
        "a rewrap"
    );
    let retyped = one_line.replace("int quantity", "long quantity");
    assert_eq!(
        changed(Language::CppHeader, one_line, &retyped),
        resigned(
            "place",
            SymbolKind::Method,
            "Order place(const Cart& cart, int quantity)",
            "Order place(const Cart& cart, long quantity)"
        )
    );
    let private = one_line.replace("public:\n", "");
    assert_eq!(
        changed(
            Language::CppHeader,
            &private,
            &private.replace("int quantity", "long quantity")
        ),
        []
    );
}

const KOTLIN: &str = r#"package shop.orders

import shop.cart.Cart
import shop.util.*

const val LIMIT = 10
val TOP: Int = 1
var counter = 0

private fun helper(x: Int = 1, vararg rest: String): Int = x

@Deprecated("old")
internal class Orders(val cart: Cart) : Base(), Store {
    fun place(cart: Cart, coupon: String? = null): Order {
        val local = 3
        fun inner() {}
        return total(cart)
    }
    private val count = 0
    companion object {
        const val MAX = 3
        fun make() = Orders(Cart())
    }
}

data class Order(val id: Int)

enum class Color {
    RED,
    GREEN,
}

object Registry {
    fun add(order: Order) {}
}

interface Store {
    fun save(order: Order)
}

typealias Id = Long
"#;

#[test]
fn kotlin_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::Kotlin,
        KOTLIN,
        r#"
        6-6 exported constant LIMIT: const val LIMIT
        7-7 exported constant TOP: val TOP: Int
        10-10 hidden function helper: private fun helper(x: Int = 1, vararg rest: String): Int
        13-24 hidden type Orders: internal class Orders(val cart: Cart) : Base(), Store
        14-18 hidden method place: fun place(cart: Cart, coupon: String? = null): Order
        21-21 hidden constant MAX: const val MAX
        22-22 hidden method make: fun make()
        26-26 exported type Order: data class Order(val id: Int)
        28-31 exported type Color: enum class Color
        29-29 exported constant RED: RED
        30-30 exported constant GREEN: GREEN
        33-35 exported type Registry: object Registry
        34-34 exported method add: fun add(order: Order)
        37-39 exported interface Store: interface Store
        38-38 exported method save: fun save(order: Order)
        41-41 exported type Id: typealias Id = Long
        "#,
    );
    let place = graph.symbols.iter().find(|s| s.name == "place").unwrap();
    assert!(place.block.is_some());
    assert_eq!(imports(&graph), ["shop.cart.Cart", "shop.util.*"]);
    assert!(refers(&graph, "Base") && refers(&graph, "total") && refers(&graph, "Cart"));
    assert!(!refers(&graph, "helper") && !refers(&graph, "orders") && !refers(&graph, "inner"));
}

const SWIFT: &str = r#"import Foundation
import struct Shop.Cart

let limit = 10
var counter = 0

@discardableResult
public func place(_ cart: Cart, by user: User = .guest) -> Order {
    func inner() {}
    return total(cart)
}

private func helper() {}
fileprivate func half() {}

class Basket: Base {
    init(items: [Item]) {}
    func add(_ item: Item) {}
    subscript(index: Int) -> Item { items[index] }
    let fixed = 1
}

struct Point { let x: Int }
enum Color { case red, green
    case blue(Int) }
actor Counter {}
protocol Shape { func area() -> Double }
typealias Id = String
extension Basket { func total() -> Int { 0 } }
private struct Secret { func peek() {} }
"#;

#[test]
fn swift_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = defines(
        Language::Swift,
        SWIFT,
        r#"
        4-4 exported constant limit: let limit
        8-11 exported function place: public func place(_ cart: Cart, by user: User = .guest) -> Order
        13-13 hidden function helper: private func helper()
        14-14 hidden function half: fileprivate func half()
        16-21 exported type Basket: class Basket: Base
        17-17 exported method init: init(items: [Item])
        18-18 exported method add: func add(_ item: Item)
        19-19 exported method subscript: subscript(index: Int) -> Item
        23-23 exported type Point: struct Point
        24-25 exported type Color: enum Color
        24-24 exported constant green: green
        24-24 exported constant red: red
        25-25 exported constant blue: blue(Int)
        26-26 exported type Counter: actor Counter
        27-27 exported interface Shape: protocol Shape
        27-27 exported method area: func area() -> Double
        28-28 exported type Id: typealias Id = String
        29-29 exported method total: func total() -> Int
        30-30 hidden type Secret: private struct Secret
        30-30 hidden method peek: func peek()
        "#,
    );
    let place = graph.symbols.iter().find(|s| s.name == "place").unwrap();
    assert!(place.block.is_some());
    assert_eq!(imports(&graph), ["Foundation", "Shop.Cart"]);
    assert!(refers(&graph, "Base") && refers(&graph, "total") && refers(&graph, "Cart"));
    assert!(refers(&graph, "Basket"));
    for own in ["place", "inner", "limit", "red", "Shape", "Id", "area"] {
        assert!(!refers(&graph, own), "{own}");
    }
}

#[test]
fn rust_enum_variants_keep_their_declaring_enum_and_visibility() {
    let source = b"pub enum Command { Status, Data(u8) }\nenum Outcome { Status { value: bool } }";
    let graph = langspan_graph::extract(langspan_graph::Language::Rust, source).unwrap();
    let variants: Vec<_> = graph
        .symbols
        .iter()
        .filter(|s| s.kind.name() == "variant")
        .map(|s| (s.name.as_str(), s.signature.as_str(), s.exported))
        .collect();
    assert!(variants.contains(&("Status", "Command::Status", true)));
    assert!(variants.contains(&("Data", "Command::Data(u8)", true)));
    assert!(variants.contains(&("Status", "Outcome::Status { value: bool }", false)));
    assert_eq!(variants.len(), 3);
}

#[test]
fn any_rust_visibility_is_exported_and_only_bare_pub_is_public() {
    let source = r#"
pub fn open() {}
pub(crate) fn inside() {}
pub(super) fn parent() {}
pub(in crate::store) fn scoped() {}
fn hidden() {}
pub(crate) enum Mode { Fast }
pub enum Kind { Slow }
impl Kind {
    pub fn total(&self) -> u32 { 0 }
    pub(crate) fn audit(&self) {}
}
pub(crate) const CAP: usize = 1;
pub(crate) mod inner {}
"#;
    let graph = extract(Language::Rust, source.as_bytes()).unwrap();
    let found: Vec<(&str, bool, bool)> = graph
        .symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.exported, symbol.public))
        .collect();
    assert_eq!(
        found,
        [
            ("open", true, true),
            ("inside", true, false),
            ("parent", true, false),
            ("scoped", true, false),
            ("hidden", false, false),
            ("Fast", true, false),
            ("Mode", true, false),
            ("Kind", true, true),
            ("Slow", true, true),
            ("total", true, true),
            ("audit", true, false),
            ("CAP", true, false),
            ("inner", true, false),
        ]
    );
}

#[test]
fn a_typescript_declaration_inside_a_body_or_a_private_member_is_not_exported() {
    let typescript = extract(
        Language::TypeScript,
        b"export function outer(): number {\n  function inner(): number { return 1 }\n  const local = () => 2;\n  return inner() + local();\n}\nexport class Store {\n  get(): number { return 1 }\n  private secret(): void {}\n  #hidden(): void {}\n  protected guarded(): void {}\n}\nexport namespace Tools {\n  function internal(): void {}\n  export function shared(): void {}\n}\n",
    )
    .unwrap();
    assert_eq!(
        names(&typescript),
        [
            ("outer", SymbolKind::Function, true),
            ("inner", SymbolKind::Function, false),
            ("local", SymbolKind::Function, false),
            ("Store", SymbolKind::Type, true),
            ("get", SymbolKind::Method, true),
            ("secret", SymbolKind::Method, false),
            ("#hidden", SymbolKind::Method, false),
            ("guarded", SymbolKind::Method, true),
            ("Tools", SymbolKind::Module, true),
            ("internal", SymbolKind::Function, false),
            ("shared", SymbolKind::Function, true),
        ]
    );
    assert!(typescript.symbols.iter().all(|s| s.public == s.exported));
}

#[test]
fn a_python_function_inside_a_function_is_not_exported() {
    let python = extract(
        Language::Python,
        b"def outer():\n    def inner():\n        return 1\n    class Local:\n        def run(self):\n            pass\n    return inner()\nclass Store:\n    def get(self):\n        def helper():\n            pass\n        return 1\n",
    )
    .unwrap();
    assert_eq!(
        names(&python),
        [
            ("outer", SymbolKind::Function, true),
            ("inner", SymbolKind::Function, false),
            ("Local", SymbolKind::Type, false),
            ("run", SymbolKind::Method, false),
            ("Store", SymbolKind::Type, true),
            ("get", SymbolKind::Method, true),
            ("helper", SymbolKind::Method, false),
        ]
    );
    assert!(python.symbols.iter().all(|s| s.public == s.exported));
}
