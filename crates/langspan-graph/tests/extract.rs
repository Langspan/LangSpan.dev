//! What is extracted from each supported language, and what a change to an
//! exported symbol looks like.
use langspan_graph::{Change, FileGraph, Language, SymbolKind, diff, extract};

fn names(graph: &FileGraph) -> Vec<(&str, SymbolKind, bool)> {
    graph
        .symbols
        .iter()
        .map(|symbol| (symbol.name.as_str(), symbol.kind, symbol.exported))
        .collect()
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
    // A definition's own name is not a reference to it.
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

#[test]
fn java_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = extract(Language::Java, ORDERS_JAVA.as_bytes()).unwrap();
    assert!(!graph.partial);
    let found: Vec<(&str, SymbolKind, u32, u32, &str)> = graph
        .symbols
        .iter()
        .map(|symbol| {
            (
                symbol.name.as_str(),
                symbol.kind,
                symbol.line,
                symbol.end_line,
                symbol.signature.as_str(),
            )
        })
        .collect();
    use SymbolKind::{Constant, Interface, Method, Type};
    assert_eq!(
        found,
        [
            // Line 9: the class starts after its doc comment and annotation.
            (
                "Orders",
                Type,
                9,
                49,
                "public class Orders extends Base implements Placer"
            ),
            ("LIMIT", Constant, 10, 10, "public static final int LIMIT"),
            // One field, two constants.
            ("PREFIX", Constant, 11, 11, "static final String PREFIX"),
            ("SUFFIX", Constant, 11, 11, "static final String SUFFIX"),
            ("Orders", Method, 14, 16, "public Orders(Cart cart)"),
            // Line 19: after `@Override`, which is not in the signature.
            ("place", Method, 19, 21, "public Order place(Cart cart)"),
            (
                "history",
                Method,
                23,
                25,
                "protected <T> List<T> history(int limit) throws java.io.IOException"
            ),
            ("helper", Method, 27, 29, "private Order helper(Cart cart)"),
            ("packagePrivate", Method, 31, 31, "void packagePrivate()"),
            ("Status", Type, 33, 40, "public enum Status"),
            ("OPEN", Constant, 34, 34, "OPEN"),
            ("CLOSED", Constant, 35, 35, "CLOSED"),
            ("done", Method, 37, 39, "public boolean done()"),
            (
                "Line",
                Type,
                42,
                42,
                "public record Line(String sku, int quantity)"
            ),
            ("run", Method, 44, 48, "public void run()"),
            ("tick", Method, 46, 46, "public void tick()"),
            ("Placer", Interface, 51, 57, "interface Placer"),
            ("MAX", Constant, 52, 52, "int MAX"),
            ("place", Method, 54, 54, "Order place(Cart cart)"),
            ("secret", Method, 56, 56, "private void secret()"),
            ("Audited", Interface, 59, 61, "public @interface Audited"),
            ("value", Method, 60, 60, "String value()"),
        ]
    );
    // A definition's bytes start after its annotations and doc comment.
    let place = &graph.symbols[5];
    assert!(ORDERS_JAVA[place.bytes.clone()].starts_with("public Order place(Cart cart) {"));
    assert!(ORDERS_JAVA[place.bytes.clone()].ends_with('}'));
    assert!(refers(&graph, "helper") && refers(&graph, "Cart") && refers(&graph, "requireNonNull"));
    assert!(
        graph.references.iter().all(|r| r.name != "packagePrivate"),
        "a definition's own name is not a reference to it"
    );
    let imports: Vec<&str> = graph.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        imports,
        [
            "java.util.List",
            "java.util.*",
            "java.util.Objects.requireNonNull"
        ]
    );

    // module-info.java declares a module.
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
fn java_exports_what_another_package_can_reach() {
    let graph = extract(Language::Java, ORDERS_JAVA.as_bytes()).unwrap();
    let exported = |name: &str, line: u32| {
        graph
            .symbols
            .iter()
            .find(|symbol| symbol.name == name && symbol.line == line)
            .unwrap_or_else(|| panic!("{name} at {line}"))
            .exported
    };
    // `public` and `protected` are reachable from another package.
    assert!(exported("Orders", 9) && exported("Orders", 14) && exported("place", 19));
    assert!(
        exported("history", 23),
        "protected reaches subclasses elsewhere"
    );
    assert!(exported("LIMIT", 10) && exported("Status", 33) && exported("Line", 42));
    // Package-private and private are not.
    assert!(!exported("PREFIX", 11) && !exported("SUFFIX", 11));
    assert!(!exported("helper", 27) && !exported("packagePrivate", 31));
    assert!(!exported("Placer", 51), "a package-private interface");
    // Enum constants are public; an interface's members are public unless
    // declared private.
    assert!(exported("OPEN", 34) && exported("CLOSED", 35));
    assert!(exported("MAX", 52) && exported("place", 54));
    assert!(!exported("secret", 56));
    assert!(exported("value", 60), "an annotation element is public");
    // A method of an anonymous class is no one's interface.
    assert!(!exported("tick", 46));
}

