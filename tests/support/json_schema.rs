//! The subset of JSON Schema (draft 2020-12) that the protocol schemas in
//! `docs/protocol/schema/` use, checked without a dependency. A keyword
//! outside the subset fails the check, so a schema cannot state a rule that
//! nothing checks.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// Keywords that describe and never constrain.
const ANNOTATIONS: &[&str] = &[
    "$schema",
    "$id",
    "$comment",
    "$defs",
    "title",
    "description",
];

/// The schemas of one directory, which refer to each other by file name.
pub struct Schemas {
    dir: PathBuf,
}

impl Schemas {
    pub fn at(dir: &Path) -> Self {
        Self { dir: dir.into() }
    }

    /// Whether `value` meets the schema at `reference` (`FILE#/$defs/NAME`,
    /// or `FILE` for the whole file). Err names where it fails and why.
    pub fn check(&self, reference: &str, value: &Value) -> Result<(), String> {
        let (file, pointer) = reference.split_once('#').unwrap_or((reference, ""));
        let schema = self.resolve(file, pointer)?;
        self.meets(file, &schema, value, "$")
    }

    fn resolve(&self, file: &str, pointer: &str) -> Result<Value, String> {
        let text = std::fs::read_to_string(self.dir.join(file))
            .map_err(|error| format!("schema {file}: {error}"))?;
        let root: Value =
            serde_json::from_str(&text).map_err(|error| format!("schema {file}: {error}"))?;
        root.pointer(pointer)
            .cloned()
            .ok_or_else(|| format!("schema {file} has nothing at #{pointer}"))
    }

    fn meets(&self, file: &str, schema: &Value, value: &Value, at: &str) -> Result<(), String> {
        let rules = match schema {
            Value::Bool(true) => return Ok(()),
            Value::Bool(false) => return Err(format!("{at}: not allowed here")),
            Value::Object(rules) => rules,
            _ => return Err(format!("{file}: a schema at {at} is not an object")),
        };
        for (keyword, rule) in rules {
            if ANNOTATIONS.contains(&keyword.as_str()) {
                continue;
            }
            self.keyword(file, rules, keyword, rule, value, at)?;
        }
        Ok(())
    }

    fn keyword(
        &self,
        file: &str,
        rules: &Map<String, Value>,
        keyword: &str,
        rule: &Value,
        value: &Value,
        at: &str,
    ) -> Result<(), String> {
        let fail = |why: String| Err(format!("{at}: {why}"));
        match keyword {
            "$ref" => {
                let reference = rule.as_str().unwrap_or_default();
                let (target, pointer) = reference.split_once('#').unwrap_or((reference, ""));
                let target = if target.is_empty() { file } else { target };
                let schema = self.resolve(target, pointer)?;
                self.meets(target, &schema, value, at)
            }
            "type" => {
                let names: Vec<&str> = match rule {
                    Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
                    name => name.as_str().into_iter().collect(),
                };
                if names.iter().any(|name| is_type(name, value)) {
                    Ok(())
                } else {
                    fail(format!("expected {names:?}, found {value}"))
                }
            }
            "const" if rule != value => fail(format!("expected {rule}, found {value}")),
            "enum" if !rule.as_array().is_some_and(|all| all.contains(value)) => {
                fail(format!("{value} is not one of {rule}"))
            }
            "const" | "enum" => Ok(()),
            "oneOf" => {
                let branches = rule.as_array().map(Vec::as_slice).unwrap_or_default();
                let whys: Vec<String> = branches
                    .iter()
                    .filter_map(|branch| self.meets(file, branch, value, at).err())
                    .collect();
                match branches.len() - whys.len() {
                    1 => Ok(()),
                    0 => fail(format!("matches no branch of oneOf: {}", whys.join("; "))),
                    matched => fail(format!("matches {matched} branches of oneOf, not one")),
                }
            }
            "not" if self.meets(file, rule, value, at).is_ok() => {
                fail(format!("{value} matches the schema `not` excludes"))
            }
            "not" => Ok(()),
            "properties" | "required" | "additionalProperties" => {
                let Some(fields) = value.as_object() else {
                    return Ok(());
                };
                self.object(file, rules, keyword, rule, fields, at)
            }
            "items" => match value.as_array() {
                Some(items) => items.iter().enumerate().try_for_each(|(index, item)| {
                    self.meets(file, rule, item, &format!("{at}[{index}]"))
                }),
                None => Ok(()),
            },
            "minimum" | "maximum" | "minLength" | "maxLength" | "minItems" | "maxItems" => {
                bound(keyword, rule, value).map_or(Ok(()), fail)
            }
            unknown => Err(format!(
                "{file}: keyword {unknown} at {at} is outside the checked subset; use one tests/support/json_schema.rs checks"
            )),
        }
    }

    fn object(
        &self,
        file: &str,
        rules: &Map<String, Value>,
        keyword: &str,
        rule: &Value,
        fields: &Map<String, Value>,
        at: &str,
    ) -> Result<(), String> {
        let declared = rules.get("properties").and_then(Value::as_object);
        match keyword {
            "properties" => declared
                .into_iter()
                .flatten()
                .try_for_each(|(name, schema)| match fields.get(name) {
                    Some(field) => self.meets(file, schema, field, &format!("{at}.{name}")),
                    None => Ok(()),
                }),
            "required" => rule
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find(|name| !fields.contains_key(*name))
                .map_or(Ok(()), |name| Err(format!("{at}: missing required {name}"))),
            _ => fields
                .iter()
                .filter(|(name, _)| !declared.is_some_and(|known| known.contains_key(*name)))
                .try_for_each(|(name, field)| {
                    self.meets(file, rule, field, &format!("{at}.{name}"))
                }),
        }
    }
}

fn is_type(name: &str, value: &Value) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "integer" => value.is_u64() || value.is_i64(),
        "number" => value.is_number(),
        _ => false,
    }
}

/// Why `value` breaks the bound `keyword` sets to `rule`, if it does.
fn bound(keyword: &str, rule: &Value, value: &Value) -> Option<String> {
    // Compared as f64, so a negative or fractional number meets the bound
    // too. Every limit and size here is far below 2^53, where f64 is exact.
    let limit = rule.as_f64()?;
    let (size, what) = match (keyword, value) {
        ("minimum" | "maximum", Value::Number(number)) => (number.as_f64()?, "value"),
        ("minLength" | "maxLength", Value::String(text)) => (text.chars().count() as f64, "length"),
        ("minItems" | "maxItems", Value::Array(items)) => (items.len() as f64, "item count"),
        _ => return None,
    };
    let below = keyword.starts_with("min");
    let broken = if below { size < limit } else { size > limit };
    broken.then(|| {
        format!(
            "{what} {size} is {} {limit}",
            if below { "below" } else { "above" }
        )
    })
}
