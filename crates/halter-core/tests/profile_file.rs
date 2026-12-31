//! Reads profile files the way a user writes them, good and bad.

use std::path::Path;

use halter_core::guards::Guards;
use halter_core::model::{Effort, Provider};
use halter_core::profile::{CompactionSettings, ContextSettings, Prices, Profile, ProfileError};

/// The example profile from the docs, with made-up names.
const EXAMPLE: &str = r#"
schema_version = 1

[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
api_key_env = "EXAMPLE_API_KEY"
effort = "high"

[price_usd_per_million_tokens]
input = 0.50
output = 2.00
cache_read = 0.05
cache_write = 0.60
"#;

/// The example with one line replaced.
fn example_with(line: &str, replacement: &str) -> String {
    assert!(EXAMPLE.contains(line), "the example holds {line:?}");
    EXAMPLE.replacen(line, replacement, 1)
}

fn read(text: &str) -> Result<Profile, ProfileError> {
    Profile::from_toml(text)
}

#[test]
fn the_example_profile_reads_with_every_value() {
    let profile = read(EXAMPLE).unwrap();
    assert_eq!(profile.schema_version, 1);
    let model = &profile.model;
    assert_eq!(model.provider, Provider::OpenaiCompatible);
    assert_eq!(model.id, "example-model-1");
    assert_eq!(model.base_url.as_deref(), Some("http://localhost:8080/v1"));
    assert_eq!(model.api_key_env.as_deref(), Some("EXAMPLE_API_KEY"));
    assert_eq!(model.effort, Some(Effort::High));
    assert_eq!(
        profile.price_usd_per_million_tokens,
        Some(Prices {
            input: 0.5,
            output: 2.0,
            cache_read: 0.05,
            cache_write: 0.6,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        })
    );
}

#[test]
fn a_missing_reply_limit_gets_the_default_and_a_given_one_is_kept() {
    assert_eq!(read(EXAMPLE).unwrap().model.max_output_tokens, 64_000);
    let given = example_with(
        "effort = \"high\"",
        "effort = \"high\"\nmax_output_tokens = 8000",
    );
    assert_eq!(read(&given).unwrap().model.max_output_tokens, 8000);
}

#[test]
fn a_profile_without_optional_settings_reads() {
    let text =
        "schema_version = 1\n[model]\nprovider = \"anthropic\"\nid = \"m\"\neffort = \"low\"\n";
    let profile = read(text).unwrap();
    assert_eq!(profile.model.base_url, None);
    assert_eq!(profile.model.api_key_env, None);
    assert_eq!(profile.price_usd_per_million_tokens, None);

    let text = "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\nid = \"m\"\n\
        base_url = \"http://localhost:8080/v1\"\n";
    assert_eq!(read(text).unwrap().model.effort, None);
}

#[test]
fn an_openai_compatible_profile_must_name_its_endpoint() {
    let error = read(&example_with("base_url = \"http://localhost:8080/v1\"", "")).unwrap_err();
    assert!(matches!(error, ProfileError::NoBaseUrl), "got {error}");
}

#[test]
fn an_openai_responses_profile_may_leave_out_its_endpoint() {
    let text = example_with("base_url = \"http://localhost:8080/v1\"", "").replace(
        "provider = \"openai-compatible\"",
        "provider = \"openai-responses\"",
    );
    let profile = read(&text).unwrap();
    assert_eq!(profile.model.provider, Provider::OpenaiResponses);
    assert_eq!(profile.model.base_url, None);
}

#[test]
fn a_local_profile_names_a_file_in_place_of_a_server() {
    let file = "0a".repeat(32);
    let local = format!(
        "schema_version = 1\n[model]\nprovider = \"local\"\nid = \"example-8b\"\n\
         file_sha256 = \"{file}\"\nwindow_tokens = 65536\n"
    );
    let profile = read(&local).unwrap();
    assert_eq!(profile.model.provider, Provider::Local);
    assert_eq!(profile.model.file_sha256.as_deref(), Some(file.as_str()));

    let refused = |text: &str| read(text).unwrap_err().to_string();
    let no_checksum = "a local profile must give the SHA-256 checksum of its model's file in \
                       file_sha256";
    for other in ["0A".repeat(32), "0a".repeat(31), "0g".repeat(32)] {
        assert_eq!(refused(&local.replace(&file, &other)), no_checksum);
    }
    let without = local.replace(&format!("file_sha256 = \"{file}\"\n"), "");
    assert_eq!(refused(&without), no_checksum);
    for server in [
        "base_url = \"http://localhost:8080/v1\"",
        "api_key_env = \"MADE_UP\"",
    ] {
        assert_eq!(
            refused(&format!("{local}{server}\n")),
            "a local profile takes no base_url and no api_key_env, since Halter runs the model"
        );
    }
    assert_eq!(
        refused(&local.replace("window_tokens = 65536\n", "")),
        "a local profile must give window_tokens in [model]"
    );
    let of_a_server = example_with(
        "effort = \"high\"",
        &format!("effort = \"high\"\nfile_sha256 = \"{file}\""),
    );
    assert_eq!(
        refused(&of_a_server),
        "file_sha256 is only for a profile whose provider is local"
    );
}

#[test]
fn a_whole_number_price_reads_as_a_price() {
    let text = example_with("output = 2.00", "output = 2");
    let prices = read(&text).unwrap().price_usd_per_million_tokens.unwrap();
    assert!((prices.output - 2.0).abs() < f64::EPSILON);
}

/// The example with other prices past 1,000 tokens and past 5,000.
fn with_long_prompts() -> String {
    format!(
        "{EXAMPLE}
[[price_usd_per_million_tokens.long_prompts]]
over_tokens = 5000
input = 3
output = 4
cache_read = 0.3
cache_write = 3.6

[[price_usd_per_million_tokens.long_prompts]]
over_tokens = 1000
input = 1
output = 3
cache_read = 0.1
cache_write = 1.2
"
    )
}

#[test]
fn a_prompt_gets_the_prices_of_the_longest_length_that_it_is_past() {
    let profile = read(&with_long_prompts()).unwrap();
    let prices = profile.price_usd_per_million_tokens.unwrap();
    let of = |input, output, cache_read, cache_write| Prices {
        input,
        output,
        cache_read,
        cache_write,
        long_prompts: Vec::new(),
        peak_hours: Vec::new(),
    };
    for (tokens, expected) in [
        (0, of(0.5, 2.0, 0.05, 0.6)),
        (1_000, of(0.5, 2.0, 0.05, 0.6)),
        (1_001, of(1.0, 3.0, 0.1, 1.2)),
        (5_000, of(1.0, 3.0, 0.1, 1.2)),
        (5_001, of(3.0, 4.0, 0.3, 3.6)),
    ] {
        assert_eq!(prices.for_a_prompt_of(tokens), expected, "{tokens}");
    }
}

#[test]
fn an_empty_list_of_prices_for_long_prompts_reads_as_none() {
    let text = example_with(
        "cache_write = 0.60",
        "cache_write = 0.60\nlong_prompts = []",
    );
    assert_eq!(read(&text).unwrap(), read(EXAMPLE).unwrap());
}

#[test]
fn a_mistake_in_the_prices_of_long_prompts_is_refused() {
    let text = with_long_prompts();
    for which in [
        "input = 3",
        "output = 4",
        "cache_read = 0.3",
        "cache_write = 3.6",
    ] {
        let name = which.split(' ').next().unwrap();
        let error = read(&text.replace(which, &format!("{name} = -1"))).unwrap_err();
        assert!(
            matches!(error, ProfileError::BadPrice(found) if found == name),
            "{which:?} gave {error}"
        );
    }
    let misspelt = text.replace("over_tokens = 1000", "over_tokens = 1000\nabove = 1");
    assert!(matches!(
        read(&misspelt).unwrap_err(),
        ProfileError::UnknownKey(path)
            if path == "price_usd_per_million_tokens.long_prompts[1].above"
    ));
}

#[test]
fn an_unknown_key_is_refused_by_its_path() {
    // A misspelt optional setting would otherwise leave its default in place without a word.
    for (line, replacement, path) in [
        ("effort = \"high\"", "efort = \"high\"", "model.efort"),
        (
            "input = 0.50",
            "input = 0.50\ninput_cached = 0.1",
            "price_usd_per_million_tokens.input_cached",
        ),
        (
            "schema_version = 1",
            "schema_version = 1\nnote = \"x\"",
            "note",
        ),
    ] {
        let error = read(&example_with(line, replacement)).unwrap_err();
        assert!(
            matches!(&error, ProfileError::UnknownKey(key) if key == path),
            "{replacement:?} gave {error}"
        );
    }
}

#[test]
fn a_profile_in_another_format_is_refused() {
    let error = read(&example_with("schema_version = 1", "schema_version = 2")).unwrap_err();
    assert!(
        matches!(error, ProfileError::OtherFormat { found: 2 }),
        "got {error}"
    );
}

#[test]
fn a_profile_in_a_newer_format_is_refused_as_that_and_not_for_its_new_keys() {
    let newer = example_with(
        "schema_version = 1",
        "schema_version = 2\n[sampling]\ntemperature = \"low\"",
    );
    let error = read(&newer).unwrap_err();
    assert!(
        matches!(error, ProfileError::OtherFormat { found: 2 }),
        "got {error}"
    );
}

#[test]
fn a_value_of_the_wrong_type_is_reported_without_quoting_it() {
    for (line, replacement) in [
        ("effort = \"high\"", "effort = \"made-up-secret-value\""),
        (
            "effort = \"high\"",
            "effort = \"high\"\nmax_output_tokens = \"made-up-secret-value\"",
        ),
    ] {
        let error = read(&example_with(line, replacement)).unwrap_err();
        assert!(matches!(error, ProfileError::Unreadable(_)), "got {error}");
        assert!(!error.to_string().contains("made-up"), "got {error}");
        // The message still says what the setting should have been.
        assert!(error.to_string().contains("expected"), "got {error}");
    }
}

#[test]
fn a_missing_setting_or_a_wrong_type_is_refused() {
    for text in [
        example_with("schema_version = 1", ""),
        example_with("id = \"example-model-1\"", ""),
        example_with("id = \"example-model-1\"", "id = 7"),
        example_with("provider = \"openai-compatible\"", "provider = \"other\""),
    ] {
        let error = read(&text).unwrap_err();
        assert!(matches!(error, ProfileError::Unreadable(_)), "got {error}");
    }
}

#[test]
fn a_syntax_error_names_its_line_without_quoting_it() {
    let text = "schema_version = 1\n[model]\napi_key_env = made-up-secret-value\n";
    let error = read(text).unwrap_err();
    let message = error.to_string();
    assert!(matches!(error, ProfileError::Unreadable(_)), "got {error}");
    assert!(message.contains("line 3"), "got {message}");
    assert!(!message.contains("made-up-secret-value"), "got {message}");
}

#[test]
fn an_empty_model_id_is_refused() {
    let error = read(&example_with("id = \"example-model-1\"", "id = \" \"")).unwrap_err();
    assert!(matches!(error, ProfileError::NoModelId), "got {error}");
}

#[test]
fn an_anthropic_profile_must_name_an_effort() {
    let anthropic = example_with(
        "provider = \"openai-compatible\"",
        "provider = \"anthropic\"",
    );
    assert!(read(&anthropic).is_ok());

    let without_effort = anthropic.replacen("effort = \"high\"", "", 1);
    let error = read(&without_effort).unwrap_err();
    assert!(matches!(error, ProfileError::NoEffort), "got {error}");

    let other_without_effort = example_with("effort = \"high\"", "");
    assert!(read(&other_without_effort).is_ok());
}

#[test]
fn an_endpoint_that_is_not_a_plain_web_address_is_refused_without_quoting_it() {
    for url in [
        "ftp://example.test/v1",
        "localhost:8080/v1",
        "http://",
        "https:///v1",
        "http://someone:made-up-password@example.test/v1",
        "http://someone:made/up-password@example.test/v1",
        "https://example.test/v1?key=made-up-password",
        "https://example.test/v1#made-up-password",
        "https://example.test/made up/v1",
        "https://example.test\\v1",
    ] {
        let text = example_with(
            "base_url = \"http://localhost:8080/v1\"",
            &format!("base_url = {url:?}"),
        );
        let error = read(&text).unwrap_err();
        assert!(
            matches!(error, ProfileError::BadBaseUrl(_)),
            "{url:?} gave {error}"
        );
        assert!(!error.to_string().contains("made-up"), "got {error}");
    }
}

#[test]
fn a_plain_endpoint_is_kept_as_written() {
    for url in [
        "http://localhost:8080/v1",
        "https://api.example.test",
        "https://api.example.test/v1/",
        "http://[::1]:8080/v1",
    ] {
        let text = example_with(
            "base_url = \"http://localhost:8080/v1\"",
            &format!("base_url = {url:?}"),
        );
        assert_eq!(read(&text).unwrap().model.base_url.as_deref(), Some(url));
    }
}

#[test]
fn a_profile_names_a_saved_key_by_any_name_that_the_store_takes() {
    let naming = |name: &str| {
        let line = format!("key = {name:?}");
        read(&example_with("api_key_env = \"EXAMPLE_API_KEY\"", &line))
    };
    for name in ["default", "work", "my_key", "Team-2"] {
        assert_eq!(naming(name).unwrap().model.key.as_deref(), Some(name));
    }
    for name in [
        "",
        "my key",
        "a|b",
        "made-up-key-0123456789-0123456789-01234567",
    ] {
        let error = naming(name).unwrap_err();
        assert!(matches!(error, ProfileError::BadAccountName), "{error}");
        assert!(name.is_empty() || !error.to_string().contains(name));
    }
}

#[test]
fn a_key_in_place_of_its_variable_name_is_refused_without_quoting_it() {
    for name in [
        "made-up-key-0123456789",
        "gsk_MadeUpKey0123456789abcdefABCDEF",
        "MadeUpKey0123456789abcdefABCDEF01",
        "MADEUP0123456789ABCDEF0123456789ABCDEF01",
        "example_api_key",
        "1KEY",
        "",
        "MY KEY",
    ] {
        let text = example_with(
            "api_key_env = \"EXAMPLE_API_KEY\"",
            &format!("api_key_env = {name:?}"),
        );
        let error = read(&text).unwrap_err();
        assert!(
            matches!(error, ProfileError::BadKeyVariable),
            "{name:?} gave {error}"
        );
        assert!(!error.to_string().contains("made-up"), "got {error}");
    }
    let lower = example_with(
        "api_key_env = \"EXAMPLE_API_KEY\"",
        "api_key_env = \"_OPENROUTER_API_KEY_2\"",
    );
    assert!(read(&lower).is_ok());
}

#[test]
fn a_reply_limit_of_0_is_refused() {
    let text = example_with(
        "effort = \"high\"",
        "effort = \"high\"\nmax_output_tokens = 0",
    );
    let error = read(&text).unwrap_err();
    assert!(matches!(error, ProfileError::NoOutputTokens), "got {error}");
}

#[test]
fn the_window_is_read_when_given_and_none_when_not() {
    assert_eq!(read(EXAMPLE).unwrap().model.window_tokens, None);
    let given = example_with(
        "effort = \"high\"",
        "effort = \"high\"\nwindow_tokens = 128000",
    );
    assert_eq!(read(&given).unwrap().model.window_tokens, Some(128_000));
}

#[test]
fn a_window_of_0_is_refused() {
    let text = example_with("effort = \"high\"", "effort = \"high\"\nwindow_tokens = 0");
    let error = read(&text).unwrap_err();
    assert!(matches!(error, ProfileError::NoWindowTokens), "got {error}");
}

// A profile without a window must keep the hash it had before the field existed, or every
// earlier run would stop matching its own settings. The fixed-order test above pins that hash.
#[test]
fn a_window_is_part_of_the_hash_only_when_given() {
    let profile = read(EXAMPLE).unwrap();
    assert!(
        !serde_json::to_string(&profile)
            .unwrap()
            .contains("window_tokens")
    );
    let mut with_window = profile.clone();
    with_window.model.window_tokens = Some(128_000);
    assert!(
        serde_json::to_string(&with_window)
            .unwrap()
            .contains(r#""max_output_tokens":64000,"window_tokens":128000}"#)
    );
    assert_ne!(with_window.sha256(), profile.sha256());
}

#[test]
fn whether_the_model_reads_pictures_is_part_of_the_hash_only_when_given() {
    let profile = read(EXAMPLE).unwrap();
    assert_eq!(profile.model.reads_pictures, None);
    let json = serde_json::to_string(&profile).unwrap();
    assert!(!json.contains("reads_pictures"));
    for said in [true, false] {
        let effort = format!("effort = \"high\"\nreads_pictures = {said}");
        let given = read(&example_with("effort = \"high\"", &effort)).unwrap();
        assert_eq!(given.model.reads_pictures, Some(said));
        assert_ne!(given.sha256(), profile.sha256());
    }
}

#[test]
fn a_turn_cap_is_read_when_given_and_none_when_not() {
    assert_eq!(read(EXAMPLE).unwrap().model.max_turns, None);
    let given = example_with("effort = \"high\"", "effort = \"high\"\nmax_turns = 600");
    assert_eq!(read(&given).unwrap().model.max_turns, Some(600));
}

#[test]
fn a_turn_cap_of_0_is_refused() {
    let text = example_with("effort = \"high\"", "effort = \"high\"\nmax_turns = 0");
    let error = read(&text).unwrap_err();
    assert!(matches!(error, ProfileError::NoTurns), "got {error}");
}

// A profile without a turn cap must keep the hash it had before the field existed, or every
// earlier run would stop matching its own settings.
#[test]
fn a_turn_cap_is_part_of_the_hash_only_when_given() {
    let profile = read(EXAMPLE).unwrap();
    assert!(
        !serde_json::to_string(&profile)
            .unwrap()
            .contains("max_turns")
    );
    let mut capped = profile.clone();
    capped.model.max_turns = Some(600);
    assert_ne!(capped.sha256(), profile.sha256());
}

/// The example with a window of 200,000 tokens and the `[context]` lines given.
fn example_with_context(context_lines: &str) -> String {
    let with_window = example_with(
        "effort = \"high\"",
        "effort = \"high\"\nwindow_tokens = 200000",
    );
    format!("{with_window}\n[context]\n{context_lines}\n")
}

#[test]
fn an_empty_context_table_takes_its_numbers_from_the_window() {
    let profile = read(&example_with_context("")).unwrap();
    assert_eq!(
        profile.context,
        Some(ContextSettings {
            clear_at_tokens: 160_000,
            keep_results: 10,
            clear_at_least_tokens: 20_000,
        })
    );
    assert_eq!(read(EXAMPLE).unwrap().context, None);
}

#[test]
fn numbers_the_context_table_gives_are_kept() {
    let text = example_with_context(
        "clear_at_tokens = 20000\nkeep_results = 2\nclear_at_least_tokens = 2000",
    );
    assert_eq!(
        read(&text).unwrap().context,
        Some(ContextSettings {
            clear_at_tokens: 20_000,
            keep_results: 2,
            clear_at_least_tokens: 2_000,
        })
    );
}

#[test]
fn a_context_table_is_refused_without_a_window_with_a_0_threshold_or_a_wrong_key() {
    let no_window = format!("{EXAMPLE}\n[context]\nkeep_results = 2\n");
    let error = read(&no_window).unwrap_err();
    assert!(
        matches!(error, ProfileError::ContextWithoutWindow),
        "got {error}"
    );
    let error = read(&example_with_context("clear_at_tokens = 0")).unwrap_err();
    assert!(
        matches!(error, ProfileError::NoClearAtTokens),
        "got {error}"
    );
    let error = read(&example_with_context("keep_result = 2")).unwrap_err();
    assert!(matches!(error, ProfileError::UnknownKey(_)), "got {error}");
}

#[test]
fn an_anthropic_profile_can_clear() {
    let anthropic = example_with_context("")
        .replace(
            "provider = \"openai-compatible\"",
            "provider = \"anthropic\"",
        )
        .replace("base_url = \"http://localhost:8080/v1\"\n", "");
    let profile = read(&anthropic).unwrap();
    assert_eq!(profile.model.provider, Provider::Anthropic);
    assert!(profile.context.is_some());
}

// Like the window, the table stays out of the hash of a profile that does not have it, so the
// fixed-order test above still holds.
#[test]
fn the_context_table_is_part_of_the_hash_only_when_given() {
    let without = read(EXAMPLE).unwrap();
    assert!(!serde_json::to_string(&without).unwrap().contains("context"));
    let with = read(&example_with_context("")).unwrap();
    assert!(serde_json::to_string(&with).unwrap().ends_with(
        r#""context":{"clear_at_tokens":160000,"keep_results":10,"clear_at_least_tokens":20000}}"#
    ));
}

#[test]
fn a_compaction_table_is_on_unless_it_says_otherwise_and_takes_a_limit_from_40_000() {
    let with = |lines: &str| read(&format!("{EXAMPLE}\n[compaction]\n{lines}\n"));
    let settings = |lines: &str| with(lines).unwrap().compaction;
    let expected = |on, limit_tokens| Some(CompactionSettings { on, limit_tokens });
    assert_eq!(read(EXAMPLE).unwrap().compaction, None);
    assert_eq!(settings(""), expected(true, None));
    assert_eq!(settings("on = false"), expected(false, None));
    assert_eq!(
        settings("limit_tokens = 40000"),
        expected(true, Some(40_000))
    );
    let error = with("limit_tokens = 39999").unwrap_err();
    assert_eq!(
        error.to_string(),
        "limit_tokens in [compaction] must be 40000 or more"
    );
    let error = with("limit = 50000").unwrap_err();
    assert!(matches!(error, ProfileError::UnknownKey(_)), "got {error}");
}

#[test]
fn the_compaction_table_is_part_of_the_hash_only_when_given() {
    let json = |text: &str| serde_json::to_string(&read(text).unwrap()).unwrap();
    assert!(!json(EXAMPLE).contains("compaction"));
    let with = json(&format!("{EXAMPLE}\n[compaction]\n"));
    assert!(with.ends_with(r#""compaction":{"on":true}}"#), "{with}");
}

#[test]
fn a_price_that_is_negative_or_not_a_number_is_refused_by_name() {
    for (line, replacement, which) in [
        ("input = 0.50", "input = -0.50", "input"),
        ("output = 2.00", "output = nan", "output"),
        ("cache_read = 0.05", "cache_read = inf", "cache_read"),
        ("cache_write = 0.60", "cache_write = -1", "cache_write"),
        ("input = 0.50", "input = -0.0", "input"),
    ] {
        let error = read(&example_with(line, replacement)).unwrap_err();
        assert!(
            matches!(error, ProfileError::BadPrice(name) if name == which),
            "{replacement:?} gave {error}"
        );
    }
    assert!(read(&example_with("input = 0.50", "input = 0")).is_ok());
}

/// The example profile as JSON, keys in the order the types declare them.
const EXAMPLE_JSON: &str = r#"{"schema_version":1,"model":{"provider":"openai-compatible","id":"example-model-1","base_url":"http://localhost:8080/v1","api_key_env":"EXAMPLE_API_KEY","effort":"high","max_output_tokens":64000},"price_usd_per_million_tokens":{"input":0.5,"output":2.0,"cache_read":0.05,"cache_write":0.6}}"#;

// Experiments match runs by this hash, so it must not move unless the settings do. A new field
// or a reordered one changes it, and this test then says so.
#[test]
fn the_hash_is_of_the_profile_as_json_in_a_fixed_key_order() {
    let profile = read(EXAMPLE).unwrap();
    assert_eq!(serde_json::to_string(&profile).unwrap(), EXAMPLE_JSON);
    assert_eq!(
        profile.sha256(),
        "ba9b3c6dc948b85444262485955cdf7cc4c7a5d427651e166696eac0220b15b6"
    );
}

#[test]
fn the_hash_follows_the_settings_not_the_file_layout() {
    let profile = read(EXAMPLE).unwrap();
    let reordered = "schema_version = 1\n\
        [price_usd_per_million_tokens]\n\
        cache_write = 0.6\ncache_read = 0.05\noutput = 2\ninput = 0.5\n\
        [model]\n\
        max_output_tokens = 64000\neffort = \"high\"\napi_key_env = \"EXAMPLE_API_KEY\"\n\
        base_url = \"http://localhost:8080/v1\"\nid = \"example-model-1\"\n\
        provider = \"openai-compatible\"\n";
    assert_eq!(read(reordered).unwrap().sha256(), profile.sha256());

    let mut other_model = profile.clone();
    other_model.model.id = "example-model-2".to_owned();
    assert_ne!(other_model.sha256(), profile.sha256());

    let copy: Profile = serde_json::from_str(EXAMPLE_JSON).unwrap();
    assert_eq!(copy.sha256(), profile.sha256());
}

// Benchmark runs load these profiles, so a mistake in one would only show inside the sandbox.
#[test]
fn the_benchmark_profiles_load_and_name_the_window() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../harbor");
    let mut loaded = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|extension| extension == "toml")
        {
            let text = std::fs::read_to_string(&path).unwrap();
            let profile = read(&text).unwrap_or_else(|error| panic!("{path:?}: {error}"));
            assert!(profile.model.window_tokens.is_some(), "{path:?}");
            loaded += 1;
        }
    }
    assert!(loaded > 0);
}

// An experiment's run loads its profiles only once the server is paid for.
#[test]
fn the_profiles_in_the_folders_of_experiments_load() {
    let experiments = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../experiments");
    let mut loaded = 0;
    for folder in std::fs::read_dir(experiments).unwrap() {
        let folder = folder.unwrap().path();
        if !folder.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            // A plan has a table for its model too, in a format of its own.
            if path.extension() != Some("toml".as_ref()) || path.ends_with("plan.toml") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            if text.lines().any(|line| line == "[model]") {
                read(&text).unwrap_or_else(|error| panic!("{path:?}: {error}"));
                loaded += 1;
            }
        }
    }
    assert!(loaded > 0);
}