#[test]
fn a_java_rewrap_or_annotation_is_not_a_signature_change_and_a_type_change_is() {
    let changed = |before: &str, after: &str| {
        let before = extract(Language::Java, before.as_bytes()).unwrap();
        let after = extract(Language::Java, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line = "public class Orders {\n    public Order place(Cart cart, Coupon coupon, int quantity) {\n        return null;\n    }\n}\n";
    // google-java-format wraps a long parameter list after the opening
    // parenthesis with a continuation indent. Java allows no trailing comma
    // in a parameter list.
    let wrapped = "public class Orders {\n  public Order place(\n      Cart cart,\n      Coupon coupon,\n      int quantity) {\n    return null;\n  }\n}\n";
    assert_eq!(changed(one_line, wrapped), [], "google-java-format");
    // An annotation is not part of the signature.
    let annotated = "public class Orders {\n    @Deprecated\n    @Override public Order place(Cart cart, Coupon coupon, int quantity) {\n        return null;\n    }\n}\n";
    assert_eq!(changed(one_line, annotated), [], "annotation");
    // A parameter's type is.
    let retyped = "public class Orders {\n    public Order place(Basket cart, Coupon coupon, int quantity) {\n        return null;\n    }\n}\n";
    assert_eq!(
        changed(one_line, retyped),
        [langspan_graph::SymbolChange {
            name: "place".into(),
            kind: SymbolKind::Method,
            change: Change::SignatureChanged {
                before: "public Order place(Cart cart, Coupon coupon, int quantity)".into(),
                after: "public Order place(Basket cart, Coupon coupon, int quantity)".into(),
            },
        }]
    );
    // The issue's example: a parameter added.
    let before = "public class Orders {\n    public Order place(Cart cart) { return null; }\n}\n";
    let after = "public class Orders {\n    public Order place(Cart cart, Coupon coupon) { return null; }\n}\n";
    assert_eq!(
        changed(before, after)[0].change,
        Change::SignatureChanged {
            before: "public Order place(Cart cart)".into(),
            after: "public Order place(Cart cart, Coupon coupon)".into(),
        }
    );
    // A body edit and a private method's change are not interface changes.
    let body = "public class Orders {\n    public Order place(Cart cart) { return cart.order(); }\n    private void hidden(int a) {}\n}\n";
    let body_after = "public class Orders {\n    public Order place(Cart cart) { return null; }\n    private void hidden(long a) {}\n}\n";
    assert_eq!(changed(body, body_after), []);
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
        [langspan_graph::SymbolChange {
            name: "IDS".into(),
            kind: SymbolKind::Constant,
            change: Change::SignatureChanged {
                before: "public static final int IDS[]".into(),
                after: "public static final int IDS[][]".into(),
            },
        }]
    );
    // One field, differently dimensioned constants.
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
        [langspan_graph::SymbolChange {
            name: "value".into(),
            kind: SymbolKind::Method,
            change: Change::SignatureChanged {
                before: "String value()".into(),
                after: "String[] value()".into(),
            },
        }]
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
fn a_java_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(
        Language::Java,
        b"public class Ok {\n    public void fine() {}\n}\nclass Broken {\n    void half( {{{\n",
    )
    .unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "fine"));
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

