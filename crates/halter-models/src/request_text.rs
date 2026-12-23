//! The text of a request's body.

use serde_json::Value;

/// The text of `body`, with every object's fields in the order of their names.
///
/// A provider's prompt cache counts on the same request giving the same bytes, so they don't
/// depend on the order the code adds the fields in.
pub(crate) fn request_text(mut body: Value) -> String {
    body.sort_all_objects();
    body.to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_request_has_its_fields_in_name_order_at_every_depth() {
        let body = json!({"tools": [{"name": "edit", "input": {"b": 1, "a": 2}}], "model": "m"});

        assert_eq!(
            request_text(body),
            r#"{"model":"m","tools":[{"input":{"a":2,"b":1},"name":"edit"}]}"#
        );
    }
}
