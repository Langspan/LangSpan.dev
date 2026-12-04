//! Call sites and parameter counts, for the write-time break alert
//! (ADR 0029). Both are name-level facts: nothing here resolves which
//! definition a call reaches.
use langspan_graph::{Arity, Call, Language, arity, calls};

fn found(language: Language, source: &str) -> Vec<(String, u32, Option<u32>, bool)> {
    calls(language, source.as_bytes())
        .unwrap()
        .into_iter()
        .map(
            |Call {
                 name,
                 line,
                 args,
                 member,
                 ..
             }| (name, line, args, member),
        )
        .collect()
}

fn call(
    name: &str,
    line: u32,
    args: Option<u32>,
    member: bool,
) -> (String, u32, Option<u32>, bool) {
    (name.into(), line, args, member)
}

#[test]
fn rust_calls_count_their_arguments_and_say_whether_they_name_a_receiver() {
    let source = "fn main() {\n    let a = f(x);\n    store.put(a, /* note */ b);\n    api::upload(\"p\", 3);\n    g::<u8>();\n    println!(\"{}\", h(1, 2));\n}\n";
    assert_eq!(
        found(Language::Rust, source),
        [
            call("f", 2, Some(1), false),
            call("put", 3, Some(2), true),
            call("upload", 4, Some(2), false),
            call("g", 5, Some(0), false),
        ],
        "a macro's arguments are tokens, not parsed calls"
    );
}

#[test]
fn python_typescript_and_go_calls() {
    assert_eq!(
        found(
            Language::Python,
            "def main():\n    f(x)\n    api.upload(p, retries=3)\n    g(*args)\n    h(x for x in y)\n"
        ),
        [
            call("f", 2, Some(1), false),
            call("upload", 3, Some(2), true),
            call("g", 4, None, false),
            call("h", 5, Some(1), false),
        ]
    );
    assert_eq!(
        found(
            Language::TypeScript,
            "export function main() {\n  f(x);\n  api.upload(p, 3);\n  g(...rest);\n  k<number>(1);\n}\n"
        ),
        [
            call("f", 2, Some(1), false),
            call("upload", 3, Some(2), true),
            call("g", 4, None, false),
            call("k", 5, Some(1), false),
        ]
    );
    assert_eq!(
        found(
            Language::Go,
            "package main\nfunc main() {\n\tF(x)\n\tapi.Upload(p, 3)\n\tG(xs...)\n}\n"
        ),
        [
            call("F", 3, Some(1), false),
            call("Upload", 4, Some(2), true),
            call("G", 5, None, false),
        ]
    );
}

#[test]
fn java_method_calls_and_constructor_calls_count_their_arguments() {
    let source = r#"class Checkout {
    void submit() {
        Order order = orders.place(cart);
        helper(a, /* note */ b);
        Orders made = new Orders(cart);
        this.log();
        List.<String>of("a");
        super.close();
        new java.util.ArrayList<String>();
        new Runnable() { public void run() { tick(1); } };
        this(x);
    }
}
"#;
    assert_eq!(
        found(Language::Java, source),
        [
            call("place", 3, Some(1), true),
            call("helper", 4, Some(2), false),
            call("Orders", 5, Some(1), false),
            call("log", 6, Some(0), true),
            call("of", 7, Some(1), true),
            call("close", 8, Some(0), true),
            call("ArrayList", 9, Some(0), false),
            call("Runnable", 10, Some(0), false),
            call("tick", 10, Some(1), false),
        ],
        "`this(x)` names no constructor by its text"
    );
    // A call split over several lines spans all of them.
    let wrapped = calls(
        Language::Java,
        b"class A {\n  void f() {\n    orders.place(\n        cart,\n        coupon);\n  }\n}\n",
    )
    .unwrap();
    assert_eq!((wrapped[0].line, wrapped[0].lines), (3, (3, 5)));
}

