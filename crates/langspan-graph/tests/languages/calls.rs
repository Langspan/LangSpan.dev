//! Call sites and parameter counts, for the write-time break alert
//! (ADR 0029). Both are name-level facts: nothing here resolves which
//! definition a call reaches.
use langspan_graph::{Arity, Call, Language, arity, calls, extract, extract_with_calls};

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
    let wrapped = calls(
        Language::CSharp,
        b"class A\n{\n    void F()\n    {\n        orders.Place(\n            cart,\n            coupon);\n    }\n}\n",
    )
    .unwrap();
    assert_eq!((wrapped[0].line, wrapped[0].lines), (5, (5, 7)));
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

/// Each row is a parameter count and the signature that has it. `none`: the
/// signature has no count to check a call against.
#[test]
fn parameter_counts_of_signatures_as_the_index_stores_them() {
    use Language::*;
    for (language, rows) in [
        (
            Rust,
            r"
            1 | pub fn f(a: u8)
            2 | pub fn f(a: u8, b: u8) -> bool
            1 after self | pub fn send(&self, store: &Store) -> bool
            0 | pub fn new() -> Self
            none | pub fn f(a: u8) | pub fn f(a: u8, b: u8)
            none | pub fn f(a: u8, b: u…
            none | pub struct Upload
            ",
        ),
        (
            Python,
            r"
            1 | def f(a)
            1 to 2 | def upload(path, retries=3)
            1 to 2 after self | def send(self, store, *, timeout: float = 1.0) -> bool
            1 or more | async def f(a, *rest, **options)
            2 | def f(a, /, b)
            ",
        ),
        (
            TypeScript,
            r"
            1 | export function f(a: number)
            1 to 3 | export function f(a: number, b?: string, c = 2): void
            0 or more | export function f(...rest: number[])
            2 | export const f = (a: number, b: number)
            1 | send(store: Store): boolean
            ",
        ),
        (
            Go,
            r"
            1 | func F(a int)
            2 | func F(a, b int) error
            1 or more | func (s *Store) Put(key string, values ...string)
            2 | func F(int, string)
            ",
        ),
        (
            Java,
            r"
            1 | public Order place(Cart cart)
            2 | public Order place(Cart cart, Coupon coupon)
            1 or more | public static <T> List<T> of(String name, T... items)
            1 | public Orders(Cart cart)
            2 | default void f(final int a, @Nullable String b) throws IOException
            0 | abstract int size()
            1 | void f(Orders this, int a)
            none | public Order place(Cart cart) | public Order place(Cart cart, Coupon c)
            none | public class Orders
            none | public static final int LIMIT
            ",
        ),
        (
            CSharp,
            r"
            1 | public Order Place(Cart cart)
            2 | public Order Place(Cart cart, Coupon coupon)
            1 or more | public static List<T> Of<T>(string name, int limit = 10, params T[] items) where T : class
            3 | public bool TryGet(in Key key, ref int hint, out Value value)
            1 | public Orders(Cart cart)
            1 | Order Place(Cart cart)
            1 | public async Task<Order> PlaceAsync([NotNull] Cart cart)
            1 | void IPlacer.Cancel(Order order)
            none | public static int Total(this Cart cart)
            none | public Order Place(Cart cart) | public Order Place(Cart cart, Coupon c)
            none | public class Orders
            none | public record Line(string Sku, int Quantity)
            none | public const int Limit
            none | public int Count { get; set; }
            ",
        ),
        (
            C,
            r"
            2 | struct order *place(struct cart *cart, int quantity)
            0 | static int count(void)
            1 | int (*picker(int kind))(int)
            none | int legacy()
            none | int count()
            ",
        ),
        (
            CHeader,
            r"
            1 or more | extern int log_line(const char *format, ...)
            2 | int sum(int, int *)
            none | #define CLAMP(x, lo, hi)
            none | typedef int (*order_cb)(struct order *order)
            none | int f(int a), g(int b)
            ",
        ),
        (
            Ruby,
            r"
            1 to 2 | def place(cart, coupon = nil)
            1 | def self.build(cart)
            0 | def audit
            2 | def place cart, note
            1 or more | def all(first, *rest, &block)
            none | def place(cart, retries: 3)
            none | class Orders < Base
            none | MAX
            ",
        ),
        (
            Php,
            r"
            1 to 2 | function place(Cart $cart, $coupon = null)
            1 | public static function build(Cart $cart): Order
            0 | function audit()
            1 or more | function all($first, string ...$rest)
            1 to 2 | public function __construct(private Cart $cart, public ?int $k = null)
            none | class Orders extends Base
            none | MAX
            ",
        ),
        (
            Cpp,
            r"
            2 | int total(int a, int b)
            1 to 2 | template <typename T> T first(const T& items, int n = 1)
            0 | int count()
            1 or more | int log(const char *format, ...)
            1 or more | template <typename... Args> void forward(int n, Args... rest)
            1 | virtual Order place(Cart cart) const
            1 | Orders(int limit)
            2 | Order shop::Orders::place(Cart cart, int n) const
            none | class Orders
            none | namespace shop
            ",
        ),
        (
            Kotlin,
            r"
            1 to 2 | fun place(cart: Cart, coupon: String? = null): Order
            0 | fun audit()
            0 or more | private fun helper(x: Int = 1, vararg rest: String): Int
            1 or more | fun log(vararg lines: String, level: Int)
            1 | override suspend fun save(order: Order)
            none | class Orders(val cart: Cart)
            none | const val LIMIT
            ",
        ),
        (
            Swift,
            r"
            1 to 2 | public func place(_ cart: Cart, by user: User = .guest) -> Order
            0 | func audit()
            0 or more | func log(_ lines: String..., level: Int = 0)
            1 to 2 | func g<T>(_ x: T, done: @escaping () -> Void = {}) throws -> T
            1 | override func save(_ order: Order)
            2 | init?(items: [Item], limit: Int)
            none | class Basket: Base
            none | let limit
            ",
        ),
    ] {
        for row in rows.trim().lines().map(str::trim) {
            let (expected, signature) = row.split_once(" | ").unwrap();
            let found = match arity(language, signature) {
                None => "none".to_string(),
                Some(Arity { min, max, receiver }) => {
                    let count = match max {
                        Some(max) if max == min => min.to_string(),
                        Some(max) => format!("{min} to {max}"),
                        None => format!("{min} or more"),
                    };
                    count + if receiver { " after self" } else { "" }
                }
            };
            assert_eq!(found, expected, "{language:?}: {signature}");
        }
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
fn cpp_call_sites_count_arguments_and_say_when_they_cannot() {
    let source = "int run(Orders &orders, Orders *p) {\n    orders.place(cart, 2);\n    p->audit();\n    shop::total(1, 2, 3);\n    first<int>(items);\n    forward(args...);\n    return count();\n}\n";
    for language in [Language::Cpp, Language::CppHeader] {
        assert_eq!(
            found(language, source),
            [
                call("place", 2, Some(2), true),
                call("audit", 3, Some(0), true),
                call("total", 4, Some(3), false),
                call("first", 5, Some(1), false),
                call("forward", 6, None, false),
                call("count", 7, Some(0), false),
            ]
        );
    }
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
            call("retry", 6, Some(2), false),
            call("send", 6, Some(0), false),
            call("each", 7, Some(1), false),
            call("Orders", 8, Some(1), false),
            call("Cart", 8, Some(0), false),
        ]
    );
    let multiline = "fun run() {\n    retry(3) {\n        send()\n    }\n}\n";
    let retry = calls(Language::Kotlin, multiline.as_bytes()).unwrap();
    assert_eq!(retry[0].lines, (2, 4), "{retry:?}");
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
            call("retry", 5, Some(2), false),
            call("send", 5, Some(0), false),
            call("apply", 6, Some(1), false),
            call("Point", 7, Some(2), false),
            call("load", 9, Some(2), false),
        ]
    );
    let multiline = "func run() {\n    retry(3) {\n        send()\n    }\n}\n";
    let retry = calls(Language::Swift, multiline.as_bytes()).unwrap();
    assert_eq!(retry[0].lines, (2, 4), "{retry:?}");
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

#[test]
fn one_parse_gives_the_same_structure_and_calls() {
    let rust = "use a::b;\npub fn f() { assert!(g(1)); b(2); }\nmod m { fn h() {} }\n";
    for (language, source) in [
        (Language::Rust, rust),
        (Language::Rust, "pub fn f() { g(1); }\nfn half( {{{\n"),
        (Language::Python, "import a\ndef f():\n    return a.g(1)\n"),
    ] {
        let source = source.as_bytes();
        let (graph, found) = extract_with_calls(language, source).unwrap();
        assert_eq!(graph, extract(language, source).unwrap());
        assert_eq!(found, calls(language, source).unwrap());
        assert!(!found.is_empty());
    }
}