#[test]
fn csharp_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = extract(Language::CSharp, ORDERS_CS.as_bytes()).unwrap();
    assert!(!graph.partial);
    let found: Vec<(&str, SymbolKind, u32, u32, &str)> = graph
        .symbols
        .iter()
        .map(|symbol| {
            (
                symbol.name.as_str(),
                symbol.kind,
                symbol.line,
                symbol.end_line,
                symbol.signature.as_str(),
            )
        })
        .collect();
    use SymbolKind::{Constant, Interface, Method, Type};
    assert_eq!(
        found,
        [
            // Line 10: the class starts after its doc comment and attribute.
            (
                "Orders",
                Type,
                10,
                52,
                "public sealed class Orders : Base, IPlacer"
            ),
            ("Limit", Constant, 12, 12, "public const int Limit"),
            // One field, two constants.
            ("Prefix", Constant, 13, 13, "internal const string Prefix"),
            ("Suffix", Constant, 13, 13, "internal const string Suffix"),
            (
                "Timeout",
                Constant,
                14,
                14,
                "public static readonly TimeSpan Timeout"
            ),
            // The constructor initializer is the body's first step, not
            // what a caller writes.
            ("Orders", Method, 17, 20, "public Orders(Cart cart)"),
            // Line 23: after `[Obsolete]`, which is not in the signature.
            ("Place", Method, 23, 26, "public Order Place(Cart cart)"),
            (
                "HistoryAsync",
                Method,
                28,
                31,
                "protected internal async Task<IList<T>> HistoryAsync<T>(int limit = 10) where T : class"
            ),
            (
                "Helper",
                Method,
                33,
                33,
                "private protected Order Helper(Cart cart)"
            ),
            ("Reset", Method, 35, 35, "internal void Reset()"),
            // A property is its accessors, without their bodies.
            (
                "Count",
                Method,
                37,
                37,
                "public int Count { get; private set; }"
            ),
            ("Label", Method, 39, 39, "public string Label { get; }"),
            ("Status", Type, 41, 45, "public enum Status"),
            ("Open", Constant, 43, 43, "Open"),
            ("Closed", Constant, 44, 44, "Closed"),
            (
                "Line",
                Type,
                47,
                47,
                "public record Line(string Sku, int Quantity)"
            ),
            (
                "Changed",
                Type,
                49,
                49,
                "public delegate void Changed(object sender, EventArgs e)"
            ),
            ("Cancel", Method, 51, 51, "void IPlacer.Cancel(Order order)"),
            ("IPlacer", Interface, 54, 63, "interface IPlacer"),
            ("Max", Constant, 56, 56, "const int Max"),
            ("Place", Method, 58, 58, "Order Place(Cart cart)"),
            ("Cancel", Method, 60, 60, "void Cancel(Order order)"),
            ("Secret", Method, 62, 62, "private void Secret()"),
            ("Cart", Type, 65, 68, "public struct Cart"),
        ]
    );
    // A definition's bytes start after its attributes and doc comment.
    let place = &graph.symbols[6];
    assert!(ORDERS_CS[place.bytes.clone()].starts_with("public Order Place(Cart cart)\n"));
    assert!(ORDERS_CS[place.bytes.clone()].ends_with('}'));
    assert!(refers(&graph, "Helper") && refers(&graph, "Cart") && refers(&graph, "Max"));
    assert!(
        graph.references.iter().all(|r| r.name != "Reset"),
        "a definition's own name is not a reference to it"
    );
    // Namespaces, like Java packages, are not symbols: every file declares one.
    assert!(graph.symbols.iter().all(|s| s.kind != SymbolKind::Module));
    assert!(
        !refers(&graph, "Shop"),
        "a namespace's own name is not a mention"
    );
    let imports: Vec<&str> = graph.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        imports,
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
fn csharp_exports_what_another_assembly_can_reach() {
    let graph = extract(Language::CSharp, ORDERS_CS.as_bytes()).unwrap();
    let exported = |name: &str, line: u32| {
        graph
            .symbols
            .iter()
            .find(|symbol| symbol.name == name && symbol.line == line)
            .unwrap_or_else(|| panic!("{name} at {line}"))
            .exported
    };
    // `public`, `protected` and `protected internal` are reachable from
    // another assembly.
    assert!(exported("Orders", 10) && exported("Orders", 17) && exported("Place", 23));
    assert!(
        exported("HistoryAsync", 28),
        "protected internal reaches subclasses elsewhere"
    );
    assert!(exported("Limit", 12) && exported("Timeout", 14));
    assert!(exported("Count", 37) && exported("Label", 39));
    assert!(exported("Status", 41) && exported("Line", 47) && exported("Changed", 49));
    assert!(exported("Cart", 65));
    // `internal`, `private protected`, `private` and no modifier are not.
    assert!(!exported("Prefix", 13) && !exported("Suffix", 13));
    assert!(
        !exported("Helper", 33),
        "private protected stays in the assembly"
    );
    assert!(!exported("Reset", 35));
    assert!(
        !exported("IPlacer", 54),
        "a top-level type is internal by default"
    );
    assert!(
        !exported("Cancel", 51),
        "an explicit implementation is reached through its interface"
    );
    // Enum members are public; an interface's members are public unless
    // declared private.
    assert!(exported("Open", 43) && exported("Closed", 44));
    assert!(exported("Max", 56) && exported("Place", 58) && exported("Cancel", 60));
    assert!(!exported("Secret", 62));
    // Inside an interface, where members default to public, an explicit
    // implementation of a base interface's member and an `internal` member
    // are still not exported; a `protected internal` one is.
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
    let changed = |before: &str, after: &str| {
        let before = extract(Language::CSharp, before.as_bytes()).unwrap();
        let after = extract(Language::CSharp, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line = "public class Orders\n{\n    public Order Place(Cart cart, Coupon coupon, int quantity)\n    {\n        return null;\n    }\n}\n";
    // `dotnet format` keeps a wrapped parameter list as written: one
    // parameter per line after the opening parenthesis. C# allows no
    // trailing comma in a parameter list.
    let wrapped = "public class Orders\n{\n    public Order Place(\n        Cart cart,\n        Coupon coupon,\n        int quantity)\n    {\n        return null;\n    }\n}\n";
    assert_eq!(changed(one_line, wrapped), [], "a rewrap");
    // An attribute is not part of the signature.
    let attributed = "public class Orders\n{\n    [Obsolete]\n    [return: NotNull] public Order Place(Cart cart, Coupon coupon, int quantity)\n    {\n        return null;\n    }\n}\n";
    assert_eq!(changed(one_line, attributed), [], "attribute");
    // A parameter's type is.
    let retyped = "public class Orders\n{\n    public Order Place(Basket cart, Coupon coupon, int quantity)\n    {\n        return null;\n    }\n}\n";
    assert_eq!(
        changed(one_line, retyped),
        [langspan_graph::SymbolChange {
            name: "Place".into(),
            kind: SymbolKind::Method,
            change: Change::SignatureChanged {
                before: "public Order Place(Cart cart, Coupon coupon, int quantity)".into(),
                after: "public Order Place(Basket cart, Coupon coupon, int quantity)".into(),
            },
        }]
    );
    // The issue's example in C#: a parameter added.
    let before = "public class Orders\n{\n    public Order Place(Cart cart) => null;\n}\n";
    let after =
        "public class Orders\n{\n    public Order Place(Cart cart, Coupon coupon) => null;\n}\n";
    assert_eq!(
        changed(before, after)[0].change,
        Change::SignatureChanged {
            before: "public Order Place(Cart cart)".into(),
            after: "public Order Place(Cart cart, Coupon coupon)".into(),
        }
    );
    // A body edit, an expression body, a constructor initializer, a
    // property's initial value and a private method's change are not
    // interface changes.
    let body = "public class Orders\n{\n    public Orders() : base() { }\n    public Order Place(Cart cart) { return cart.Order(); }\n    public int Count { get; set; } = 1;\n    private void Hidden(int a) { }\n}\n";
    let body_after = "public class Orders\n{\n    public Orders() : this(1) { }\n    public Order Place(Cart cart) => null;\n    public int Count { get; set; } = 2;\n    private void Hidden(long a) { }\n}\n";
    assert_eq!(changed(body, body_after), []);
    // A property losing its setter or retyped is.
    let read_only = "public class Orders\n{\n    public Orders() : base() { }\n    public Order Place(Cart cart) { return cart.Order(); }\n    public int Count { get; } = 1;\n    private void Hidden(int a) { }\n}\n";
    assert_eq!(
        changed(body, read_only),
        [langspan_graph::SymbolChange {
            name: "Count".into(),
            kind: SymbolKind::Method,
            change: Change::SignatureChanged {
                before: "public int Count { get; set; }".into(),
                after: "public int Count { get; }".into(),
            },
        }]
    );
    // An accessor's own body is not part of the property's signature.
    let bodied = "public class Orders\n{\n    public Orders() : base() { }\n    public Order Place(Cart cart) { return cart.Order(); }\n    public int Count { get { return 1; } set { } }\n    private void Hidden(int a) { }\n}\n";
    assert_eq!(changed(body, bodied), [], "accessor bodies");
}

#[test]
fn a_csharp_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(
        Language::CSharp,
        b"public class Ok\n{\n    public void Fine() { }\n}\nclass Broken\n{\n    void Half( {{{\n",
    )
    .unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "Fine"));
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