#[test]
fn csharp_method_calls_and_constructor_calls_count_their_arguments() {
    let source = r#"class Checkout
{
    Order Submit()
    {
        var order = orders.Place(cart);
        Helper(a, /* note */ b);
        Orders made = new Orders(cart);
        this.Log();
        Enumerable.Empty<string>();
        base.Close();
        new System.Collections.Generic.List<string>(4);
        store?.Save(order, true);
        Convert<int>(x: 1, y: out var z);
        Orders implicitly = new(cart);
        var shape = new Shape { Size = 1 };
    }
}
"#;
    assert_eq!(
        found(Language::CSharp, source),
        [
            call("Place", 5, Some(1), true),
            call("Helper", 6, Some(2), false),
            call("Orders", 7, Some(1), false),
            call("Log", 8, Some(0), true),
            call("Empty", 9, Some(0), true),
            call("Close", 10, Some(0), true),
            call("List", 11, Some(1), false),
            call("Save", 12, Some(2), true),
            call("Convert", 13, Some(2), false),
        ],
        "a target-typed `new(...)` and an initializer without arguments name no constructor's count"
    );
    // A call split over several lines spans all of them.
    let wrapped = calls(
        Language::CSharp,
        b"class A\n{\n    void F()\n    {\n        orders.Place(\n            cart,\n            coupon);\n    }\n}\n",
    )
    .unwrap();
    assert_eq!((wrapped[0].line, wrapped[0].lines), (5, (5, 7)));
    // In a null-conditional chain, the call is named by its last member.
    assert_eq!(
        found(
            Language::CSharp,
            "class A\n{\n    void M()\n    {\n        a?.B?.G(1, 2);\n        a?.B.H(1, 2, 3);\n        a.B?.K();\n    }\n}\n"
        ),
        [
            call("G", 5, Some(2), true),
            call("H", 6, Some(3), true),
            call("K", 7, Some(0), true),
        ]
    );
}

#[test]
fn c_calls_count_their_arguments_and_say_whether_they_go_through_a_struct() {
    let source = "int submit(struct cart *cart)\n{\n    struct order *order = place(cart, MAX(1, 2));\n    hooks.notify(order);\n    hooks->log(\"placed %d\",\n        order->id);\n    (*callback)(order);\n    return count(/* none */);\n}\n";
    for language in [Language::C, Language::CHeader] {
        assert_eq!(
            found(language, source),
            [
                call("place", 3, Some(2), false),
                // A function-like macro is called as a function is.
                call("MAX", 3, Some(2), false),
                call("notify", 4, Some(1), true),
                call("log", 5, Some(2), true),
                call("count", 8, Some(0), false),
            ],
            "a call through a dereferenced pointer names no function"
        );
    }
    let calls = calls(Language::C, source.as_bytes()).unwrap();
    assert_eq!(calls[3].lines, (5, 6), "a call spans its lines");
}

fn counts(language: Language, signature: &str) -> Option<(u32, Option<u32>, bool)> {
    arity(language, signature).map(|Arity { min, max, receiver }| (min, max, receiver))
}

