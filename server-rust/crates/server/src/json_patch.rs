//! RFC 6902 patches: between two JSON documents, the way fast-json-patch's `compare` builds them (what the
//! TypeScript back sends: removals walk the old keys backwards so array indexes stay valid, additions follow),
//! and applied to a document (map-storage's `PATCH` of a WAM file).

use serde_json::{Value, json};

pub fn diff(before: &Value, after: &Value) -> Vec<Value> {
    let mut ops = Vec::new();
    generate(before, after, &mut String::new(), &mut ops);
    ops
}

fn entries(v: &Value) -> Vec<(String, &Value)> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Vec::new(),
    }
}

fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    }
}

fn is_container(v: &Value) -> bool {
    v.is_object() || v.is_array()
}

fn generate(old: &Value, new: &Value, path: &mut String, ops: &mut Vec<Value>) {
    let old_entries = entries(old);
    let mut deleted = false;
    for (key, old_value) in old_entries.iter().rev() {
        let len = path.len();
        path.push('/');
        path.push_str(&key.replace('~', "~0").replace('/', "~1"));
        match get(new, key) {
            Some(new_value)
                if is_container(old_value)
                    && is_container(new_value)
                    && old_value.is_array() == new_value.is_array() =>
            {
                generate(old_value, new_value, path, ops);
            }
            Some(new_value) if !wa_core::json::equal(old_value, new_value) => {
                ops.push(json!({"op": "replace", "path": path.as_str(), "value": new_value}));
            }
            Some(_) => {}
            None => {
                ops.push(json!({"op": "remove", "path": path.as_str()}));
                deleted = true;
            }
        }
        path.truncate(len);
    }
    let new_entries = entries(new);
    if !deleted && new_entries.len() == old_entries.len() {
        return;
    }
    for (key, new_value) in new_entries {
        if get(old, &key).is_none() {
            let escaped = key.replace('~', "~0").replace('/', "~1");
            ops.push(json!({"op": "add", "path": format!("{path}/{escaped}"), "value": new_value}));
        }
    }
}

fn pointer<'a>(op: &'a Value, field: &str) -> Result<&'a str, String> {
    let path = op[field].as_str().ok_or_else(|| format!("Operation without a {field}"))?;
    if (!path.is_empty() && !path.starts_with('/'))
        || path.split('~').skip(1).any(|suffix| !suffix.starts_with(['0', '1']))
    {
        return Err(format!("Invalid JSON pointer {path:?}"));
    }
    Ok(path)
}