fn found(graph: &FileGraph) -> Vec<(&str, SymbolKind, u32, u32, &str, bool)> {
    graph
        .symbols
        .iter()
        .map(|symbol| {
            (
                symbol.name.as_str(),
                symbol.kind,
                symbol.line,
                symbol.end_line,
                symbol.signature.as_str(),
                symbol.exported,
            )
        })
        .collect()
}

/// In a header everything is exported: every file that includes it can use
/// it, `static inline` functions and macros included.
#[test]
fn c_header_definitions_of_each_kind_with_lines_signatures_references_and_imports() {
    let graph = extract(Language::CHeader, ORDERS_H.as_bytes()).unwrap();
    assert!(!graph.partial);
    use SymbolKind::{Constant, Function, Type};
    assert_eq!(
        found(&graph),
        [
            // A macro's value is not part of its signature, as a Java
            // constant's is not; its line ends before the next.
            (
                "SHOP_ORDERS_H",
                Constant,
                2,
                2,
                "#define SHOP_ORDERS_H",
                true
            ),
            ("MAX_ITEMS", Constant, 7, 7, "#define MAX_ITEMS", true),
            ("CLAMP", Function, 8, 8, "#define CLAMP(x, lo, hi)", true),
            // A struct starts at `struct`, after its comment, and its
            // fields are not part of its signature.
            ("order", Type, 11, 14, "struct order", true),
            (
                "order_t",
                Type,
                16,
                16,
                "typedef struct order order_t",
                true
            ),
            (
                "order_cb",
                Type,
                18,
                18,
                "typedef int (*order_cb)(struct order *order, void *data)",
                true
            ),
            ("CLOSED", Constant, 20, 20, "CLOSED", true),
            ("OPEN", Constant, 20, 20, "OPEN", true),
            ("status", Type, 20, 20, "enum status", true),
            (
                "ORDER_LIMIT",
                Constant,
                22,
                22,
                "extern const int ORDER_LIMIT",
                true
            ),
            // A prototype is a header's interface.
            (
                "place",
                Function,
                24,
                24,
                "struct order *place(struct cart *cart, int quantity)",
                true
            ),
            (
                "is_open",
                Function,
                26,
                29,
                "static inline int is_open(const struct order *order)",
                true
            ),
        ]
    );
    let imports: Vec<&str> = graph.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(imports, ["<stddef.h>", "cart.h"]);
    // `struct cart` and `order->id` mention names; `size_t`, like `int`, is
    // a primitive type to the grammar.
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
    let graph = extract(Language::C, ORDERS_C.as_bytes()).unwrap();
    assert!(!graph.partial);
    use SymbolKind::{Constant, Function, Type};
    assert_eq!(
        found(&graph),
        [
            ("LOCAL_LIMIT", Constant, 3, 3, "#define LOCAL_LIMIT", false),
            ("ORDER_LIMIT", Constant, 5, 5, "const int ORDER_LIMIT", true),
            (
                "PREFIX",
                Constant,
                6,
                6,
                "static const char *const PREFIX",
                false
            ),
            // `greeting` points to constant text but can itself be changed,
            // and `placed` is a variable: neither is a definition here.
            ("ledger", Type, 10, 10, "struct ledger", false),
            (
                "count_items",
                Function,
                12,
                12,
                "static int count_items(struct cart *cart)",
                false
            ),
            (
                "place",
                Function,
                14,
                20,
                "struct order *place(struct cart *cart, int quantity)",
                true
            ),
            (
                "count_items",
                Function,
                22,
                25,
                "static int count_items(struct cart *cart)",
                false
            ),
            // The name of a function returning a function pointer.
            ("picker", Function, 27, 30, "int (*picker(void))(int)", true),
        ]
    );
    // A constant inside a function body is local, not a definition.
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
    let changed = |before: &str, after: &str| {
        let before = extract(Language::CHeader, before.as_bytes()).unwrap();
        let after = extract(Language::CHeader, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line = "struct order *place(struct cart *cart, int quantity, const char *note);\n";
    // clang-format's rewrap: arguments aligned after the parenthesis, and
    // the pointer star moved to the type.
    let wrapped = "struct order* place(struct cart* cart,\n                    int quantity,\n                    const char* note);\n";
    assert_eq!(changed(one_line, wrapped), [], "a rewrap");
    let retyped = "struct order *place(struct cart *cart, long quantity, const char *note);\n";
    assert_eq!(
        changed(one_line, retyped),
        [langspan_graph::SymbolChange {
            name: "place".into(),
            kind: SymbolKind::Function,
            change: Change::SignatureChanged {
                before: "struct order *place(struct cart *cart, int quantity, const char *note)"
                    .into(),
                after: "struct order *place(struct cart *cart, long quantity, const char *note)"
                    .into(),
            },
        }]
    );
    // A macro's value, a struct's fields and a body are not interface
    // changes; a function-like macro's parameters are.
    let before = "#define LIMIT 1\n#define TWICE(x) ((x) * 2)\nstruct cart { int size; };\nstatic inline int f(int a) { return a; }\n";
    let after = "#define LIMIT 2\n#define TWICE(x) ((x) + (x))\nstruct cart { long size; int n; };\nstatic inline int f(int a) { return a + 1; }\n";
    assert_eq!(changed(before, after), []);
    let changes = changed(before, &before.replace("TWICE(x)", "TWICE(x, y)"));
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "TWICE");
}

#[test]
fn a_c_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(
        Language::C,
        b"int fine(void) { return 0; }\nint half( {{{\n",
    )
    .unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "fine"));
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
    // Without block digests a rename is a removal and an addition; no link
    // between them is claimed (renames with digests: `tests/renames.rs`).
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
    let text = |changes: Vec<langspan_graph::SymbolChange>| {
        changes
            .into_iter()
            .filter(|change| change.name == "text")
            .map(|change| change.change)
            .collect::<Vec<_>>()
    };
    // The same signature twice is not a changed signature: one more
    // definition has that name.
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
    // Order is not a change, and bodies are not interfaces.
    let swapped = version(
        "pub struct A;\npub struct B;\nimpl B {\n    pub fn text(&self) -> String { String::new() }\n}\nimpl A {\n    pub fn text(&self) -> String { \"x\".into() }\n}\n",
    );
    assert_eq!(text(diff(&two, &swapped)), []);
    // An added definition with its own signature keeps every earlier one:
    // still an addition, naming only the new signature.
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
    // A real change to one of two is still a changed signature.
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
    // From two to none is a removal of the name, as for one.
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
    // Deep nesting must not overflow the stack; many names must stay bounded.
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
    let changed = |language: Language, before: &str, after: &str| {
        let before = extract(language, before.as_bytes()).unwrap();
        let after = extract(language, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    // rustfmt: one line, then wrapped with a trailing comma, then a where
    // clause rewrapped with its own trailing comma.
    let rust =
        "pub fn upload<T: AsRef<str>>(path: T, retries: u32) -> bool where T: Clone { true }\n";
    let rustfmt = "pub fn upload<T: AsRef<str>>(\n    path: T,\n    retries: u32,\n) -> bool\nwhere\n    T: Clone,\n{\n    true\n}\n";
    assert_eq!(changed(Language::Rust, rust, rustfmt), [], "rustfmt");
    // black: wrapped arguments with a magic trailing comma.
    let python = "def upload(path: str, retries: int = 3) -> bool:\n    return True\n";
    let black = "def upload(\n    path: str,\n    retries: int = 3,\n) -> bool:\n    return True\n";
    assert_eq!(changed(Language::Python, python, black), [], "black");
    // prettier: wrapped parameters, trailing comma, spacing inside braces.
    let typescript =
        "export function upload(path: string, opts: {retries: number}): boolean { return true; }\n";
    let prettier = "export function upload(\n  path: string,\n  opts: { retries: number },\n): boolean {\n  return true;\n}\n";
    assert_eq!(
        changed(Language::TypeScript, typescript, prettier),
        [],
        "prettier"
    );
    // gofmt keeps a trailing comma when a parameter list is wrapped.
    let go = "package p\n\nfunc Upload(path string, retries int) bool { return true }\n";
    let gofmt =
        "package p\n\nfunc Upload(\n\tpath string,\n\tretries int,\n) bool {\n\treturn true\n}\n";
    assert_eq!(changed(Language::Go, go, gofmt), [], "gofmt");

    // A real parameter change through the same formatter still counts, and
    // the notice shows the signatures as written.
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
    // Words stay apart: `u32` to `u 32` is not whitespace around punctuation.
    let renamed = "pub fn upload(path: &str, n: u32) -> bool { true }\n";
    let retyped = "pub fn upload(path: &str, n: u64) -> bool { true }\n";
    assert_eq!(changed(Language::Rust, renamed, retyped).len(), 1);
}

#[test]
fn a_one_element_tuple_losing_its_comma_is_a_signature_change_and_a_wrapped_one_is_not() {
    let changed = |language: Language, before: &str, after: &str| {
        let before = extract(language, before.as_bytes()).unwrap();
        let after = extract(language, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    // `(1,)` is a tuple and `(1)` is the integer 1: callers that omit the
    // argument get another type.
    let tuple = "def upload(values=(1,)):\n    return values\n";
    let scalar = "def upload(values=(1)):\n    return values\n";
    assert_eq!(changed(Language::Python, tuple, scalar).len(), 1, "python");
    // Rust's one-element tuple type, as a parameter and as a return type.
    let rust_tuple = "pub fn f(x: (u32,)) -> (u8,) { (0,) }\n";
    let rust_plain = "pub fn f(x: (u32)) -> (u8,) { (0,) }\n";
    let rust_return = "pub fn f(x: (u32,)) -> (u8) { 0 }\n";
    assert_eq!(changed(Language::Rust, rust_tuple, rust_plain).len(), 1);
    assert_eq!(changed(Language::Rust, rust_tuple, rust_return).len(), 1);
    // black wraps a single parameter with a magic trailing comma: the
    // parameter list's comma is optional, the tuple's is kept.
    let black = "def upload(\n    values=(1,),\n):\n    return values\n";
    assert_eq!(changed(Language::Python, tuple, black), [], "black");
    // A trailing comma in a list of two or more stays optional.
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
    let graph = extract(Language::Ruby, RUBY.as_bytes()).unwrap();
    assert!(!graph.partial);
    assert_eq!(
        names(&graph),
        [
            ("Shop", SymbolKind::Module, true),
            ("MAX", SymbolKind::Constant, true),
            ("HIDDEN", SymbolKind::Constant, false),
            ("Orders", SymbolKind::Type, true),
            ("place", SymbolKind::Method, true),
            ("build", SymbolKind::Method, true),
            ("audit", SymbolKind::Method, true),
            ("secret", SymbolKind::Method, false),
            ("guarded", SymbolKind::Method, false),
            ("open_again", SymbolKind::Method, true),
            ("named", SymbolKind::Method, false),
            ("Line", SymbolKind::Type, true),
            ("helper", SymbolKind::Function, true),
        ]
    );
    let find = |name: &str| graph.symbols.iter().find(|s| s.name == name).unwrap();
    assert_eq!(find("place").signature, "def place(cart, coupon = nil)");
    assert_eq!((find("place").line, find("place").end_line), (11, 13));
    assert_eq!(find("build").signature, "def self.build(cart)");
    assert_eq!(find("Orders").signature, "class Orders < Base");
    assert_eq!(find("audit").signature, "def audit");
    assert_eq!(find("helper").signature, "def helper(a, b)");
    let imports: Vec<_> = graph.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(imports, ["./cart", "json"]);
    assert!(refers(&graph, "Base") && refers(&graph, "total"));
    // A definition's own name is not a reference to it.
    assert!(!refers(&graph, "helper"));
}

#[test]
fn a_ruby_rewrap_is_not_a_signature_change_and_a_parameter_change_is() {
    let changed = |before: &str, after: &str| {
        let before = extract(Language::Ruby, before.as_bytes()).unwrap();
        let after = extract(Language::Ruby, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line = "def place(cart, coupon = nil)\n  1\nend\n";
    let wrapped = "def place(cart,\n          coupon = nil)\n  2\nend\n";
    assert_eq!(changed(one_line, wrapped), [], "a rewrap and a new body");
    let more = "def place(cart, coupon = nil, note)\n  1\nend\n";
    let changes = changed(one_line, more);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "place");
    assert!(matches!(changes[0].change, Change::SignatureChanged { .. }));
}

#[test]
fn a_ruby_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(Language::Ruby, b"def fine(a)\n  a\nend\ndef half(( {{{\n").unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "fine"));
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
    let graph = extract(Language::Php, PHP.as_bytes()).unwrap();
    assert!(!graph.partial);
    assert_eq!(
        names(&graph),
        [
            ("LIMIT", SymbolKind::Constant, true),
            ("helper", SymbolKind::Function, true),
            ("Placer", SymbolKind::Interface, true),
            ("cancel", SymbolKind::Method, true),
            ("Orders", SymbolKind::Type, true),
            ("MAX", SymbolKind::Constant, true),
            ("SECRET", SymbolKind::Constant, false),
            ("__construct", SymbolKind::Method, true),
            ("place", SymbolKind::Method, true),
            ("hidden", SymbolKind::Method, false),
            ("guarded", SymbolKind::Method, true),
            // Both on one line: ordered by name.
            ("Hearts", SymbolKind::Constant, true),
            ("Suit", SymbolKind::Type, true),
        ]
    );
    let find = |name: &str| graph.symbols.iter().find(|s| s.name == name).unwrap();
    assert_eq!(
        find("helper").signature,
        "function helper(int $a, string ...$rest): int"
    );
    assert_eq!(
        find("place").signature,
        "public function place(Cart $cart, ?Coupon $coupon = null): Order"
    );
    assert_eq!(find("place").line, 20);
    assert_eq!(
        find("Orders").signature,
        "abstract class Orders extends Base implements Placer"
    );
    assert_eq!(
        find("cancel").signature,
        "public function cancel(Order $o): void"
    );
    assert_eq!(find("Suit").signature, "enum Suit: string");
    let imports: Vec<_> = graph.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        imports,
        [
            "Shop\\Cart",
            "Shop\\Util\\Money",
            "Shop\\Util\\Tax",
            "./helpers.php",
            "./other.php"
        ]
    );
    assert!(refers(&graph, "Base") && refers(&graph, "total"));
    // A definition's own name and a variable's are not references.
    assert!(!refers(&graph, "helper") && !refers(&graph, "cart") && !refers(&graph, "a"));
}