#[test]
fn parameter_counts_of_signatures_as_the_index_stores_them() {
    use Language::*;
    for (language, signature, expected) in [
        (Rust, "pub fn f(a: u8)", Some((1, Some(1), false))),
        (
            Rust,
            "pub fn f(a: u8, b: u8) -> bool",
            Some((2, Some(2), false)),
        ),
        (
            Rust,
            "pub fn send(&self, store: &Store) -> bool",
            Some((1, Some(1), true)),
        ),
        (Rust, "pub fn new() -> Self", Some((0, Some(0), false))),
        (Python, "def f(a)", Some((1, Some(1), false))),
        (
            Python,
            "def upload(path, retries=3)",
            Some((1, Some(2), false)),
        ),
        (
            Python,
            "def send(self, store, *, timeout: float = 1.0) -> bool",
            Some((1, Some(2), true)),
        ),
        (
            Python,
            "async def f(a, *rest, **options)",
            Some((1, None, false)),
        ),
        (Python, "def f(a, /, b)", Some((2, Some(2), false))),
        (
            TypeScript,
            "export function f(a: number)",
            Some((1, Some(1), false)),
        ),
        (
            TypeScript,
            "export function f(a: number, b?: string, c = 2): void",
            Some((1, Some(3), false)),
        ),
        (
            TypeScript,
            "export function f(...rest: number[])",
            Some((0, None, false)),
        ),
        (
            TypeScript,
            "export const f = (a: number, b: number)",
            Some((2, Some(2), false)),
        ),
        (
            TypeScript,
            "send(store: Store): boolean",
            Some((1, Some(1), false)),
        ),
        (Go, "func F(a int)", Some((1, Some(1), false))),
        (Go, "func F(a, b int) error", Some((2, Some(2), false))),
        (
            Go,
            "func (s *Store) Put(key string, values ...string)",
            Some((1, None, false)),
        ),
        (Go, "func F(int, string)", Some((2, Some(2), false))),
        (
            Java,
            "public Order place(Cart cart)",
            Some((1, Some(1), false)),
        ),
        (
            Java,
            "public Order place(Cart cart, Coupon coupon)",
            Some((2, Some(2), false)),
        ),
        (
            Java,
            "public static <T> List<T> of(String name, T... items)",
            Some((1, None, false)),
        ),
        (Java, "public Orders(Cart cart)", Some((1, Some(1), false))),
        (
            Java,
            "default void f(final int a, @Nullable String b) throws IOException",
            Some((2, Some(2), false)),
        ),
        (Java, "abstract int size()", Some((0, Some(0), false))),
        // A receiver parameter names the type of `this`; it is never passed.
        (
            Java,
            "void f(Orders this, int a)",
            Some((1, Some(1), false)),
        ),
        (
            Java,
            "public Order place(Cart cart) | public Order place(Cart cart, Coupon c)",
            None,
        ),
        (Java, "public class Orders", None),
        (Java, "public static final int LIMIT", None),
        (
            CSharp,
            "public Order Place(Cart cart)",
            Some((1, Some(1), false)),
        ),
        (
            CSharp,
            "public Order Place(Cart cart, Coupon coupon)",
            Some((2, Some(2), false)),
        ),
        // A default makes a parameter optional; `params` takes any number.
        (
            CSharp,
            "public static List<T> Of<T>(string name, int limit = 10, params T[] items) where T : class",
            Some((1, None, false)),
        ),
        (
            CSharp,
            "public bool TryGet(in Key key, ref int hint, out Value value)",
            Some((3, Some(3), false)),
        ),
        (
            CSharp,
            "public Orders(Cart cart)",
            Some((1, Some(1), false)),
        ),
        (CSharp, "Order Place(Cart cart)", Some((1, Some(1), false))),
        (
            CSharp,
            "public async Task<Order> PlaceAsync([NotNull] Cart cart)",
            Some((1, Some(1), false)),
        ),
        (
            CSharp,
            "void IPlacer.Cancel(Order order)",
            Some((1, Some(1), false)),
        ),
        // An extension method is called as `cart.Total()` or as
        // `Carts.Total(cart)`, and both are member calls: no single count.
        (CSharp, "public static int Total(this Cart cart)", None),
        (
            CSharp,
            "public Order Place(Cart cart) | public Order Place(Cart cart, Coupon c)",
            None,
        ),
        (CSharp, "public class Orders", None),
        (CSharp, "public record Line(string Sku, int Quantity)", None),
        (CSharp, "public const int Limit", None),
        (CSharp, "public int Count { get; set; }", None),
        (
            C,
            "struct order *place(struct cart *cart, int quantity)",
            Some((2, Some(2), false)),
        ),
        (
            CHeader,
            "extern int log_line(const char *format, ...)",
            Some((1, None, false)),
        ),
        // `(void)` takes none; a parameter needs no name in a prototype.
        (C, "static int count(void)", Some((0, Some(0), false))),
        (CHeader, "int sum(int, int *)", Some((2, Some(2), false))),
        (C, "int (*picker(int kind))(int)", Some((1, Some(1), false))),
        // `f()` declares no parameters before C23 and so accepts any call.
        (C, "int legacy()", None),
        // A function-like macro, a type and two declarators have no count.
        (CHeader, "#define CLAMP(x, lo, hi)", None),
        (
            CHeader,
            "typedef int (*order_cb)(struct order *order)",
            None,
        ),
        (CHeader, "int f(int a), g(int b)", None),
        // Two definitions of one name, or a signature cut at its bound,
        // have no single count.
        (Rust, "pub fn f(a: u8) | pub fn f(a: u8, b: u8)", None),
        (Rust, "pub fn f(a: u8, b: u…", None),
        // Not a function.
        (Rust, "pub struct Upload", None),
    ] {
        assert_eq!(counts(language, signature), expected, "{signature}");
    }
}

