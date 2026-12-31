//! The model of new sessions, saved into the profile file.

#![expect(
    clippy::unwrap_used,
    reason = "the helpers belong to the tests, where a panic is a failed test"
)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::model::{Effort, Provider};
use halter_core::peak_hours::{Day, PeakHours, TimeOfDay};
use halter_core::profile::{LongPromptPrices, Prices, Profile};
use halter_core::saved_model::{SaveModelError, Saved, save_model};
use jiff::Timestamp;

/// A profile with a comment at every place that a change touches.
const PROFILE: &str = "\
# My profile.
schema_version = 1

[model] # the one I like
provider = \"openai-compatible\"
# Their own endpoint.
base_url = \"https://models.example/v1\"
id = \"example-model\" # fast
api_key_env = \"EXAMPLE_API_KEY\"
effort = \"low\"
max_turns = 40

# From their price page.
[price_usd_per_million_tokens]
input = 1.0
output = 2.0 # with thinking
cache_read = 0.1
cache_write = 1.0

[guards]
finish_check = true
";

/// A folder with a profile file, removed when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-saved-model-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn with(text: &str) -> Folder {
        let folder = Folder::new();
        fs::write(folder.file(), text).unwrap();
        folder
    }

    fn file(&self) -> PathBuf {
        self.0.join("profile.toml")
    }

    fn text(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }

    /// Saves the model of `to`, and returns the text of the file.
    fn save(&self, to: &Profile, window: Option<u64>) -> String {
        let saved = block_on(save_model(&self.file(), to, window, &clock()));
        assert_eq!(saved.unwrap(), Saved::Changed);
        self.text()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // A folder that stays behind is in the system's own temporary folder.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2026-12-23T12:00:00Z".parse::<Timestamp>().unwrap())
}

fn block_on<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

/// The profile of `PROFILE` with a Claude model in its place.
fn claude() -> Profile {
    let mut to = Profile::from_toml(PROFILE).unwrap();
    to.model.provider = Provider::Anthropic;
    "claude-example-5".clone_into(&mut to.model.id);
    to.model.base_url = None;
    to.model.api_key_env = Some("ANTHROPIC_API_KEY".to_owned());
    to.model.effort = Some(Effort::High);
    to.price_usd_per_million_tokens = None;
    to
}

#[test]
fn another_model_takes_the_place_of_the_old_one_and_every_comment_stays() {
    let folder = Folder::with(PROFILE);
    let text = folder.save(&claude(), Some(1_000_000));
    assert_eq!(
        text,
        "\
# My profile.
schema_version = 1

[model] # the one I like
provider = \"anthropic\"
# Their own endpoint.
id = \"claude-example-5\" # fast
api_key_env = \"ANTHROPIC_API_KEY\"
effort = \"high\"
max_turns = 40

# From their price page.
# with thinking

[guards]
finish_check = true
"
    );
    let again = block_on(save_model(&folder.file(), &claude(), None, &clock()));
    assert_eq!(again.unwrap(), Saved::AsItWas);
    assert_eq!(folder.text(), text);
}

#[test]
fn a_local_model_is_saved_with_its_file_which_goes_with_it() {
    let folder = Folder::with(PROFILE);
    let mut local = claude();
    local.model.provider = Provider::Local;
    local.model.api_key_env = None;
    local.model.effort = None;
    local.model.file_sha256 = Some("a".repeat(64));
    local.model.window_tokens = Some(65_536);
    let saved = Profile::from_toml(&folder.save(&local, None))
        .unwrap()
        .model;
    assert_eq!(saved.file_sha256, local.model.file_sha256);
    let after = Profile::from_toml(&folder.save(&claude(), Some(1_000_000)));
    assert_eq!(after.unwrap().model.file_sha256, None);
}

#[test]
fn another_effort_of_the_saved_model_changes_only_that() {
    let folder = Folder::with(PROFILE);
    let mut to = Profile::from_toml(PROFILE).unwrap();
    to.model.effort = Some(Effort::Max);
    to.model.max_turns = Some(7);
    to.model.window_tokens = Some(32_000);
    to.price_usd_per_million_tokens = None;
    let wanted = PROFILE.replace("effort = \"low\"", "effort = \"max\"");
    assert_eq!(folder.save(&to, Some(64_000)), wanted);
    to.model.effort = None;
    let wanted = PROFILE.replace("effort = \"low\"\n", "");
    assert_eq!(folder.save(&to, None), wanted);
}