#[test]
fn a_php_rewrap_is_not_a_signature_change_and_a_type_change_is() {
    let changed = |before: &str, after: &str| {
        let before = extract(Language::Php, before.as_bytes()).unwrap();
        let after = extract(Language::Php, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line =
        "<?php\nclass O { public function place(Cart $cart, int $n): Order { return 1; } }\n";
    let wrapped = "<?php\nclass O { public function place(\n    Cart $cart,\n    int $n\n): Order { return 2; } }\n";
    assert_eq!(changed(one_line, wrapped), [], "a rewrap and a new body");
    let typed =
        "<?php\nclass O { public function place(Cart $cart, string $n): Order { return 1; } }\n";
    let changes = changed(one_line, typed);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "place");
    assert!(matches!(changes[0].change, Change::SignatureChanged { .. }));
}

#[test]
fn a_php_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(
        Language::Php,
        b"<?php\nfunction fine($a) { return $a; }\nfunction half(( {{{\n",
    )
    .unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "fine"));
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
    let graph = extract(Language::CppHeader, ORDERS_HPP.as_bytes()).unwrap();
    assert!(!graph.partial);
    use SymbolKind::{Constant, Function, Method, Module, Type};
    assert_eq!(
        found(&graph),
        [
            ("shop", Module, 2, 18, "namespace shop", true),
            ("MAX_ITEMS", Constant, 3, 3, "constexpr int MAX_ITEMS", true),
            ("Id", Type, 4, 4, "using Id = long", true),
            // A template starts at `template`, which its signature keeps.
            (
                "first",
                Function,
                5,
                6,
                "template <typename T> T first(const T& items, int n = 1)",
                true
            ),
            ("Orders", Type, 7, 15, "class Orders", true),
            ("audit", Method, 8, 8, "int audit()", false),
            ("Orders", Method, 10, 10, "Orders(int limit)", true),
            (
                "place",
                Method,
                11,
                11,
                "virtual Order place(Cart cart) const",
                true
            ),
            ("count", Method, 12, 12, "static int count()", true),
            ("guard", Method, 14, 14, "void guard()", false),
            // A data member is not a definition.
            ("Point", Type, 16, 16, "struct Point", true),
            ("Color", Type, 17, 17, "enum class Color", true),
            ("Red", Constant, 17, 17, "Red", true),
        ]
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
        // A `.h` file stays C, which a C++ header parses as as far as it can.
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
    let graph = extract(Language::Cpp, ORDERS_CPP.as_bytes()).unwrap();
    assert!(!graph.partial);
    use SymbolKind::{Constant, Function, Method, Type};
    assert_eq!(
        found(&graph),
        [
            ("helper", Function, 3, 3, "int helper(int x)", false),
            (
                "local_count",
                Function,
                5,
                5,
                "static int local_count()",
                false
            ),
            ("LIMIT", Constant, 6, 6, "const int LIMIT", false),
            ("SHARED", Constant, 7, 7, "extern const int SHARED", true),
            ("Hidden", Type, 8, 8, "class Hidden", false),
            ("run", Method, 8, 8, "void run()", false),
            (
                "place",
                Method,
                9,
                11,
                "Order shop::Orders::place(Cart cart) const",
                true
            ),
            ("total", Function, 12, 12, "int total(int a, int b)", true),
        ]
    );
    // The class and namespace a method is qualified by are references.
    assert!(refers(&graph, "Orders") && refers(&graph, "make"));
    assert!(!refers(&graph, "place"));
}

