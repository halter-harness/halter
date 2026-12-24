//! Reads the header of a model over the network, and decides which chat template it is run with.

#![expect(
    clippy::unwrap_used,
    reason = "a panic in a helper is a failed test, as in the tests themselves"
)]

#[path = "support/made_up_site.rs"]
mod made_up_site;

use std::time::Duration;

use halter_models::{
    ChatTemplate, ConversationMemory, HeaderError, HubError, HubFiles, MakerTemplate, ModelFile,
    ModelFileError, ModelPage, RepositoryFile, TemplateRule, WhyReading, template_in,
    template_rule,
};
use made_up_site::{COMMIT, MadeUpSite, page_answer, path_of};
use serde_json::json;

const WAIT: Duration = Duration::from_secs(10);
const COPY: &str = "someone/Example-8B-GGUF";
const ORIGINAL: &str = "Qwen/Example-8B";

/// Where the site has the file `path` of the maker's model.
fn original(path: &str) -> String {
    format!("/{ORIGINAL}/resolve/{COMMIT}/{path}")
}

/// Answers of a site where the maker's model has no template yet.
fn answers() -> Vec<(String, u16, String)> {
    let paths = [
        "additional_chat_templates/tool_use.jinja",
        "chat_template.jinja",
        "chat_template.json",
        "tokenizer_config.json",
    ];
    let mut answers: Vec<_> = paths
        .map(|path| (original(path), 404, "Entry not found".to_owned()))
        .into();
    answers.push((
        path_of(ORIGINAL),
        200,
        page_answer(ORIGINAL, &[]).to_string(),
    ));
    answers
}

/// The header of a file whose templates have these names and texts.
fn file_with(templates: &[(Option<&str>, &str)]) -> ModelFile {
    let template = |(name, text): &(Option<&str>, &str)| ChatTemplate {
        name: name.map(str::to_owned),
        text: (*text).to_owned(),
    };
    ModelFile {
        architecture: None,
        window_tokens: None,
        chat_templates: templates.iter().map(template).collect(),
        memory_bytes: 0,
        left_on_disk_bytes: 0,
        conversation: ConversationMemory::default(),
        part: None,
    }
}

/// The page of the model `id`, which says that it was made from `made_from`.
fn page_of(id: &str, made_from: &[&str]) -> ModelPage {
    ModelPage {
        id: id.to_owned(),
        commit: COMMIT.to_owned(),
        made_from: made_from.iter().map(|&id| id.to_owned()).collect(),
        license: None,
        downloads: None,
        asks_for_terms: false,
        versions: Vec::new(),
    }
}

/// What the rule says of `page` on a site with `answers`, and the paths that were asked for.
async fn rule_on(
    answers: Vec<(String, u16, String)>,
    page: &ModelPage,
) -> (Result<TemplateRule, HubError>, Vec<String>) {
    let site = MadeUpSite::start(answers).await;
    let files = HubFiles::at(&site.address, None).unwrap();
    let file = file_with(&[(None, "{{ messages }}")]);
    let rule = template_rule(page, &file, &site.site, &files, WAIT).await;
    (rule, site.asked())
}

/// The rule for a copy of the maker's model, whose files on the site answer with `changed`.
async fn rule_with(changed: &[(&str, u16, &str)]) -> Result<TemplateRule, HubError> {
    let mut answers = answers();
    answers.extend(changed.iter().map(|&(path, status, text)| {
        let path = if path.starts_with('/') {
            path.to_owned()
        } else {
            original(path)
        };
        (path, status, text.to_owned())
    }));
    rule_on(answers, &page_of(COPY, &[ORIGINAL])).await.0
}

fn of_the_maker(text: &str, differs: bool) -> TemplateRule {
    TemplateRule::OfTheMaker(MakerTemplate {
        maker: "Qwen",
        model: ORIGINAL.to_owned(),
        text: text.to_owned(),
        differs,
    })
}