/// A symbol lookup with detail (roadmap D1) counts the calls inside one
/// definition by line and digests that definition's own bytes, so both
/// rest on these two facts.
#[test]
fn a_definitions_bytes_and_the_calls_within_its_lines() {
    let source = "use std::fs;\n\npub fn upload(path: &str) -> u8 {\n    let a = open(path);\n    let b = open(path);\n    hash(a, b)\n}\n\nfn other() { open(\"x\"); }\n";
    let graph = langspan_graph::extract(Language::Rust, source.as_bytes()).unwrap();
    let upload = graph
        .symbols
        .iter()
        .find(|symbol| symbol.name == "upload")
        .unwrap();
    assert_eq!(
        &source[upload.bytes.clone()],
        "pub fn upload(path: &str) -> u8 {\n    let a = open(path);\n    let b = open(path);\n    hash(a, b)\n}"
    );
    let within: Vec<(String, u32)> = calls(Language::Rust, source.as_bytes())
        .unwrap()
        .into_iter()
        .filter(|call| (upload.line..=upload.end_line).contains(&call.line))
        .map(|call| (call.name, call.line))
        .collect();
    assert_eq!(
        within,
        [("open".into(), 4), ("open".into(), 5), ("hash".into(), 6)]
    );
}

#[test]
fn ruby_call_sites_count_arguments_and_say_when_they_cannot() {
    let source = "cart.total(1, 2)\nputs cart\nplace(a, *rest)\nf(a, k: 1, j: 2, &blk)\ncart.items\nOrders.new(x)\n";
    assert_eq!(
        found(Language::Ruby, source),
        [
            call("total", 1, Some(2), true),
            call("puts", 2, Some(1), false),
            call("place", 3, None, false),
            call("f", 4, Some(2), false),
            call("new", 6, Some(1), true),
        ]
    );
}

#[test]
fn ruby_parameter_counts() {
    let a = |signature: &str| arity(Language::Ruby, signature);
    let counts = |min, max| {
        Some(Arity {
            min,
            max,
            receiver: false,
        })
    };
    assert_eq!(a("def place(cart, coupon = nil)"), counts(1, Some(2)));
    assert_eq!(a("def self.build(cart)"), counts(1, Some(1)));
    assert_eq!(a("def audit"), counts(0, Some(0)));
    assert_eq!(a("def place cart, note"), counts(2, Some(2)));
    assert_eq!(a("def all(first, *rest, &block)"), counts(1, None));
    // Keyword parameters depend on how a call spells its hash.
    assert_eq!(a("def place(cart, retries: 3)"), None);
    // Not a method.
    assert_eq!(a("class Orders < Base"), None);
    assert_eq!(a("MAX"), None);
}

#[test]
fn php_call_sites_count_arguments_and_say_when_they_cannot() {
    let source = "<?php\n$o->total(1, 2);\nplace($a, ...$rest);\n\\Shop\\f($a);\nOrders::build(1);\nnew Thing(1, 2);\n$f(1);\n$o?->find();\n";
    assert_eq!(
        found(Language::Php, source),
        [
            call("total", 2, Some(2), true),
            call("place", 3, None, false),
            call("f", 4, Some(1), false),
            call("build", 5, Some(1), true),
            call("Thing", 6, Some(2), false),
            call("find", 8, Some(0), true),
        ]
    );
}