#[test]
fn the_guards_table_turns_the_finish_check_on_and_is_off_when_left_out() {
    assert_eq!(read(EXAMPLE).unwrap().guards, None);
    let empty = read(&format!("{EXAMPLE}\n[guards]\n")).unwrap();
    assert_eq!(
        empty.guards,
        Some(Guards {
            finish_check: false
        })
    );
    let on = read(&format!("{EXAMPLE}\n[guards]\nfinish_check = true\n")).unwrap();
    assert_eq!(on.guards, Some(Guards { finish_check: true }));
}

#[test]
fn an_unknown_guard_is_refused() {
    let error = read(&format!("{EXAMPLE}\n[guards]\nfinish_checks = true\n")).unwrap_err();
    assert!(
        matches!(&error, ProfileError::UnknownKey(key) if key == "guards.finish_checks"),
        "{error}"
    );
}

// A build that can't apply a guard must not take a profile that asks for one, and a profile
// without the table keeps the hash it had before the table existed.
#[test]
fn the_guards_table_is_part_of_the_hash_only_when_given() {
    let without = read(EXAMPLE).unwrap();
    assert!(!serde_json::to_string(&without).unwrap().contains("guards"));
    let with = read(&format!("{EXAMPLE}\n[guards]\nfinish_check = true\n")).unwrap();
    assert!(
        serde_json::to_string(&with)
            .unwrap()
            .ends_with(r#""guards":{"finish_check":true}}"#)
    );
    assert_ne!(with.sha256(), without.sha256());
}

/// The example with twice the prices in some hours of a Monday and a Friday.
fn with_peak_hours() -> String {
    example_with(
        "cache_write = 0.60",
        "cache_write = 0.60\npeak_hours = [{ days = [\"mon\", \"fri\"], from = \"01:00\", to = \"24:00\", \
         factor = 2 }]",
    )
}

#[test]
fn a_call_in_peak_hours_costs_more_whatever_the_length_of_its_prompt() {
    let profile = read(&with_peak_hours()).unwrap();
    let mut prices = profile.price_usd_per_million_tokens.unwrap();
    prices.long_prompts = read(&with_long_prompts())
        .unwrap()
        .price_usd_per_million_tokens
        .unwrap()
        .long_prompts;
    for (tokens, at, expected) in [
        (0, "2027-01-11T00:59:00Z", [0.5, 2.0, 0.05, 0.6]),
        (0, "2027-01-11T01:00:00Z", [1.0, 4.0, 0.1, 1.2]),
        (5_001, "2027-01-12T01:00:00Z", [3.0, 4.0, 0.3, 3.6]),
        (5_001, "2027-01-15T23:59:00Z", [6.0, 8.0, 0.6, 7.2]),
    ] {
        let at: jiff::Timestamp = at.parse().unwrap();
        let of = prices.for_a_call(tokens, &(at..=at));
        let found = [of.input, of.output, of.cache_read, of.cache_write];
        assert_eq!(found, expected, "{tokens} tokens at {at}");
    }
}

#[test]
fn a_mistake_in_the_peak_hours_is_refused() {
    let text = with_peak_hours();
    for (right, wrong, says) in [
        ("[\"mon\", \"fri\"]", "[]", "name at least one day"),
        ("\"01:00\"", "\"24:00\"", "end later than they start"),
        ("factor = 2", "factor = 0.5", "have a factor of 1 or more"),
        ("factor = 2", "factor = inf", "have a factor of 1 or more"),
    ] {
        let error = read(&text.replace(right, wrong)).unwrap_err();
        let says = format!("each of the peak_hours must {says}");
        assert_eq!(error.to_string(), says, "for {wrong}");
    }
    for (right, wrong) in [("\"mon\"", "\"monday\""), ("\"01:00\"", "\"1am\"")] {
        let error = read(&text.replace(right, wrong)).unwrap_err();
        assert!(matches!(error, ProfileError::Unreadable(_)), "{error}");
    }
    assert!(read(&text.replace("factor = 2", "factor = 1")).is_ok());
    let none = example_with("cache_write = 0.60", "cache_write = 0.60\npeak_hours = []");
    assert_eq!(read(&none).unwrap(), read(EXAMPLE).unwrap());
}
