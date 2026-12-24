# Repeated method signatures

When a file gains a second exported method with the same name and signature, LangSpan reports an added definition. The broken revision `d25b932d` reported a signature change from one declaration to two identical declarations. The original issue used two Rust types that both defined a method named `text`. The fix was `c7d35714`. [Issue #118](https://github.com/Langspan/LangSpan.dev/issues/118)

Two properties parse Rust source and compare the extracted methods with counts derived from the input. Each generator produces one to six methods with three possible return types. The second property adds a second group of one to six methods.

- An interface changes signature when at least one signature loses an occurrence and a different signature gains one. The first property compares arbitrary pairs, including equal collections and replacements.
- Adding definitions reports each newly contributed signature once and gives the total before and after. Removing those definitions reverses the counts. Reversing the file order produces no interface change. The second property checks all three operations on each input.

On the broken parent, one method returning `i64` followed by a version with both an `i16` method and that original `i64` method shrank to a failing input. The original one-to-two identical-method case also failed. On the fixed child the same inputs passed, along with 64 generated cases per property. Only the fixed API exposes the count fields that the second property reads. [Properties](../../../tests/properties/interfaces.rs) · [Saved case](../../../proptest-regressions/properties/interfaces.txt) · [Concrete example with two impl blocks](../../../crates/langspan-graph/tests/languages/extract.rs)

On trunk, four changes to `langspan_graph::diff` each caused a property to fail. One restored the original mistake by treating every unequal collection as a signature change. The other three reversed matching, reversed duplicate suppression or emitted a change for equal collections. The generated sources are valid Rust. Removing the parser's incomplete-file flag survived those checks. The existing malformed-Java extraction test passed on the original source and failed on that same mutation at its incomplete-file assertion.

## Reproduce

From a checkout containing the properties, run the graph, stored-count, briefing and write-alert checks.

```sh
PROPTEST_RNG_SEED=118 cargo nextest run --locked \
  -p langspan --test properties --test graph --test break_alerts \
  -p langspan-core --test interface_counts -p langspan-graph --test extract \
  -E 'test(interfaces::) | test(same_named) | binary(interface_counts)' --retries 0
```

To test a historical graph, set `TREE` to a disposable checkout of the broken parent or fixed child, and use a separate build directory per revision. From the checkout containing this file, add only the test dependencies and inputs to the historical checkout.

```sh
graph="$TREE/crates/langspan-graph"
mkdir -p "$graph/tests/interfaces" "$graph/proptest-regressions/properties"
cp tests/properties/generators.rs "$graph/tests/generators.inc"
cp proptest-regressions/properties/interfaces.txt "$graph/proptest-regressions/properties/"
echo '#[allow(dead_code)] #[path="generators.inc"] mod generators; mod interfaces;' > "$graph/tests/interface_history.rs"
if git -C "$TREE" merge-base --is-ancestor c7d35714 HEAD
then
  cp tests/properties/interfaces.rs "$graph/tests/interfaces/mod.rs"
else
  sed '/^\/\/ The fixed graph exposes/,$d' tests/properties/interfaces.rs > "$graph/tests/interfaces/mod.rs"
fi
cat >> "$graph/Cargo.toml" <<'TOML'

[dev-dependencies]
proptest = { version = "=1.12.0", default-features = false, features = ["std"] }
TOML
(cd "$TREE" && PROPTEST_RNG_SEED=118 cargo test -p langspan-graph --test interface_history)
```
