//! `document.schema`: the document model's JSON Schema, read one type at a time by
//! `craft_jsonquery::Schema`.
//!
//! The schema is generated from the model's own types and their doc comments
//! (`schemars` on `vectorcraft_doc::Document` and everything it holds), so it never lags the
//! format. A whole schema of the model is far too large to hand an agent at once, so it is read a
//! question at a time: one named type (its properties, each with its type, default and
//! description, and the names of the types they refer to, to describe next), the type of the value
//! at a JSONPath into a live document (the variant of an enum chosen by the value there), or every
//! type with a line each.

use std::sync::OnceLock;

use craft_jsonquery::Schema;
use serde_json::Value;

/// The root type: where a description of the model starts.
pub const ROOT: &str = "Document";

/// The keys besides `type` the model's internally tagged enums take their tag in (a paint's
/// `kind`, a color's `model`, a live shape's `shape`).
const TAGS: [&str; 3] = ["kind", "model", "shape"];

/// The model's JSON Schema, as schemars derives it.
fn derived() -> Value {
    serde_json::to_value(schemars::schema_for!(vectorcraft_doc::Document)).unwrap_or_default()
}

/// The document model's schema, made once.
pub fn schema() -> &'static Schema {
    static SCHEMA: OnceLock<Schema> = OnceLock::new();
    SCHEMA.get_or_init(|| Schema::new(derived(), ROOT))
}

/// [`schema`] with each variant tagged in one of [`TAGS`] given a `type` property like its tag:
/// `craft_jsonquery::Schema::at` picks an enum's variant by a value's `type` only, so [`at`]
/// walks this one beside a value given `type` where it has such a tag.
fn tagged_schema() -> &'static Schema {
    static SCHEMA: OnceLock<Schema> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        fn walk(v: &mut Value) {
            match v {
                Value::Object(o) => {
                    for key in ["oneOf", "anyOf"] {
                        for branch in o.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
                            let Some(props) = branch.get_mut("properties").and_then(Value::as_object_mut) else { continue };
                            if props.contains_key("type") {
                                continue;
                            }
                            let one = |p: &Value| p.get("enum").and_then(Value::as_array).is_some_and(|e| e.len() == 1) || p.get("const").is_some();
                            if let Some(tag) = TAGS.iter().find_map(|t| props.get(*t).filter(|p| one(p)).cloned()) {
                                props.insert("type".into(), tag);
                            }
                        }
                    }
                    o.values_mut().for_each(walk);
                }
                Value::Array(a) => a.iter_mut().for_each(walk),
                _ => {}
            }
        }
        let mut root = derived();
        walk(&mut root);
        Schema::new(root, ROOT)
    })
}

/// `document.schema`'s answer to `p` (`{type?, at?, index?}`); `document` gives the document's
/// JSON, read only for `at`.
pub fn answer(p: &Value, document: impl FnOnce() -> Result<Value, String>) -> Result<Value, String> {
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    match p.get("at").and_then(Value::as_str) {
        Some(path) if !given("type") && p.get("index").and_then(Value::as_bool) != Some(true) => at(&document()?, path),
        _ => schema().answer(p, document),
    }
}

/// The type of the value at `path` (its first match) in `document`: [`Schema::at`], with each
/// object on the way to it that is tagged in one of [`TAGS`] taken as the variant its tag names.
pub fn at(document: &Value, path: &str) -> Result<Value, String> {
    let opts = craft_jsonquery::QueryOpts {
        limit: Some(1),
        depth: Some(0),
        ..craft_jsonquery::QueryOpts::new(super::query::MAX_BYTES, craft_jsonquery::Layout::Compact)
    };
    let found = craft_jsonquery::query::run(document, path, opts)?;
    let first = &found["matches"][0];
    let (Some(pointer), Some(normalized)) = (first["pointer"].as_str(), first["path"].as_str()) else {
        return schema().at(document, path);
    };
    let mut tagged = document.clone();
    let mut here = Some(&mut tagged);
    let mut tokens = pointer.split('/').skip(1).map(|t| t.replace("~1", "/").replace("~0", "~"));
    while let Some(v) = here {
        if let Value::Object(o) = &mut *v
            && !o.contains_key("type")
            && let Some(tag) = TAGS.iter().find_map(|t| o.get(*t).and_then(Value::as_str))
        {
            o.insert("type".into(), Value::String(tag.to_string()));
        }
        let Some(token) = tokens.next() else { break };
        here = match v {
            Value::Object(o) => o.get_mut(&token),
            Value::Array(a) => token.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
            _ => None,
        };
    }
    // The synthetic tag can change a filter's answer. Resolve the variant at the
    // original first match and keep the original count.
    let mut out = tagged_schema().at(&tagged, normalized)?;
    out["matches"] = found["total"].clone();
    Ok(out)
}