#[tokio::test]
async fn a_file_of_a_publisher_that_halter_knows_keeps_its_template() {
    let copy = "unsloth/Example-8B-GGUF";
    for (id, made_from) in [
        ("Qwen/Example-8B-GGUF", &[][..]),
        (copy, &[ORIGINAL]),
        (copy, &[ORIGINAL, "unsloth/Example-8B"]),
    ] {
        let (rule, asked) = rule_on(answers(), &page_of(id, made_from)).await;
        assert_eq!(rule, Ok(TemplateRule::OfTheFile), "{made_from:?}");
        assert_eq!(asked, Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_known_uploader_does_not_vouch_for_the_model_of_a_stranger() {
    let copy = "unsloth/Example-8B-GGUF";
    for made_from in [
        &[][..],
        &["someone/Example-8B"],
        &["someone/Example-8B", "unsloth/a"],
    ] {
        let (rule, _) = rule_on(answers(), &page_of(copy, made_from)).await;
        let to_read = TemplateRule::AfterReading(WhyReading::NoKnownMaker);
        assert_eq!(rule, Ok(to_read), "{made_from:?}");
    }
}

#[tokio::test]
async fn a_copy_gets_the_template_of_the_maker_it_names() {
    let mut answers = answers();
    let found = "{{ messages }}\n".to_owned();
    answers.push((original("chat_template.jinja"), 200, found));
    let page = page_of(
        COPY,
        &["someone/Example-8B", "unsloth/Example-8B", ORIGINAL],
    );
    let (rule, asked) = rule_on(answers, &page).await;
    assert_eq!(rule, Ok(of_the_maker("{{ messages }}\n", false)));
    let with_tools = original("additional_chat_templates/tool_use.jinja");
    let expected = [
        path_of(ORIGINAL),
        with_tools,
        original("chat_template.jinja"),
    ];
    assert_eq!(asked, expected);

    let other = rule_with(&[("chat_template.jinja", 200, "{{ original }}")]).await;
    assert_eq!(other, Ok(of_the_maker("{{ original }}", true)));
}

#[tokio::test]
async fn the_template_for_tools_comes_first_and_an_empty_one_never_counts() {
    let named = |name: &str| json!({"name": name, "template": format!("{{{{ {name} }}}}")});
    let both = json!({"chat_template": [named("default"), named("tool_use")]}).to_string();
    let blank = json!({"name": "tool_use", "template": ""});
    let one = json!({"chat_template": [blank, named("rag"), named("default")]}).to_string();
    let text = json!({"chat_template": "{{ settings }}"}).to_string();
    let empty = json!({"chat_template": " "}).to_string();
    let null = json!({"chat_template": null}).to_string();
    let with_tools = "additional_chat_templates/tool_use.jinja";
    let plain = ("chat_template.jinja", 200, "{{ plain }}");
    for (changed, expected) in [
        (vec![(with_tools, 200, "{{ tools }}"), plain], "{{ tools }}"),
        (vec![(with_tools, 200, "\n"), plain], "{{ plain }}"),
        (
            vec![("tokenizer_config.json", 200, &*both)],
            "{{ tool_use }}",
        ),
        (vec![("tokenizer_config.json", 200, &*one)], "{{ default }}"),
        (
            vec![
                ("tokenizer_config.json", 200, &*both),
                ("chat_template.json", 200, &*text),
            ],
            "{{ settings }}",
        ),
        (
            vec![
                ("tokenizer_config.json", 200, &*text),
                ("chat_template.json", 200, &*empty),
            ],
            "{{ settings }}",
        ),
        (
            vec![
                ("tokenizer_config.json", 200, &*text),
                ("chat_template.json", 200, &*null),
            ],
            "{{ settings }}",
        ),
    ] {
        assert_eq!(rule_with(&changed).await, Ok(of_the_maker(expected, true)));
    }
}

#[tokio::test]
async fn a_template_without_a_known_original_is_for_the_user_to_read() {
    let to_read = |why| Ok(TemplateRule::AfterReading(why));
    for made_from in [
        &[][..],
        &["someone/Example-8B"],
        &["unsloth/Example-8B"],
        &["Qwen/gone"],
    ] {
        let (rule, _) = rule_on(answers(), &page_of(COPY, made_from)).await;
        assert_eq!(rule, to_read(WhyReading::NoKnownMaker), "{made_from:?}");
    }
    let no_original = WhyReading::NoOriginal(ORIGINAL.to_owned());
    assert_eq!(rule_with(&[]).await, to_read(no_original));
    let refused = ("additional_chat_templates/tool_use.jinja", 403, "");
    // An open model is refused for the key that was sent, and the original can still be had.
    assert_eq!(rule_with(&[refused]).await, Err(HubError::NotAllowed));
    let mut gated = page_answer(ORIGINAL, &[]);
    gated["gated"] = json!("manual");
    let terms = [refused, (&*path_of(ORIGINAL), 200, &*gated.to_string())];
    let needs_terms = WhyReading::NeedsTerms(ORIGINAL.to_owned());
    assert_eq!(rule_with(&terms).await, to_read(needs_terms));
}

#[tokio::test]
async fn a_model_that_moved_to_another_account_is_no_original_of_its_maker() {
    let new_name = "/api/models/someone/Example-8B";
    let moved = page_answer("someone/Example-8B", &[]).to_string();
    let changed = [
        (&*path_of(ORIGINAL), 307, new_name),
        (new_name, 200, &*moved),
    ];
    let to_read = TemplateRule::AfterReading(WhyReading::NoKnownMaker);
    assert_eq!(rule_with(&changed).await, Ok(to_read));
}

#[tokio::test]
async fn a_failure_of_the_site_decides_nothing() {
    let settings = "tokenizer_config.json";
    for (path, status, text, error) in [
        (&*path_of(ORIGINAL), 500, "", HubError::Status(500)),
        ("chat_template.jinja", 503, "", HubError::Unreachable),
        ("chat_template.jinja", 410, "", HubError::Status(410)),
        (settings, 200, "<html>", HubError::Unreadable),
    ] {
        assert_eq!(rule_with(&[(path, status, text)]).await, Err(error));
    }
}

#[tokio::test(start_paused = true)]
async fn a_silent_site_is_given_up_after_the_wait() {
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", silent.local_addr().unwrap());
    let address = halter_core::server_url::ServerUrl::parse(&address).unwrap();
    let files = HubFiles::at(&address, None).unwrap();
    let page = page_of(COPY, &[ORIGINAL]);
    let file = file_with(&[]);
    let site = MadeUpSite::start(answers()).await;
    let rule = template_rule(&page, &file, &site.site, &files, WAIT).await;
    assert_eq!(rule, Err(HubError::TimedOut));
    let listed = repository_file("a.gguf", 1);
    let header = files.header(&page, &listed, WAIT).await;
    assert_eq!(header, Err(HeaderError::Site(HubError::TimedOut)));
}

#[test]
fn the_template_for_tools_is_the_one_that_is_used() {
    let plain = (None, "plain");
    let tools = (Some("tool_use"), "tools");
    let other = (Some("rag"), "other");
    assert_eq!(
        template_in(&file_with(&[plain, other, tools])),
        Some("tools")
    );
    assert_eq!(template_in(&file_with(&[other, plain])), Some("plain"));
    assert_eq!(template_in(&file_with(&[other])), None);
    // llama.cpp passes over an empty one as well.
    let empty = (Some("tool_use"), "");
    assert_eq!(template_in(&file_with(&[plain, empty])), Some("plain"));
}

#[test]
fn only_the_template_that_was_read_or_the_makers_is_run() {
    let file = file_with(&[(None, "never shown"), (Some("tool_use"), "read")]);
    let after_reading = TemplateRule::AfterReading(WhyReading::NoKnownMaker);
    assert_eq!(after_reading.template(&file).as_deref(), Some("read"));
    let original = of_the_maker("original", true);
    assert_eq!(original.template(&file).as_deref(), Some("original"));
    assert_eq!(TemplateRule::OfTheFile.template(&file), None);
}

fn repository_file(path: &str, bytes: u64) -> RepositoryFile {
    RepositoryFile {
        path: path.to_owned(),
        bytes,
        sha256: "a".repeat(64),
    }
}

/// A model file with this template and one weight.
fn model_file(template: &str) -> String {
    let text = |text: &str| [&(text.len() as u64).to_le_bytes(), text.as_bytes()].concat();
    let file = [
        &b"GGUF"[..],
        &3_u32.to_le_bytes(),
        &1_u64.to_le_bytes(),
        &2_u64.to_le_bytes(),
        &text("general.architecture"),
        &8_u32.to_le_bytes(),
        &text("example"),
        &text("tokenizer.chat_template"),
        &8_u32.to_le_bytes(),
        &text(template),
        &text("only.weight"),
        &1_u32.to_le_bytes(),
        &1_u64.to_le_bytes(),
        &0_u32.to_le_bytes(),
        &0_u64.to_le_bytes(),
    ];
    let mut file = file.concat();
    file.resize(file.len().next_multiple_of(32) + 4, 0);
    String::from_utf8(file).unwrap()
}

#[tokio::test]
async fn a_header_is_read_from_the_exact_version_however_long_it_is() {
    // Each byte of this length is an ASCII character, so the file is a text as a whole.
    let long = "x".repeat(0x2F_7F7F);
    let file = model_file(&long);
    let page = page_of(COPY, &[]);
    let path = format!("/{COPY}/resolve/{COMMIT}/folder/a.gguf");
    let site = MadeUpSite::start(vec![(path.clone(), 200, file.clone())]).await;
    let files = HubFiles::at(&site.address, None).unwrap();
    let listed = repository_file("folder/a.gguf", file.len() as u64);
    let header = files.header(&page, &listed, WAIT).await.unwrap();
    assert_eq!(template_in(&header).map(str::len), Some(long.len()));
    assert_eq!(site.asked(), [path]);

    let other_size = repository_file("folder/a.gguf", file.len() as u64 + 1);
    let refused = files.header(&page, &other_size, WAIT).await;
    assert_eq!(refused, Err(HeaderError::Site(HubError::Unreadable)));
}

#[tokio::test]
async fn a_file_that_halter_does_not_run_is_refused_by_its_header() {
    let extra = model_file("{{ messages }}") + &"x".repeat(5_000);
    let cut = model_file("{{ messages }}")[..60].to_owned();
    let page = page_of(COPY, &[]);
    for (file, is_the_reason) in [
        (
            extra,
            (|error| matches!(error, ModelFileError::MoreAfterTheEnd { .. })) as fn(&_) -> bool,
        ),
        ("a page of a proxy".to_owned(), |error| {
            matches!(error, ModelFileError::OtherFormat)
        }),
        (cut, |error| {
            matches!(
                error,
                ModelFileError::NeedsMore
                    | ModelFileError::Broken(_)
                    | ModelFileError::CutShort { .. }
            )
        }),
    ] {
        let path = format!("/{COPY}/resolve/{COMMIT}/a.gguf");
        let site = MadeUpSite::start(vec![(path, 200, file.clone())]).await;
        let files = HubFiles::at(&site.address, None).unwrap();
        let listed = repository_file("a.gguf", file.len() as u64);
        match files.header(&page, &listed, WAIT).await {
            Err(HeaderError::File(error)) => assert!(is_the_reason(&error), "{error:?}"),
            other => panic!("{other:?}"),
        }
    }
}