#[test]
fn the_prices_of_long_prompts_and_the_peak_hours_come_and_go_with_their_model() {
    let folder = Folder::with(PROFILE);
    let mut to = claude();
    let prices = Prices {
        input: 0.1,
        output: 0.5,
        cache_read: 0.01,
        cache_write: 0.125,
        long_prompts: vec![LongPromptPrices {
            over_tokens: 100_000,
            input: 0.5,
            output: 2.5,
            cache_read: 0.05,
            cache_write: 0.625,
        }],
        peak_hours: vec![PeakHours {
            days: vec![Day::Mon, Day::Sun],
            from: TimeOfDay::START,
            to: "04:30".to_owned().try_into().unwrap(),
            factor: 1.5,
        }],
    };
    to.price_usd_per_million_tokens = Some(prices.clone());
    let saved = |to: &Profile| {
        let saved = Profile::from_toml(&folder.save(to, None)).unwrap();
        saved.price_usd_per_million_tokens
    };
    assert_eq!(saved(&to), Some(prices));

    "claude-example-6".clone_into(&mut to.model.id);
    let same_for_all = Prices {
        input: 1.0,
        output: 5.0,
        cache_read: 0.1,
        cache_write: 1.25,
        long_prompts: Vec::new(),
        peak_hours: Vec::new(),
    };
    to.price_usd_per_million_tokens = Some(same_for_all.clone());
    assert_eq!(saved(&to), Some(same_for_all));
}

#[test]
fn long_prompts_and_peak_hours_under_headings_of_their_own_are_left_to_the_user() {
    for list in [
        "[[price_usd_per_million_tokens.long_prompts]]\nover_tokens = 1000\n\
         input = 2.0\noutput = 4.0\ncache_read = 0.2\ncache_write = 2.0\n",
        "[[price_usd_per_million_tokens.peak_hours]]\ndays = [\"mon\"]\n\
         from = \"01:00\"\nto = \"04:00\"\nfactor = 2.0\n",
    ] {
        let text = format!("{PROFILE}\n{list}");
        let folder = Folder::with(&text);
        let without_prices = claude();
        let mut with_the_list = Profile::from_toml(&text).unwrap();
        "example-model-2".clone_into(&mut with_the_list.model.id);
        for to in [without_prices, with_the_list] {
            let refused = block_on(save_model(&folder.file(), &to, None, &clock()));
            assert!(
                matches!(refused, Err(SaveModelError::Layout(_))),
                "{refused:?}"
            );
            assert_eq!(folder.text(), text);
        }
    }
}

#[test]
fn a_model_with_facts_of_its_own_brings_them_along() {
    let folder = Folder::with(
        "schema_version = 1\n[model]\nprovider = \"anthropic\"\nid = \"claude-example-5\"\neffort = \"high\"\n",
    );
    let mut to = Profile::from_toml(PROFILE).unwrap();
    to.model.window_tokens = Some(65_536);
    to.model.reads_pictures = Some(true);
    let free = Prices {
        input: 0.0,
        output: 0.5,
        cache_read: 0.0,
        cache_write: 0.0,
        long_prompts: Vec::new(),
        peak_hours: Vec::new(),
    };
    to.price_usd_per_million_tokens = Some(free.clone());
    let text = folder.save(&to, None);
    let saved = Profile::from_toml(&text).unwrap();
    assert_eq!(saved.price_usd_per_million_tokens, Some(free));
    assert_eq!(saved.model.window_tokens, Some(65_536));
    assert_eq!(saved.model.reads_pictures, Some(true));
    assert_eq!(saved.model.base_url, to.model.base_url);
    // The reply gets a quarter of a small window at most.
    assert_eq!(saved.model.max_output_tokens, 16_384);
    assert!(
        text.ends_with(
            "\n\n[price_usd_per_million_tokens]\ninput = 0.0\noutput = 0.5\ncache_read = 0.0\ncache_write = 0.0\n"
        ),
        "{text}"
    );
}

#[test]
fn a_context_table_gets_the_new_window_and_limits_that_fit_it() {
    let context = "\n[context]\n# Late, since a clear costs a cache miss.\nclear_at_tokens = 700000\nkeep_results = 6\n";
    let text = PROFILE.replace("max_turns = 40", "window_tokens = 1000000") + context;
    let folder = Folder::with(&text);

    // It still fits.
    let large = folder.save(&claude(), Some(1_000_000));
    assert!(large.ends_with(context), "{large}");
    assert!(large.contains("window_tokens = 1000000\n"), "{large}");

    let mut other = claude();
    "claude-example-small".clone_into(&mut other.model.id);
    let saved = Profile::from_toml(&folder.save(&other, Some(200_000))).unwrap();
    let limits = saved.context.unwrap();
    assert_eq!(saved.model.window_tokens, Some(200_000));
    assert_eq!(saved.model.max_output_tokens, 50_000);
    assert_eq!(limits.clear_at_tokens, 150_000);
    assert_eq!(limits.clear_at_least_tokens, 20_000);
    assert_eq!(limits.keep_results, 6);

    // Nothing can be cleared without a window, and a new session would refuse the table.
    "claude-example-unknown".clone_into(&mut other.model.id);
    let text = folder.save(&other, None);
    assert_eq!(Profile::from_toml(&text).unwrap().context, None);
    assert!(text.contains("# Late, since"), "{text}");
}