/// Whether `pointer` names no field of the model, in `document`, the model's JSON as it
/// serializes: a pointer that value does not hold is either a field the model leaves out at its
/// default (`is_default`, `Option::is_none`) or no field at all. The type its parent has there
/// tells them apart (as [`at`] reads it), over a skeleton of the document (the tags and keys on
/// the way) so the whole document is not copied; nothing is known below a parent the document
/// leaves out whole, which holds only defaults, and a pointer the document does hold is a field.
pub fn unknown_field(document: &Value, pointer: &str) -> bool {
    let mut here = document;
    // The containers on the way and the keys leading from each to the next.
    let mut chain: Vec<&Value> = vec![];
    let mut keys: Vec<String> = vec![];
    for token in pointer.split('/').skip(1) {
        let key = token.replace("~1", "/").replace("~0", "~");
        let next = match here {
            Value::Object(o) => o.get(&key),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        };
        let Some(next) = next else {
            match here {
                Value::Object(_) => {}
                // An item past the end of an array is no unknown field: the read-back check says
                // what is wrong with the document.
                Value::Array(_) => return false,
                _ => return true,
            }
            chain.push(here);
            return unknown_below(&chain, &keys, &key);
        };
        chain.push(here);
        keys.push(key);
        here = next;
    }
    false
}

/// Only tuples give different types to different array positions. Beyond the
/// last tuple slot the same position serves every list item, so checking a
/// batch of omitted defaults doesn't build a growing array for each one.
fn schema_index(key: &str) -> usize {
    fn longest(v: &Value) -> usize {
        match v {
            Value::Object(o) => o
                .iter()
                .map(|(k, v)| {
                    let slots = if matches!(k.as_str(), "items" | "prefixItems") { v.as_array().map_or(0, Vec::len) } else { 0 };
                    slots.max(longest(v))
                })
                .max()
                .unwrap_or(0),
            Value::Array(a) => a.iter().map(longest).max().unwrap_or(0),
            _ => 0,
        }
    }
    static SLOTS: OnceLock<usize> = OnceLock::new();
    let slots = SLOTS.get_or_init(|| schema().types().values().map(longest).max().unwrap_or(0));
    key.parse::<usize>().unwrap_or(0).min(*slots)
}

/// A document of the tags and keys on the way down `chain` (the containers, each leading by the
/// next of `keys`) ending in `leaf`, with the JSONPath of `leaf`: what [`at`] needs of a document
/// to name a type, without copying the whole one.
fn skeleton(chain: &[&Value], keys: &[String], leaf: Value) -> (Value, String) {
    let mut skeleton = leaf;
    let mut path = String::from("$");
    for (i, k) in keys.iter().enumerate() {
        match chain[i] {
            Value::Array(_) => path.push_str(&format!("[{}]", schema_index(k))),
            _ => path.push_str(&format!("['{}']", k.replace('\\', "\\\\").replace('\'', "\\'"))),
        }
    }
    for (i, k) in keys.iter().enumerate().rev() {
        skeleton = match chain[i] {
            Value::Array(_) => {
                let mut items = vec![Value::Null; schema_index(k)];
                items.push(skeleton);
                Value::Array(items)
            }
            v => {
                let mut o = tags_of(v);
                o.insert(k.clone(), skeleton);
                Value::Object(o)
            }
        };
    }
    (skeleton, path)
}