#[test]
fn a_cpp_rewrap_is_not_a_signature_change_and_a_type_change_is() {
    let changed = |before: &str, after: &str| {
        let before = extract(Language::CppHeader, before.as_bytes()).unwrap();
        let after = extract(Language::CppHeader, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line = "class Orders {\npublic:\n  Order place(const Cart& cart, int quantity);\n};\ntemplate <typename T> T first(T items);\n";
    // clang-format's rewrap: arguments aligned after the parenthesis, the
    // reference moved to the name, and the template on its own line.
    let wrapped = "class Orders {\npublic:\n  Order place(const Cart &cart,\n              int quantity);\n};\ntemplate<typename T>\nT first(T items);\n";
    assert_eq!(changed(one_line, wrapped), [], "a rewrap");
    let retyped = one_line.replace("int quantity", "long quantity");
    assert_eq!(
        changed(one_line, &retyped),
        [langspan_graph::SymbolChange {
            name: "place".into(),
            kind: SymbolKind::Method,
            change: Change::SignatureChanged {
                before: "Order place(const Cart& cart, int quantity)".into(),
                after: "Order place(const Cart& cart, long quantity)".into(),
            },
        }]
    );
    // A private member is no one else's interface.
    let private = one_line.replace("public:\n", "");
    assert_eq!(
        changed(&private, &private.replace("int quantity", "long quantity")),
        []
    );
}

#[test]
fn a_cpp_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(
        Language::Cpp,
        b"int fine(int a) { return a; }\nclass Half { void f( {{{\n",
    )
    .unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "fine"));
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
    let graph = extract(Language::Kotlin, KOTLIN.as_bytes()).unwrap();
    assert!(!graph.partial);
    assert_eq!(
        names(&graph),
        [
            ("LIMIT", SymbolKind::Constant, true),
            ("TOP", SymbolKind::Constant, true),
            ("helper", SymbolKind::Function, false),
            ("Orders", SymbolKind::Type, false),
            // Members of an internal class are as hidden as the class.
            ("place", SymbolKind::Method, false),
            ("MAX", SymbolKind::Constant, false),
            ("make", SymbolKind::Method, false),
            ("Order", SymbolKind::Type, true),
            ("Color", SymbolKind::Type, true),
            ("RED", SymbolKind::Constant, true),
            ("GREEN", SymbolKind::Constant, true),
            ("Registry", SymbolKind::Type, true),
            ("add", SymbolKind::Method, true),
            ("Store", SymbolKind::Interface, true),
            ("save", SymbolKind::Method, true),
            ("Id", SymbolKind::Type, true),
        ]
    );
    let find = |name: &str| graph.symbols.iter().find(|s| s.name == name).unwrap();
    assert_eq!(
        find("helper").signature,
        "private fun helper(x: Int = 1, vararg rest: String): Int"
    );
    assert_eq!(
        find("place").signature,
        "fun place(cart: Cart, coupon: String? = null): Order"
    );
    assert_eq!((find("place").line, find("place").end_line), (14, 18));
    assert!(find("place").block.is_some());
    // The annotation is not part of the class's signature or its lines.
    assert_eq!(
        find("Orders").signature,
        "internal class Orders(val cart: Cart) : Base(), Store"
    );
    assert_eq!((find("Orders").line, find("Orders").end_line), (13, 24));
    assert_eq!(find("TOP").signature, "val TOP: Int");
    assert_eq!(find("Store").signature, "interface Store");
    assert_eq!(find("Id").signature, "typealias Id = Long");
    let imports: Vec<_> = graph.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(imports, ["shop.cart.Cart", "shop.util.*"]);
    assert!(refers(&graph, "Base") && refers(&graph, "total") && refers(&graph, "Cart"));
    // A definition's own name, the package and a local function are not
    // references.
    assert!(!refers(&graph, "helper") && !refers(&graph, "orders") && !refers(&graph, "inner"));
}