#[test]
fn a_table_that_goes_leaves_one_empty_line_where_it_stood() {
    let context = "[context]\nclear_at_tokens = 700000\n";
    let text = PROFILE.replace("max_turns = 40", "window_tokens = 1000000");
    let without = Folder::with(&text).save(&claude(), None);
    for (place, with) in [
        ("between", format!("{context}\n[guards]")),
        ("right above", format!("{context}[guards]")),
    ] {
        let folder = Folder::with(&text.replace("[guards]", &with));
        assert_eq!(folder.save(&claude(), None), without, "{place}");
    }
    let at_the_end = Folder::with(&format!("{text}\n{context}"));
    assert_eq!(at_the_end.save(&claude(), None), without);
}

#[test]
fn a_missing_file_is_made_for_the_user_alone() {
    let folder = Folder::new();
    let text = folder.save(&claude(), None);
    assert_eq!(
        text,
        "schema_version = 1\n\n[model]\nprovider = \"anthropic\"\nid = \"claude-example-5\"\napi_key_env = \"ANTHROPIC_API_KEY\"\neffort = \"high\"\n"
    );
    let mode = fs::metadata(folder.file()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn windows_line_ends_and_a_link_to_the_file_stay() {
    let folder = Folder::with("");
    let real = folder.0.join("dotfiles.toml");
    fs::write(&real, PROFILE.replace('\n', "\r\n")).unwrap();
    fs::remove_file(folder.file()).unwrap();
    symlink(&real, folder.file()).unwrap();
    let text = folder.save(&claude(), None);
    assert!(text.contains("id = \"claude-example-5\" # fast\r\n"));
    assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
    assert!(fs::symlink_metadata(folder.file()).unwrap().is_symlink());
}

#[test]
fn a_file_that_halter_cannot_edit_is_left_as_it_was() {
    let inline = "schema_version = 1\nmodel = { provider = \"anthropic\", id = \"claude-example-4\", effort = \"high\" }\n";
    let dotted = "schema_version = 1\nmodel.provider = \"anthropic\"\nmodel.id = \"claude-example-4\"\nmodel.effort = \"high\"\n";
    let mixed = PROFILE.replace("\n\n[model]", "\r\n\n[model]");
    for text in [inline, dotted, &mixed] {
        let folder = Folder::with(text);
        let failed = block_on(save_model(&folder.file(), &claude(), None, &clock()));
        assert!(matches!(failed, Err(SaveModelError::Layout(_))), "{text}");
        assert_eq!(folder.text(), text);
    }
    let folder = Folder::with("schema_version = 1\nsecret-looking = \"abcdefgh12345678\"\n");
    let failed = block_on(save_model(&folder.file(), &claude(), None, &clock())).unwrap_err();
    assert!(matches!(failed, SaveModelError::NotValid { .. }));
    assert!(!failed.to_string().contains("abcdefgh"), "{failed}");
}

#[test]
fn a_model_that_a_new_session_would_refuse_is_not_saved() {
    let folder = Folder::with(PROFILE);
    let mut to = claude();
    to.model.effort = None;
    let failed = block_on(save_model(&folder.file(), &to, None, &clock()));
    assert!(failed.is_err());
    assert_eq!(folder.text(), PROFILE);
}

#[test]
fn a_file_the_user_made_read_only_stays_as_it_is() {
    let folder = Folder::with(PROFILE);
    fs::set_permissions(folder.file(), fs::Permissions::from_mode(0o400)).unwrap();
    let failed = block_on(save_model(&folder.file(), &claude(), None, &clock()));
    assert!(matches!(failed, Err(SaveModelError::NotWritten { .. })));
    assert_eq!(folder.text(), PROFILE);
}

#[test]
fn a_save_waits_two_seconds_for_another_halter_and_then_gives_up() {
    let folder = Folder::with(PROFILE);
    let held = fs::File::create(folder.0.join("profile.lock")).unwrap();
    held.lock().unwrap();
    let clock = clock();
    let failed = block_on(async {
        let (file, to) = (folder.file(), claude());
        let mut save = std::pin::pin!(save_model(&file, &to, None, &clock));
        loop {
            tokio::select! {
                biased;
                done = &mut save => break done,
                () = tokio::task::yield_now() => clock.advance(Duration::from_millis(20)),
            }
        }
    });
    assert!(matches!(failed, Err(SaveModelError::Busy)));
    assert_eq!(folder.text(), PROFILE);
}

#[test]
fn a_file_that_cannot_be_read_as_text_is_left_as_it_was() {
    let folder = Folder::new();
    fs::write(folder.file(), b"\xff\xfe made up").unwrap();

    let saved = block_on(save_model(&folder.file(), &claude(), None, &clock()));

    assert!(matches!(saved, Err(SaveModelError::NotWritten { .. })));
    assert_eq!(fs::read(folder.file()).unwrap(), b"\xff\xfe made up");
}

#[test]
fn saving_the_same_model_saves_its_new_account_instead_of_its_old_variable() {
    let folder = Folder::with(PROFILE);
    let mut to = Profile::from_toml(PROFILE).unwrap();
    to.model.key = Some("work".to_owned());
    to.model.api_key_env = None;
    assert_eq!(
        block_on(save_model(&folder.file(), &to, None, &clock())).unwrap(),
        Saved::Changed
    );
    assert_eq!(Profile::from_toml(&folder.text()).unwrap(), to);
}