#[test]
fn php_parameter_counts() {
    let a = |signature: &str| arity(Language::Php, signature);
    let counts = |min, max| {
        Some(Arity {
            min,
            max,
            receiver: false,
        })
    };
    assert_eq!(
        a("function place(Cart $cart, $coupon = null)"),
        counts(1, Some(2))
    );
    assert_eq!(
        a("public static function build(Cart $cart): Order"),
        counts(1, Some(1))
    );
    assert_eq!(a("function audit()"), counts(0, Some(0)));
    assert_eq!(a("function all($first, string ...$rest)"), counts(1, None));
    assert_eq!(
        a("public function __construct(private Cart $cart, public ?int $k = null)"),
        counts(1, Some(2))
    );
    // Not a function.
    assert_eq!(a("class Orders extends Base"), None);
    assert_eq!(a("MAX"), None);
}

#[test]
fn cpp_call_sites_count_arguments_and_say_when_they_cannot() {
    let source = "int run(Orders &orders, Orders *p) {\n    orders.place(cart, 2);\n    p->audit();\n    shop::total(1, 2, 3);\n    first<int>(items);\n    forward(args...);\n    return count();\n}\n";
    for language in [Language::Cpp, Language::CppHeader] {
        assert_eq!(
            found(language, source),
            [
                call("place", 2, Some(2), true),
                call("audit", 3, Some(0), true),
                // A qualified or templated callee is named by its last part.
                call("total", 4, Some(3), false),
                call("first", 5, Some(1), false),
                // A pack expansion passes any number.
                call("forward", 6, None, false),
                call("count", 7, Some(0), false),
            ]
        );
    }
}

#[test]
fn cpp_parameter_counts() {
    let a = |signature: &str| arity(Language::Cpp, signature);
    let counts = |min, max| {
        Some(Arity {
            min,
            max,
            receiver: false,
        })
    };
    assert_eq!(a("int total(int a, int b)"), counts(2, Some(2)));
    // A default can be left out.
    assert_eq!(
        a("template <typename T> T first(const T& items, int n = 1)"),
        counts(1, Some(2))
    );
    // C++'s `()` takes none, unlike C's.
    assert_eq!(a("int count()"), counts(0, Some(0)));
    assert_eq!(arity(Language::C, "int count()"), None);
    assert_eq!(a("int log(const char *format, ...)"), counts(1, None));
    assert_eq!(
        a("template <typename... Args> void forward(int n, Args... rest)"),
        counts(1, None)
    );
    // As stored for a member and for a method defined outside its class.
    assert_eq!(
        a("virtual Order place(Cart cart) const"),
        counts(1, Some(1))
    );
    assert_eq!(a("Orders(int limit)"), counts(1, Some(1)));
    assert_eq!(
        a("Order shop::Orders::place(Cart cart, int n) const"),
        counts(2, Some(2))
    );
    // Not a function.
    assert_eq!(a("class Orders"), None);
    assert_eq!(a("namespace shop"), None);
}

#[test]
fn kotlin_call_sites_count_arguments_and_say_when_they_cannot() {
    let source = "fun run() {\n    orders.place(cart, 2)\n    a?.audit()\n    total(cart = c, coupon = null)\n    listOf(*items)\n    retry(3) { send() }\n    each { it }\n    Orders(Cart())\n}\n";
    assert_eq!(
        found(Language::Kotlin, source),
        [
            call("place", 2, Some(2), true),
            call("audit", 3, Some(0), true),
            call("total", 4, Some(2), false),
            call("listOf", 5, None, false),
            // The trailing lambda is one more argument.
            call("retry", 6, Some(2), false),
            call("send", 6, Some(0), false),
            call("each", 7, Some(1), false),
            call("Orders", 8, Some(1), false),
            call("Cart", 8, Some(0), false),
        ]
    );
    let multiline = "fun run() {\n    retry(3) {\n        send()\n    }\n}\n";
    let retry = calls(Language::Kotlin, multiline.as_bytes()).unwrap();
    // A write to the lambda's lines may change the call.
    assert_eq!(retry[0].lines, (2, 4), "{retry:?}");
}

