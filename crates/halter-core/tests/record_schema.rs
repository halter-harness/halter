//! Keeps the checked-in record schema in step with the Rust types it is generated from.

use std::path::PathBuf;

const BLESS_HINT: &str = "Run HALTER_BLESS=1 cargo test -p halter-core --test record_schema \
                          and commit the new file.";

fn schema_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/record.schema.json")
}

fn generated_schema() -> String {
    let mut fields = schemars::schema_for!(halter_core::event::Line).to_value();
    // In name order, so a field that moves within its type changes nothing here. A schema writes
    // its own keywords in a fixed order whatever this one is.
    fields.sort_all_objects();
    let schema = schemars::Schema::try_from(fields).expect("a sorted schema is still one");
    let mut text = serde_json::to_string_pretty(&schema)
        .expect("a schema is plain JSON values, which always serialize");
    text.push('\n');
    text
}

#[test]
fn checked_in_schema_matches_the_record_types() {
    let generated = generated_schema();
    // A change to the record format is meant to show up as a change to this file in review.
    if std::env::var_os("HALTER_BLESS").is_some() {
        std::fs::write(schema_path(), &generated).unwrap();
        return;
    }
    let checked_in = std::fs::read_to_string(schema_path()).unwrap_or_else(|error| {
        panic!("cannot read schemas/record.schema.json: {error}. {BLESS_HINT}")
    });
    assert!(
        checked_in == generated,
        "schemas/record.schema.json is out of date. {BLESS_HINT}"
    );
}
