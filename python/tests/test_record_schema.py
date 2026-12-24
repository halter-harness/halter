"""Check the made-up session record against the record schema the Rust types generate."""

import json
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker

REPO = Path(__file__).resolve().parents[2]
SCHEMA = json.loads((REPO / "schemas" / "record.schema.json").read_text())
FIXTURES = REPO / "crates" / "halter-core" / "tests" / "fixtures"
RECORD = FIXTURES / "record.jsonl"
BOUNDARY_RECORD = FIXTURES / "boundary_record.jsonl"
GUARD_RECORD = FIXTURES / "guard_record.jsonl"
REWOUND_RECORD = FIXTURES / "rewound_record.jsonl"
EXTENSION_RECORD = FIXTURES / "extension_record.jsonl"
PICTURE_RECORD = FIXTURES / "picture_record.jsonl"
LONG_RUN_RECORD = FIXTURES / "long_run_record.jsonl"
JOB_RECORD = FIXTURES / "job_record.jsonl"
HELPER_RECORD = FIXTURES / "helper_record.jsonl"


def all_lines() -> list[dict]:
    """Return the lines of every fixture in the current format."""
    records = (
        RECORD,
        BOUNDARY_RECORD,
        GUARD_RECORD,
        REWOUND_RECORD,
        EXTENSION_RECORD,
        PICTURE_RECORD,
        LONG_RUN_RECORD,
        JOB_RECORD,
        HELPER_RECORD,
    )
    return [line for record in records for line in record_lines(record)]


def record_lines(path: Path = RECORD) -> list[dict]:
    """Return a fixture's lines as JSON objects."""
    return [json.loads(text) for text in path.read_text().splitlines()]


def validator() -> Draft202012Validator:
    """Build a validator that also checks formats such as date-time."""
    return Draft202012Validator(SCHEMA, format_checker=FormatChecker())


def test_schema_is_valid_json_schema():
    Draft202012Validator.check_schema(SCHEMA)


def test_every_line_of_every_record_fits_the_schema():
    check = validator()
    for line in all_lines():
        errors = [error.message for error in check.iter_errors(line)]
        assert errors == [], f"line {line['seq']}: {errors}"


def test_a_result_with_an_unknown_call_status_is_refused():
    refused = next(
        line for line in record_lines(BOUNDARY_RECORD) if line.get("status") == "refused"
    )
    assert validator().is_valid(refused)
    assert not validator().is_valid({**refused, "status": "denied"})


def test_the_record_holds_every_kind_of_line():
    # Without this a new kind of line could go untried by the test above.
    kinds_in_schema = {kind["properties"]["type"]["const"] for kind in SCHEMA["oneOf"]}
    kinds_in_record = {line["type"] for line in all_lines()}
    assert kinds_in_record == kinds_in_schema


def test_a_line_with_an_unknown_end_reason_is_refused():
    ended = next(line for line in reversed(record_lines()) if line["type"] == "prompt_ended")
    assert validator().is_valid(ended)
    assert not validator().is_valid({**ended, "reason": "gave_up"})


def test_a_line_without_its_time_is_refused():
    first = record_lines()[0]
    assert not validator().is_valid({key: value for key, value in first.items() if key != "ts"})
