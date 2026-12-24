//! Builds session manifests from a profile, and checks what line 0 will hold.

use halter_core::event::{Entry, SCHEMA_VERSION};
use halter_core::limits::Limits;
use halter_core::manifest::{BuildInfo, Manifest, ManifestError, Mode, PromptFacts};
use halter_core::profile::{Profile, ProfileError};
use halter_core::record::Record;
use halter_core::sandbox_setting::SandboxSetting;
use sha2::{Digest, Sha256};

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
api_key_env = "EXAMPLE_API_KEY"
[price_usd_per_million_tokens]
input = 0.5
output = 2.0
cache_read = 0.05
cache_write = 0.6
"#;

fn profile() -> Profile {
    Profile::from_toml(PROFILE).expect("the test profile is valid")
}

fn build_info() -> BuildInfo {
    BuildInfo {
        version: "0.0.1".to_owned(),
        commit: "2222222222222222222222222222222222222222".to_owned(),
        dirty: false,
    }
}

fn limits(max_cost_usd: Option<f64>) -> Limits {
    Limits {
        max_turns: 150,
        max_seconds: 7200,
        max_cost_usd,
        wait_for_model_minutes: 0,
    }
}

fn build(profile: Profile, limits: Limits) -> Result<Manifest, ManifestError> {
    build_in(profile, limits, SandboxSetting::Outside)
}

fn build_in(
    profile: Profile,
    limits: Limits,
    sandbox: SandboxSetting,
) -> Result<Manifest, ManifestError> {
    Manifest::new(
        "example-session".to_owned(),
        build_info(),
        profile,
        limits,
        "/made-up/workspace".to_owned(),
        sandbox,
        &PromptFacts::default(),
    )
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::new(), |hex, byte| hex + &format!("{byte:02x}"))
}

#[test]
fn a_manifest_holds_what_it_was_given() {
    let manifest = build(profile(), limits(Some(5.0))).unwrap();
    assert_eq!(manifest.schema_version, SCHEMA_VERSION);
    assert_eq!(manifest.session_id, "example-session");
    assert_eq!(manifest.mode, Mode::Headless);
    assert_eq!(manifest.halter, build_info());
    assert_eq!(manifest.profile, profile());
    assert_eq!(manifest.limits, limits(Some(5.0)));
    assert_eq!(manifest.workspace, "/made-up/workspace");
}

#[test]
fn the_profile_hash_is_of_the_profile_as_applied() {
    let mut applied = profile();
    applied.model.id = "example-model-2".to_owned();
    let manifest = build(applied.clone(), limits(None)).unwrap();
    assert_eq!(manifest.profile_sha256, applied.sha256());
    assert_ne!(manifest.profile_sha256, profile().sha256());
}

#[test]
fn the_prompt_is_stored_with_its_version_and_the_hash_of_its_text() {
    let prompt = build(profile(), limits(None)).unwrap().prompt;
    assert_eq!(prompt.version, 1);
    assert!(
        prompt.text.starts_with("You are Halter, a coding agent"),
        "got {:?}",
        prompt.text
    );
    assert_eq!(prompt.sha256, sha256_hex(&prompt.text));
}

fn shell_description(manifest: &Manifest) -> &str {
    &manifest
        .tools
        .iter()
        .find(|tool| tool.name == "shell")
        .expect("the shell tool is offered")
        .description
}

#[test]
fn a_session_in_the_sandbox_is_told_about_it() {
    let outside = build(profile(), limits(None)).unwrap();
    let os = build_in(profile(), limits(None), SandboxSetting::Os).unwrap();
    assert!(os.prompt.text.starts_with(&outside.prompt.text));
    assert!(os.prompt.text.contains("Your commands run in a sandbox."));
    assert!(!outside.prompt.text.contains("sandbox"));
    assert_eq!(os.prompt.sha256, sha256_hex(&os.prompt.text));
    assert!(shell_description(&os).contains("is stopped when the call returns"));
    assert!(shell_description(&outside).contains("keeps running after the call returns"));
}

#[test]
fn the_model_is_offered_shell_and_edit() {
    let tools = build(profile(), limits(None)).unwrap().tools;
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(names, ["shell", "edit"]);
    for tool in &tools {
        assert!(
            !tool.description.is_empty(),
            "{} has no description",
            tool.name
        );
        let schema = &tool.input_schema;
        assert_eq!(schema["type"], "object", "{}", tool.name);
        assert_eq!(schema["additionalProperties"], false, "{}", tool.name);
        // Every required input is one the schema describes.
        for required in schema["required"].as_array().unwrap() {
            let name = required.as_str().unwrap();
            assert!(
                schema["properties"].get(name).is_some(),
                "{} requires {name}, which it does not describe",
                tool.name
            );
        }
    }
    assert_eq!(
        tools[0].input_schema["required"],
        serde_json::json!(["command"])
    );
    assert_eq!(
        tools[0].input_schema["properties"]["timeout_seconds"]["maximum"],
        3600
    );
    assert_eq!(
        tools[1].input_schema["required"],
        serde_json::json!(["path", "old_text", "new_text"])
    );
}

#[test]
fn a_profile_a_flag_made_invalid_is_refused() {
    let mut applied = profile();
    applied.model.base_url = Some("http://someone:made-up@example.test".to_owned());
    let error = build(applied, limits(None)).unwrap_err();
    assert!(
        matches!(error, ManifestError::Profile(ProfileError::BadBaseUrl(_))),
        "got {error}"
    );
}

#[test]
fn a_cost_cap_needs_prices() {
    let mut no_prices = profile();
    no_prices.price_usd_per_million_tokens = None;
    let error = build(no_prices.clone(), limits(Some(5.0))).unwrap_err();
    assert!(
        matches!(error, ManifestError::CostCapWithoutPrices),
        "got {error}"
    );
    assert!(build(no_prices, limits(None)).is_ok());
}

#[test]
fn a_cost_cap_that_is_negative_or_not_a_number_is_refused() {
    for cap in [-1.0, -0.0, f64::NAN, f64::INFINITY] {
        let error = build(profile(), limits(Some(cap))).unwrap_err();
        assert!(
            matches!(error, ManifestError::BadCostCap),
            "{cap} gave {error}"
        );
    }
    assert!(build(profile(), limits(Some(0.0))).is_ok());
}

#[test]
fn a_built_manifest_is_written_as_line_0_and_reads_back_the_same() {
    let folder = std::env::temp_dir().join(format!("halter-manifest-test-{}", std::process::id()));
    // Left over only if an earlier run of this test was killed; a missing folder is fine.
    let _ = std::fs::remove_dir_all(&folder);
    let manifest = build(profile(), limits(Some(5.0))).unwrap();
    let ts = "2027-01-10T09:00:00Z".parse().unwrap();
    let (record, _) = Record::create(&folder, ts, manifest.clone()).unwrap();
    drop(record);

    let reopened = Record::open(&folder, "example-session").unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let Entry::SessionStarted(read_back) = &reopened.lines[0].entry else {
        panic!("line 0 is {:?}", reopened.lines[0].entry);
    };
    assert_eq!(**read_back, manifest);
    assert_eq!(read_back.profile.sha256(), read_back.profile_sha256);
}