/// The tags of an object (what picks its variant), as an object of their own.
fn tags_of(v: &Value) -> serde_json::Map<String, Value> {
    let own = v.as_object().into_iter().flatten();
    own.filter(|(k, v)| (*k == "type" || TAGS.contains(&k.as_str())) && v.is_string()).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// [`unknown_field`] for `key` in the last of `chain` (an object), reached by `keys`.
fn unknown_below(chain: &[&Value], keys: &[String], key: &str) -> bool {
    let (sk, path) = skeleton(chain, keys, Value::Object(tags_of(chain[chain.len() - 1])));
    // A type with no properties listed (a map of anything, or a type the schema cannot name) has
    // no field to be missing from: the key is the map's.
    at(&sk, &path).ok().and_then(|t| t["properties"].as_array().cloned()).is_some_and(|props| !props.iter().any(|p| p["name"] == key))
}

/// The first pointer under `pointer` (absent from `document`, whose parent is there) where the
/// `value` written holds a key no field of the model has, `None` when each is a field (or the
/// type cannot be named). For a value written at a field's default, which the model serializes
/// without it, so that [`unknown_field`] sees only the field itself.
pub fn unknown_key_within(document: &Value, pointer: &str, value: &Value) -> Option<String> {
    let mut here = document;
    let mut chain: Vec<&Value> = vec![];
    let mut keys: Vec<String> = vec![];
    let mut tokens = pointer.split('/').skip(1).map(|t| t.replace("~1", "/").replace("~0", "~")).peekable();
    let last = loop {
        let key = tokens.next()?;
        if tokens.peek().is_none() {
            break key;
        }
        let next = match here {
            Value::Object(o) => o.get(&key),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        }?;
        chain.push(here);
        keys.push(key);
        here = next;
    };
    if !here.is_object() {
        return None;
    }
    chain.push(here);
    let mut leaf = tags_of(here);
    leaf.insert(last.clone(), value.clone());
    let (sk, path) = skeleton(&chain, &keys, Value::Object(leaf));
    let own = format!("{path}['{}']", last.replace('\\', "\\\\").replace('\'', "\\'"));
    descend(&sk, &own, pointer, value)
}

fn descend(sk: &Value, path: &str, pointer: &str, value: &Value) -> Option<String> {
    match value {
        Value::Object(o) => {
            let found = at(sk, path).ok();
            let props = found.as_ref().and_then(|t| t["properties"].as_array().cloned());
            // The key an enum is tagged in is the variant's own, not a property the schema lists.
            let tagged = found.as_ref().is_some_and(|t| t.get("tag").is_some());
            for (k, v) in o {
                let here = format!("{pointer}/{}", k.replace('~', "~0").replace('/', "~1"));
                let is_tag = tagged && (k == "type" || TAGS.contains(&k.as_str()));
                if !is_tag && props.as_ref().is_some_and(|props| !props.iter().any(|p| p["name"] == k.as_str())) {
                    return Some(here);
                }
                if matches!(v, Value::Object(_) | Value::Array(_))
                    && let Some(bad) = descend(sk, &format!("{path}['{}']", k.replace('\\', "\\\\").replace('\'', "\\'")), &here, v)
                {
                    return Some(bad);
                }
            }
            None
        }
        Value::Array(a) => a.iter().enumerate().find_map(|(i, v)| descend(sk, &format!("{path}[{i}]"), &format!("{pointer}/{i}"), v)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{ROOT, schema, unknown_field, unknown_key_within};

    fn property<'a>(rendered: &'a Value, name: &str) -> &'a Value {
        rendered["properties"].as_array().unwrap().iter().find(|p| p["name"] == name).unwrap_or_else(|| panic!("{name} in {rendered}"))
    }

    #[test]
    fn the_root_describes_the_document_and_names_the_types_to_read_next() {
        let root = schema().describe(ROOT).unwrap();
        assert_eq!(root["type"], ROOT);
        assert_eq!(property(&root, "artboards")["type"], "array of Artboard");
        assert_eq!(property(&root, "layers")["type"], "array of Node");
        assert_eq!(property(&root, "images")["type"], "map of ImageBlob");
        let types: Vec<&str> = root["types"].as_array().unwrap().iter().map(|t| t.as_str().unwrap()).collect();
        assert!(types.contains(&"Artboard") && types.contains(&"Node") && types.contains(&"Swatch"), "{types:?}");
        let artboard = schema().describe("Artboard").unwrap();
        assert!(property(&artboard, "rect")["description"].as_str().unwrap().contains("points"), "{artboard}");
        assert_eq!(property(&artboard, "rect")["type"], "Rect");
    }

    #[test]
    fn an_unknown_type_is_refused_with_the_nearest_names() {
        let err = schema().describe("artboard").unwrap_err();
        assert!(err.contains("Artboard"), "{err}");
        assert!(schema().describe("Nonesuch").unwrap_err().contains("index: true"));
    }

    #[test]
    fn the_index_lists_every_type_once_with_a_line_each() {
        let index = schema().index();
        let names: Vec<&str> = index["types"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&ROOT) && names.contains(&"Appearance"));
        assert_eq!(names.len(), schema().types().len());
        let doc = index["types"].as_array().unwrap().iter().find(|t| t["name"] == "Node").unwrap();
        assert!(!doc["description"].as_str().unwrap().contains('\n'));
    }

    #[test]
    fn every_reference_in_the_schema_resolves() {
        fn walk(v: &Value, missing: &mut Vec<String>) {
            match v {
                Value::Object(o) => {
                    if let Some(r) = o.get("$ref").and_then(Value::as_str)
                        && r.strip_prefix("#/definitions/").is_none_or(|name| !schema().types().contains_key(name))
                    {
                        missing.push(r.into());
                    }
                    o.values().for_each(|v| walk(v, missing));
                }
                Value::Array(a) => a.iter().for_each(|v| walk(v, missing)),
                _ => {}
            }
        }
        let mut missing = vec![];
        schema().types().values().for_each(|v| walk(v, &mut missing));
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn the_type_at_a_path_follows_the_value_into_an_enum_variant() {
        let doc = serde_json::to_value(vectorcraft_doc::Document::new(100.0, 100.0)).unwrap();
        let kind = schema().at(&doc, "$.layers[0].kind").unwrap();
        assert_eq!(kind["path"], "$['layers'][0]['kind']");
        assert_eq!(kind["valueType"], "object");
        assert_eq!(property(&kind, "children")["type"], "array of Node", "{kind}");
        assert_eq!(kind["tag"], "layer");
        assert!(kind["properties"].as_array().unwrap().iter().all(|p| p["name"] != "type"), "{kind}");
        assert!(property(&kind, "clip")["description"].as_str().is_some_and(|d| d.contains("clip")), "{kind}");
        let rect = schema().at(&doc, "$.artboards[0].rect").unwrap();
        assert_eq!(rect["type"], "Rect");
        assert_eq!(schema().at(&doc, "$.artboards[*].name").unwrap()["matches"], 1);
        assert!(schema().at(&doc, "$.artboards[9]").unwrap_err().contains("nothing"));
        assert!(schema().at(&doc, "$.artboards[0].nonesuch").unwrap_err().contains("nothing"));
        assert!(schema().at(&doc, "layers[").unwrap_err().contains("RFC 9535"));
    }

    #[test]
    fn checking_defaults_late_in_a_list_does_not_allocate_space_for_each_sibling() {
        let mut doc = serde_json::to_value(vectorcraft_doc::Document::new(100.0, 100.0)).unwrap();
        let count = 4096;
        doc["layers"] = Value::Array(vec![doc["layers"][0].clone(); count]);
        let size = |i: usize| {
            let keys = ["layers".to_string(), i.to_string()];
            let leaf = Value::Object(super::tags_of(&doc["layers"][i]));
            let (sk, path) = super::skeleton(&[&doc, &doc["layers"]], &keys, leaf);
            let ty = super::at(&sk, &path).unwrap();
            assert_eq!(ty["type"], "Node");
            sk["layers"].as_array().unwrap().len()
        };
        assert_eq!(size(count - 1), size(count / 2));
        assert!(unknown_field(&doc, "/layers/4095/nonesuch"));
        assert!(!unknown_field(&doc, "/layers/4095/locked"));
    }

    #[test]
    fn an_item_past_the_end_of_an_array_is_no_unknown_field() {
        let doc = serde_json::to_value(vectorcraft_doc::Document::new(100.0, 100.0)).unwrap();
        assert!(!unknown_field(&doc, "/artboards/9"), "left to the read-back check");
        assert!(!unknown_field(&doc, "/artboards/9/name"));
        assert!(unknown_field(&doc, "/nonesuch"));
        assert!(unknown_field(&doc, "/artboards/0/nonesuch"));
        assert!(!unknown_field(&doc, "/artboards/0/locked"), "a field left out at its default");
    }

    #[test]
    fn the_tag_of_a_variant_written_under_a_field_left_out_at_its_default_is_not_unknown() {
        let doc = serde_json::to_value(vectorcraft_doc::Document::new(100.0, 100.0)).unwrap();
        let at = "/layers/0/appearance";
        assert!(doc.pointer(at).is_none(), "the layer's appearance is left out at its default: {doc}");
        let item = |extra: &str| serde_json::json!({"items": [{"kind": "fill", extra: 1}]});
        assert_eq!(unknown_key_within(&doc, at, &item("opacity")), None);
        assert_eq!(unknown_key_within(&doc, at, &item("nonesuch")).as_deref(), Some("/layers/0/appearance/items/0/nonesuch"));
    }
}