#[test]
fn kotlin_parameter_counts() {
    let a = |signature: &str| arity(Language::Kotlin, signature);
    let counts = |min, max| {
        Some(Arity {
            min,
            max,
            receiver: false,
        })
    };
    assert_eq!(
        a("fun place(cart: Cart, coupon: String? = null): Order"),
        counts(1, Some(2))
    );
    assert_eq!(a("fun audit()"), counts(0, Some(0)));
    assert_eq!(
        a("private fun helper(x: Int = 1, vararg rest: String): Int"),
        counts(0, None)
    );
    assert_eq!(
        a("fun log(vararg lines: String, level: Int)"),
        counts(1, None)
    );
    // As stored for a method: modifiers a top-level function cannot take.
    assert_eq!(
        a("override suspend fun save(order: Order)"),
        counts(1, Some(1))
    );
    // Not a function.
    assert_eq!(a("class Orders(val cart: Cart)"), None);
    assert_eq!(a("const val LIMIT"), None);
}

#[test]
fn swift_call_sites_count_arguments_and_trailing_closures() {
    let source = "func run() {\n    orders.place(cart, 2)\n    a?.audit()\n    total(cart: c, coupon: nil)\n    retry(3) { send() }\n    apply { $0 }\n    Point(x: 1, y: 2)\n    let first = items[0]\n    load { a } onDone: { b }\n}\n";
    assert_eq!(
        found(Language::Swift, source),
        [
            call("place", 2, Some(2), true),
            call("audit", 3, Some(0), true),
            call("total", 4, Some(2), false),
            // The trailing closure is one more argument.
            call("retry", 5, Some(2), false),
            call("send", 5, Some(0), false),
            call("apply", 6, Some(1), false),
            call("Point", 7, Some(2), false),
            // `items[0]` is a subscript, not a call; each closure counts.
            call("load", 9, Some(2), false),
        ]
    );
    let multiline = "func run() {\n    retry(3) {\n        send()\n    }\n}\n";
    let retry = calls(Language::Swift, multiline.as_bytes()).unwrap();
    // A write to the closure's lines may change the call.
    assert_eq!(retry[0].lines, (2, 4), "{retry:?}");
}

#[test]
fn swift_parameter_counts() {
    let a = |signature: &str| arity(Language::Swift, signature);
    let counts = |min, max| {
        Some(Arity {
            min,
            max,
            receiver: false,
        })
    };
    assert_eq!(
        a("public func place(_ cart: Cart, by user: User = .guest) -> Order"),
        counts(1, Some(2))
    );
    assert_eq!(a("func audit()"), counts(0, Some(0)));
    assert_eq!(
        a("func log(_ lines: String..., level: Int = 0)"),
        counts(0, None)
    );
    assert_eq!(
        a("func g<T>(_ x: T, done: @escaping () -> Void = {}) throws -> T"),
        counts(1, Some(2))
    );
    // As stored for a method and an initializer.
    assert_eq!(a("override func save(_ order: Order)"), counts(1, Some(1)));
    assert_eq!(a("init?(items: [Item], limit: Int)"), counts(2, Some(2)));
    // Not a function.
    assert_eq!(a("class Basket: Base"), None);
    assert_eq!(a("let limit"), None);
}

#[test]
fn rust_assertion_operands_keep_receiver_calls_without_resolving_their_target() {
    let source = r#"
struct A;
struct B;
impl A { fn status(&self) -> bool { true } }
impl B { fn status(&self) -> bool { false } }
fn inspect(a: A, b: B) {
    assert_eq!(
        a.status(),
        b.status(),
        "ignore f.fake()"
    );
    debug_assert!(a.status());
    std::assert_ne!(b.status(), true);
    arbitrary!(a.unexpanded());
    stringify!(b.quoted());
    custom::assert_eq!(a.unexpanded(), b.quoted());
}
impl A {
    fn verify(&self) {
        assert!(self.status(), "{}", self.message_only());
        assert!(self
            .status());
        assert_eq!(self.opaque(); self.malformed());
    }
}
"#;
    assert_eq!(
        found(Language::Rust, source),
        [
            call("status", 8, Some(0), true),
            call("status", 9, Some(0), true),
            call("status", 12, Some(0), true),
            call("status", 13, Some(0), true),
            call("status", 20, Some(0), true),
            call("status", 22, Some(0), true),
        ]
    );
}
