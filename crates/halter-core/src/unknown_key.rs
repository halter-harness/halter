//! Finds the keys in a piece of JSON that Halter's own types dropped when they read it.

use serde_json::Value;

/// The path of the first key in `given` that `known` does not have, such as `blocks[0].extra`.
///
/// `known` is the same data written back from Halter's types, so a key missing from it is one
/// those types have no place for. Arrays are compared item by item.
pub(crate) fn first_unknown_key(given: &Value, known: &Value) -> Option<String> {
    unknown_key_under(given, known, "")
}

fn unknown_key_under(given: &Value, known: &Value, prefix: &str) -> Option<String> {
    match (given, known) {
        (Value::Object(given), Value::Object(known)) => given.iter().find_map(|(key, value)| {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match known.get(key) {
                None => Some(path),
                Some(inner) => unknown_key_under(value, inner, &path),
            }
        }),
        (Value::Array(given), Value::Array(known)) => {
            given
                .iter()
                .zip(known)
                .enumerate()
                .find_map(|(index, (value, inner))| {
                    unknown_key_under(value, inner, &format!("{prefix}[{index}]"))
                })
        }
        _ => None,
    }
}