#[test]
fn a_kotlin_rewrap_is_not_a_signature_change_and_a_type_change_is() {
    let changed = |before: &str, after: &str| {
        let before = extract(Language::Kotlin, before.as_bytes()).unwrap();
        let after = extract(Language::Kotlin, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line = "class O {\n    fun place(cart: Cart, n: Int): Order { return a }\n}\n";
    let wrapped = "class O {\n    fun place(\n        cart: Cart,\n        n: Int\n    ): Order { return b }\n}\n";
    assert_eq!(changed(one_line, wrapped), [], "a rewrap and a new body");
    let typed = "class O {\n    fun place(cart: Cart, n: Long): Order { return a }\n}\n";
    let changes = changed(one_line, typed);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "place");
    assert!(matches!(changes[0].change, Change::SignatureChanged { .. }));
}

#[test]
fn a_kotlin_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(Language::Kotlin, b"fun fine(a: Int) = a\nfun half(( {{{\n").unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "fine"));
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
    let graph = extract(Language::Swift, SWIFT.as_bytes()).unwrap();
    assert!(!graph.partial);
    assert_eq!(
        names(&graph),
        [
            ("limit", SymbolKind::Constant, true),
            ("place", SymbolKind::Function, true),
            ("helper", SymbolKind::Function, false),
            ("half", SymbolKind::Function, false),
            // Swift's default access, internal, is the module's.
            ("Basket", SymbolKind::Type, true),
            ("init", SymbolKind::Method, true),
            ("add", SymbolKind::Method, true),
            ("subscript", SymbolKind::Method, true),
            ("Point", SymbolKind::Type, true),
            ("Color", SymbolKind::Type, true),
            ("green", SymbolKind::Constant, true),
            ("red", SymbolKind::Constant, true),
            ("blue", SymbolKind::Constant, true),
            ("Counter", SymbolKind::Type, true),
            ("Shape", SymbolKind::Interface, true),
            ("area", SymbolKind::Method, true),
            ("Id", SymbolKind::Type, true),
            // A method in an extension; the extension is no type of its own.
            ("total", SymbolKind::Method, true),
            // Members of a private type are as hidden as the type.
            ("Secret", SymbolKind::Type, false),
            ("peek", SymbolKind::Method, false),
        ]
    );
    let find = |name: &str| graph.symbols.iter().find(|s| s.name == name).unwrap();
    // The attribute is not part of the function's signature or its lines.
    assert_eq!(
        find("place").signature,
        "public func place(_ cart: Cart, by user: User = .guest) -> Order"
    );
    assert_eq!((find("place").line, find("place").end_line), (8, 11));
    assert!(find("place").block.is_some());
    assert_eq!(find("Basket").signature, "class Basket: Base");
    assert_eq!((find("Basket").line, find("Basket").end_line), (16, 21));
    assert_eq!(find("init").signature, "init(items: [Item])");
    assert_eq!(find("subscript").signature, "subscript(index: Int) -> Item");
    assert_eq!(find("limit").signature, "let limit");
    assert_eq!(find("blue").signature, "blue(Int)");
    assert_eq!(find("green").signature, "green");
    assert_eq!(find("Shape").signature, "protocol Shape");
    assert_eq!(find("Id").signature, "typealias Id = String");
    let imports: Vec<_> = graph.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(imports, ["Foundation", "Shop.Cart"]);
    assert!(refers(&graph, "Base") && refers(&graph, "total") && refers(&graph, "Cart"));
    // The extension mentions the type it extends.
    assert!(refers(&graph, "Basket"));
    // A definition's own name and a local function are not references.
    for own in ["place", "inner", "limit", "red", "Shape", "Id", "area"] {
        assert!(!refers(&graph, own), "{own}");
    }
}