fn unescape(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

/// The parent of `path` and the last token, unescaped.
fn split(path: &str) -> Result<(&str, String), String> {
    let (parent, last) = path.rsplit_once('/').ok_or_else(|| format!("Invalid path {path:?}"))?;
    Ok((parent, unescape(last)))
}

fn index(token: &str, len: usize, insert: bool) -> Result<usize, String> {
    let i = if insert && token == "-" {
        len
    } else if token.starts_with('+') || (token.starts_with('0') && token.len() > 1) {
        return Err(format!("Invalid array index {token:?}"));
    } else {
        token.parse().map_err(|_| format!("Invalid array index {token:?}"))?
    };
    if i > len || (!insert && i == len) {
        return Err(format!("Array index {i} out of bounds"));
    }
    Ok(i)
}

fn remove(doc: &mut Value, path: &str) -> Result<Value, String> {
    if path.is_empty() {
        return Ok(doc.take());
    }
    let (parent, last) = split(path)?;
    match doc.pointer_mut(parent) {
        Some(Value::Object(m)) => m.shift_remove(&last).ok_or_else(|| format!("No value at {path}")),
        Some(Value::Array(a)) => {
            let i = index(&last, a.len(), false)?;
            Ok(a.remove(i))
        }
        _ => Err(format!("No container at {parent:?}")),
    }
}

fn add(doc: &mut Value, path: &str, value: Value) -> Result<(), String> {
    if path.is_empty() {
        *doc = value;
        return Ok(());
    }
    let (parent, last) = split(path)?;
    match doc.pointer_mut(parent) {
        Some(Value::Object(m)) => {
            m.insert(last, value);
            Ok(())
        }
        Some(Value::Array(a)) => {
            let i = index(&last, a.len(), true)?;
            a.insert(i, value);
            Ok(())
        }
        _ => Err(format!("No container at {parent:?}")),
    }
}

/// serde_json refuses to read a deeper document back.
const MAX_DEPTH: usize = 127;
/// What the copies and moves of one patch may duplicate or walk through. A few operations can otherwise build a
/// document far larger than the request.
const MAX_COPIED_BYTES: usize = 64 * 1024 * 1024;

/// Takes the approximate memory of `value` from `budget`, and refuses a value nested deeper than `depth`.
fn charge(value: &Value, depth: usize, budget: &mut usize) -> Result<(), String> {
    fn take(budget: &mut usize, bytes: usize) -> Result<(), String> {
        *budget = budget.checked_sub(bytes).ok_or("The patch copies or moves too much data")?;
        Ok(())
    }
    let nested = || depth.checked_sub(1).ok_or("The patch nests values too deeply");
    match value {
        Value::Array(items) => {
            take(budget, size_of::<Value>())?;
            let depth = nested()?;
            items.iter().try_for_each(|item| charge(item, depth, budget))
        }
        Value::Object(fields) => {
            take(budget, size_of::<Value>())?;
            let depth = nested()?;
            fields.iter().try_for_each(|(key, item)| {
                take(budget, size_of::<(usize, String)>() + key.len())?;
                charge(item, depth, budget)
            })
        }
        Value::String(text) => take(budget, size_of::<Value>() + text.len()),
        _ => take(budget, size_of::<Value>()),
    }
}

fn depth_left(path: &str) -> usize {
    MAX_DEPTH.saturating_sub(path.matches('/').count())
}

/// Applies the operations in order: add, remove, replace, move, copy, test.
pub fn apply(doc: &mut Value, ops: &[Value]) -> Result<(), String> {
    let mut copied_bytes = MAX_COPIED_BYTES;
    for op in ops {
        let path = pointer(op, "path")?;
        let value = || {
            let value = op.get("value").ok_or("Operation without a value")?;
            // The request already bounds the size of the values it carries.
            let mut unlimited = usize::MAX;
            charge(value, depth_left(path), &mut unlimited)?;
            Ok::<_, String>(value.clone())
        };
        match op["op"].as_str() {
            Some("add") => add(doc, path, value()?)?,
            Some("remove") => {
                remove(doc, path)?;
            }
            Some("replace") => {
                let target = doc.pointer_mut(path).ok_or_else(|| format!("No value at {path}"))?;
                *target = value()?;
            }
            Some("move") => {
                let from = pointer(op, "from")?;
                // Removing an array element first would make its sibling occupy the source path.
                if path.strip_prefix(from).is_some_and(|suffix| suffix.starts_with('/')) {
                    return Err(format!("Cannot move {from:?} into its own descendant"));
                }
                if from == path && doc.pointer(from).is_some() {
                    continue;
                }
                let moved = remove(doc, from)?;
                charge(&moved, depth_left(path), &mut copied_bytes)?;
                add(doc, path, moved)?;
            }
            Some("copy") => {
                let from = pointer(op, "from")?;
                let source = doc.pointer(from).ok_or_else(|| format!("No value at {from}"))?;
                charge(source, depth_left(path), &mut copied_bytes)?;
                let copied = source.clone();
                add(doc, path, copied)?;
            }
            Some("test") => {
                let expected = op.get("value").ok_or("Operation without a value")?;
                if !doc.pointer(path).is_some_and(|actual| wa_core::json::equal(actual, expected)) {
                    return Err(format!("Test failed at {path}"));
                }
            }
            other => return Err(format!("Unknown operation {other:?}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_an_entity_preserves_the_remaining_moderator_order() {
        let mut doc = json!({"entities":{"drop":{}, "z":{}, "a":{}}});
        apply(&mut doc, &[json!({"op":"remove","path":"/entities/drop"})]).unwrap();
        assert_eq!(doc["entities"].as_object().unwrap().keys().collect::<Vec<_>>(), ["z", "a"]);
    }

    #[test]
    fn a_diff_takes_the_old_document_to_the_new_one() {
        let cases = [
            (json!({"a": [1, 2, 3], "b": {"x": 1}}), json!({"a": [2, 3], "b": {"y": "z"}})),
            (json!({"a": []}), json!({"a": [{"k": 1}, {"k": 2}]})),
            (json!({"polls": {"a/b~c": {"v": {}}}}), json!({"polls": {"a/b~c": {"v": {"u": 1}}}})),
            (json!({"r": {"recorder": null}}), json!({"r": {"recorder": "x"}})),
            (json!({"k": "bubble", "q": {"1": 1}}), json!({"q": {}})),
        ];
        for (a, b) in cases {
            let ops = diff(&a, &b);
            let mut doc = a.clone();
            apply(&mut doc, &ops).unwrap();
            assert_eq!(doc, b, "{ops:?}");
        }
    }

    #[test]
    fn moves_compare_pointer_segments_and_preserve_order_on_a_no_op() {
        let mut doc = json!({"a":1,"ab":{},"01":2,"+1":3,"~/":4});
        let original = doc.to_string();
        let moving = |from: &str, path: &str| json!({"op":"move","from":from,"path":path});
        apply(&mut doc, &[moving("/a", "/a")]).unwrap();
        assert_eq!(doc.to_string(), original);
        for invalid in [moving("/missing", "/missing"), moving("", "/a"), moving("/~0~1", "/~0~1/child")] {
            assert!(apply(&mut doc, &[invalid]).is_err());
            assert_eq!(doc.to_string(), original);
        }
        apply(&mut doc, &[moving("/a", "/ab/a"), moving("/01", "/+1"), moving("/~0~1", "/ab/")]).unwrap();
        assert_eq!(doc, json!({"ab":{"a":1,"":4},"+1":2}));
    }

    #[test]
    fn state_diffs_skip_equivalent_numbers_but_keep_exact_integer_changes() {
        let before = json!({"points":[1, -0.0], "id":9_007_199_254_740_993_u64});
        let after = json!({"points":[1.0, 0], "id":9_007_199_254_740_992.0});
        assert_eq!(diff(&before, &after), vec![json!({"op":"replace","path":"/id","value":after["id"]})]);
    }

    #[test]
    fn test_compares_nested_numbers_by_value() {
        let mut doc = json!({"vendor":{"a":[1,-2,0]}});
        let test = |value: Value| json!({"op":"test","path":"/vendor","value":value});
        apply(&mut doc, &[test(json!({"a":[1.0,-2.0,-0.0]}))]).unwrap();
        for other in [json!({"a":[1,-2,0.1]}), json!({"a":[1,-2]}), json!({"b":[1,-2,0]}), json!({"a":[true,-2,0]})] {
            assert!(apply(&mut doc, &[test(other)]).is_err());
        }
        let mut large = json!(9_007_199_254_740_993_u64);
        assert!(apply(&mut large, &[json!({"op":"test","path":"","value":9_007_199_254_740_992.0})]).is_err());
    }

    #[test]
    fn root_can_be_removed_and_replaced_in_a_single_patch() {
        let mut doc = json!({"mapUrl":"old"});
        let ops = [
            json!({"op":"remove","path":""}),
            json!({"op":"test","path":"","value":null}),
            json!({"op":"add","path":"","value":{"mapUrl":"new"}}),
        ];
        apply(&mut doc, &ops).unwrap();
        assert_eq!(doc, json!({"mapUrl":"new"}));
    }

    #[test]
    fn a_patch_applies_in_order() {
        let mut doc = json!({"mapUrl": "a", "areas": [{"id": "x"}], "m": {}});
        let ops = [
            json!({"op": "replace", "path": "/mapUrl", "value": "b"}),
            json!({"op": "add", "path": "/areas/-", "value": {"id": "y"}}),
            json!({"op": "remove", "path": "/areas/0"}),
            json!({"op": "copy", "from": "/mapUrl", "path": "/m/a~1b"}),
            json!({"op": "test", "path": "/m/a~1b", "value": "b"}),
        ];
        apply(&mut doc, &ops).unwrap();
        assert_eq!(doc, json!({"mapUrl": "b", "areas": [{"id": "y"}], "m": {"a/b": "b"}}));
        assert!(apply(&mut doc, &[json!({"op": "remove", "path": "/nope"})]).is_err());
        assert!(apply(&mut doc, &[json!({"op": "test", "path": "/mapUrl", "value": "c"})]).is_err());
        // The diff and the patch agree.
        let (a, b) = (json!({"x": [1, 2, 3], "y": {"z": 1}}), json!({"x": [3], "w": true}));
        let mut c = a.clone();
        apply(&mut c, &diff(&a, &b)).unwrap();
        assert_eq!(c, b);
    }

    #[test]
    fn repeated_copies_cannot_multiply_the_document() {
        let mut doc = json!({"vendor":{"a":"x"}});
        let ops: Vec<_> =
            (0..21).map(|i| json!({"op":"copy","from":"/vendor","path":format!("/vendor/k{i}")})).collect();
        apply(&mut doc, &ops[..5]).unwrap();
        assert_eq!(doc["vendor"].as_object().unwrap().len(), 6);
        assert!(apply(&mut doc, &ops[5..]).is_err());
    }

    #[test]
    fn operations_cannot_nest_deeper_than_a_stored_file_may() {
        let nest = |times: usize| {
            let round = [
                json!({"op":"add","path":"/next","value":{}}),
                json!({"op":"move","from":"/tree","path":"/next/tree"}),
                json!({"op":"move","from":"/next","path":"/tree"}),
            ];
            (0..times).flat_map(|_| round.clone()).collect::<Vec<_>>()
        };
        let mut doc = json!({"tree":{}});
        apply(&mut doc, &nest(50)).unwrap();
        assert!(apply(&mut doc, &nest(100)).is_err());
        let mut doc = json!({"tree":{}});
        let copies: Vec<_> = (0..200).map(|_| json!({"op":"copy","from":"/tree","path":"/tree/x"})).collect();
        assert!(apply(&mut doc, &copies).is_err());
        let mut doc = json!({"tree":{}});
        let adds: Vec<_> = (1..200)
            .map(|depth| json!({"op":"add","path":format!("/tree{}", "/x".repeat(depth)),"value":{}}))
            .collect();
        assert!(apply(&mut doc, &adds).is_err());
    }

    #[test]
    fn like_fast_json_patch() {
        // compare({hands: [a, b, c]}, {hands: [b, c]}): shift by replacing, then drop the last index.
        let ops = diff(&json!({"h": ["a", "b", "c"]}), &json!({"h": ["b", "c"]}));
        assert_eq!(
            ops,
            vec![
                json!({"op": "remove", "path": "/h/2"}),
                json!({"op": "replace", "path": "/h/1", "value": "c"}),
                json!({"op": "replace", "path": "/h/0", "value": "b"}),
            ]
        );
        assert_eq!(diff(&json!({"a": 1}), &json!({"a": 1})), Vec::<Value>::new());
        assert_eq!(
            diff(&json!({}), &json!({"kind": "area"})),
            vec![json!({"op": "add", "path": "/kind", "value": "area"})]
        );
    }
}