#[test]
fn a_swift_rewrap_is_not_a_signature_change_and_a_type_or_label_change_is() {
    let changed = |before: &str, after: &str| {
        let before = extract(Language::Swift, before.as_bytes()).unwrap();
        let after = extract(Language::Swift, after.as_bytes()).unwrap();
        diff(&before, &after)
    };
    let one_line = "struct O {\n    func place(cart: Cart, n: Int) -> Order { a }\n}\n";
    let wrapped = "struct O {\n    func place(\n        cart: Cart,\n        n: Int\n    ) -> Order { b }\n}\n";
    assert_eq!(changed(one_line, wrapped), [], "a rewrap and a new body");
    for after in [
        "struct O {\n    func place(cart: Cart, n: Int64) -> Order { a }\n}\n",
        "struct O {\n    func place(cart: Cart, count n: Int) -> Order { a }\n}\n",
    ] {
        let changes = changed(one_line, after);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0].name, "place");
        assert!(matches!(changes[0].change, Change::SignatureChanged { .. }));
    }
}

#[test]
fn a_swift_file_that_does_not_parse_is_indexed_as_far_as_it_parsed() {
    let graph = extract(Language::Swift, b"func fine(a: Int) {}\nfunc half(( {{{\n").unwrap();
    assert!(graph.partial);
    assert!(graph.symbols.iter().any(|symbol| symbol.name == "fine"));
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
