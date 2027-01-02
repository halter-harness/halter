//! The tool that shows the user a document as a page, with the real sandbox: what the page holds, what
//! the model and the record are told of it, and that a path leads no further than it would for a
//! command.

use std::fs;
use std::future::pending;
use std::os::unix::fs::symlink;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::added_tool::{AddedTool, CallEnding, OwnTool, ToolRunner};
use halter_core::clock::ManualClock;
use halter_core::event::{Entry, ToolStatus};
use halter_core::model::{Block, StopReason};
use halter_core::page_store::{PageLimits, PageStore, project_of};
use halter_core::policy::Policy;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{SessionSetup, start};
use halter_core::show_tool::{NotEdited, PageEditor, SHOW, asked_for, show_tool};
use halter_core::shown_page::{OpeningPage, PageKind, PageOpener, PageOpening, ShownPage};
use serde_json::{Value, json};

use crate::host_question::{SESSION, Scratch, clock, done, reply};
use crate::reader::RED_PIXEL;
use crate::support::while_it_goes_on;

/// A stand-in for the browser, which says of each page what was set and remembers it.
#[derive(Debug)]
struct Browser {
    says: PageOpening,
    opened: Mutex<Vec<(String, u32)>>,
    /// The apps that it was told of.
    offered: Mutex<Vec<String>>,
}

impl PageOpener for Browser {
    fn open<'a>(&'a self, page: &'a str, version: u32) -> OpeningPage<'a> {
        let mut opened = self.opened.lock().expect("no test panics with it");
        opened.push((page.to_owned(), version));
        Box::pin(async { self.says })
    }

    fn offer(&self, page: &str) -> PageOpening {
        let mut offered = self.offered.lock().expect("no test panics with it");
        offered.push(page.to_owned());
        self.says
    }
}

/// A scratch folder whose project has pages.
struct Pages {
    scratch: Scratch,
    store: PageStore,
    browser: Arc<Browser>,
}

impl Pages {
    fn new(says: PageOpening) -> Pages {
        let scratch = Scratch::new();
        let files = scratch.0.join("halter/pages/work/files");
        fs::create_dir_all(&files).expect("Halter's home is writable");
        Pages {
            store: PageStore::new(project_of(&files), PageLimits::DEFAULT),
            browser: Arc::new(Browser {
                says,
                opened: Mutex::default(),
                offered: Mutex::default(),
            }),
            scratch,
        }
    }

    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        let path = self.scratch.0.join(path);
        fs::create_dir_all(path.parent().expect("it is in a folder")).expect("it can be made");
        fs::write(path, contents).expect("it can be written");
    }

    fn tool(&self, setup: &SessionSetup<ManualClock>) -> AddedTool {
        self.tool_and_editor(setup).0
    }

    fn tool_and_editor(
        &self,
        setup: &SessionSetup<ManualClock>,
    ) -> (AddedTool, PageEditor<ManualClock>) {
        let sandbox = setup.os_sandbox.as_ref().expect("there is a sandbox");
        let session_folder = self.scratch.sessions().join(SESSION);
        show_tool(
            sandbox,
            &setup.workspace,
            &session_folder,
            self.store.clone(),
            self.browser.clone(),
            clock(),
        )
        .expect("the sandbox has a folder for pages")
    }

    /// Runs a session whose model shows each of `paths`, and gives how each call ended.
    async fn show(&self, paths: &[&str]) -> Vec<(ToolStatus, String, Option<ShownPage>)> {
        let mut setup = self.scratch.setup(Policy::default());
        let tool = self.tool(&setup);
        setup.added_tools.push(tool);
        let calls = paths.iter().enumerate().map(|(at, path)| {
            let call = Block::ToolCall {
                id: format!("call_{at}"),
                name: SHOW.to_owned(),
                input: json!({"path": path}),
            };
            reply(StopReason::ToolUse, vec![call])
        });
        let model = ScriptedModel::new(calls.chain([done()]).collect());
        let mut handle = start(setup, "show".to_owned(), model, None).expect("it starts");
        while_it_goes_on(async {
            while handle.events.recv().await.is_some() {}
            handle.finish().await.expect("the prompt ends well");
        })
        .await;
        let lines = self.scratch.lines().into_iter();
        let results = lines.filter_map(|line| match line.entry {
            Entry::ToolCallFinished {
                status,
                output,
                page,
                outside_text,
                ..
            } => {
                assert!(!outside_text);
                Some((status, output, page.map(|page| *page)))
            }
            _ => None,
        });
        results.collect()
    }

    /// Shows the one file at `path`, which can't be shown, and gives what the model is told.
    async fn refused(&self, path: &str) -> String {
        let (status, told, page) = self.show(&[path]).await.remove(0);
        fs::remove_dir_all(self.scratch.sessions().join(SESSION)).expect("it is there");
        assert_eq!((status, page), (ToolStatus::Failed, None), "{told}");
        assert_eq!(self.store.pages().expect("they can be read").pages, []);
        assert_eq!(*self.browser.opened.lock().expect("no panic"), []);
        told
    }
}

const REPORT: &str = "# Runs\n\n![A dot](red.png)\n\n```table\ndata: ../runs.csv\n```\n";

#[tokio::test]
async fn a_document_becomes_a_page_with_what_its_files_hold() {
    let pages = Pages::new(PageOpening::Opened);
    pages.write("halter/pages/work/files/a/report.md", REPORT);
    pages.write("halter/pages/work/files/a/red.png", RED_PIXEL);
    pages.write(
        "halter/pages/work/files/runs.csv",
        "agent,solved\nHalter,80\n",
    );
    pages.write("work/plan.md", "Just words.");
    let shown = pages
        .show(&[
            "$HALTER_PAGES/a/report.md",
            "${HALTER_PAGES}/b/../a/report.md",
            "docs/../plan.md",
        ])
        .await;

    let (status, told, page) = &shown[0];
    assert_eq!(*status, ToolStatus::Completed);
    let first = page.clone().unwrap();
    assert_eq!(
        told,
        "Runs: document, version 1. It is open in the user's browser."
    );
    assert_eq!((first.version, first.title.as_str()), (1, "Runs"));
    assert_eq!(first.opening, PageOpening::Opened);
    let content = pages.store.content(&first.page, 1).unwrap().unwrap();
    assert!(
        content.contains("<td class=\"number\">80</td>"),
        "{content}"
    );
    assert!(
        content.contains("src=\"data:image/png;base64,"),
        "{content}"
    );

    // Another way to write the path leads to the same page.
    let second = shown[1].2.clone().unwrap();
    assert_eq!((&second.page, second.version), (&first.page, 2));
    let plan = shown[2].2.clone().unwrap();
    assert_eq!((plan.version, plan.title.as_str()), (1, "plan"));
    let kept = pages.store.pages().unwrap().pages;
    assert_eq!(kept.len(), 2);
    assert!(
        kept.iter()
            .any(|page| page.source.ends_with("/work/plan.md"))
    );
    assert_eq!(
        *pages.browser.opened.lock().unwrap(),
        [(first.page.clone(), 1), (first.page, 2), (plan.page, 1)]
    );
}

#[tokio::test]
async fn the_model_is_told_whether_the_page_opened_and_what_it_leaves_out() {
    for (says, told) in [
        (PageOpening::OnKey, "The user opens it with ctrl+s."),
        (
            PageOpening::Failed,
            "The browser didn't open it. The user can try again with ctrl+s.",
        ),
        (
            PageOpening::NoBrowser,
            "It didn't open, since the user has no browser here.",
        ),
    ] {
        let pages = Pages::new(says);
        let rows = "1\n".repeat(300);
        pages.write("work/long.md", format!("```table\n\nn\n{rows}```\n"));
        let (_, output, page) = pages.show(&["long.md"]).await.remove(0);
        assert_eq!(page.unwrap().opening, says);
        assert_eq!(
            output,
            format!(
                "long: document, version 1. {told}\n\
                 The table in line 1 shows the first 200 of its 300 rows."
            )
        );
    }
}

#[tokio::test]
async fn an_app_is_kept_and_never_opened() {
    for (says, told) in [
        (PageOpening::OnKey, "The user opens it with ctrl+s."),
        (
            PageOpening::OnClick,
            "An older version is open in the user's browser, and this one waits there for their \
             click.",
        ),
    ] {
        let pages = Pages::new(says);
        let html = "<title>Retry budget</title><script src=\"https://cdn.example.com/a.js\">\
                    </script>";
        pages.write("work/budget.HTML", html);
        let (status, output, page) = pages.show(&["budget.HTML"]).await.remove(0);
        assert_eq!(status, ToolStatus::Completed);
        assert_eq!(
            output,
            format!(
                "Retry budget: app, version 1. {told}\n\
                 It can load nothing from outside its file, and it names \
                 https://cdn.example.com/a.js."
            )
        );
        let page = page.unwrap();
        assert_eq!((page.kind, page.opening), (PageKind::App, says));
        assert_eq!(*pages.browser.opened.lock().unwrap(), []);
        assert_eq!(*pages.browser.offered.lock().unwrap(), [page.page.as_str()]);
        assert_eq!(pages.store.kind(&page.page, 1).unwrap(), PageKind::App);
        let text = pages.store.text(&page.page, 1).unwrap();
        assert_eq!(text.as_deref(), Some(html));
        let content = pages.store.content(&page.page, 1).unwrap().unwrap();
        assert!(content.ends_with(html) && content.len() > html.len());
    }
}

#[tokio::test]
async fn the_model_is_told_the_first_addresses_of_an_app_and_how_many_more_there_are() {
    let pages = Pages::new(PageOpening::OnKey);
    let long = format!("https://0.example.com/{}", "a".repeat(300));
    let others = (1..12).map(|at| format!("'https://{at}.example.com'"));
    let html = format!(
        "<script>['{long}', {}]</script>",
        others.collect::<Vec<_>>().join(",")
    );
    pages.write("work/a.htm", html);
    let (_, output, _) = pages.show(&["a.htm"]).await.remove(0);
    let (_, named) = output.split_once("it names ").unwrap();
    let named: Vec<&str> = named.split(", ").collect();
    assert_eq!(named.len(), 11);
    assert_eq!(named[0], &long[..200]);
    assert_eq!((named[9], named[10]), ("https://9.example.com", "2 more."));

    let ten = (0..10).map(|at| format!("'https://{at}.example.com'"));
    let ten = ten.collect::<Vec<_>>().join(",");
    let pages = Pages::new(PageOpening::OnKey);
    pages.write("work/a.htm", format!("<script>[{ten}]</script>"));
    let (_, output, _) = pages.show(&["a.htm"]).await.remove(0);
    assert!(output.contains("https://9.example.com."), "{output}");
    assert!(!output.contains("more"), "{output}");
}

#[tokio::test]
async fn a_file_that_a_command_could_not_read_is_on_no_page() {
    let pages = Pages::new(PageOpening::Opened);
    pages.write("home/.ssh/key.md", "made-up key");
    pages.write("home/.ssh/key.csv", "a\nmade-up key\n");
    let work = pages.scratch.0.join("work");
    for (hidden, link) in [("key.md", "notes.md"), ("key.csv", "runs.csv")] {
        let hidden = pages.scratch.0.join("home/.ssh").join(hidden);
        symlink(hidden, work.join(link)).unwrap();
    }
    pages.write("work/report.md", "```table\ndata: runs.csv\n```\n");
    let told = pages.refused("notes.md").await;
    assert!(told.starts_with("notes.md was not shown: "), "{told}");
    let told = pages.refused("report.md").await;
    let start = "report.md was not shown: runs.csv, which it names: ";
    assert!(told.starts_with(start), "{told}");
}

#[tokio::test]
async fn the_files_of_a_page_have_a_limit_together() {
    let pages = Pages::new(PageOpening::Opened);
    for name in 0..9 {
        pages.write(&format!("work/{name}.png"), "");
        let path = pages.scratch.0.join(format!("work/{name}.png"));
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        // Takes no room on the disk.
        file.set_len(9 * 1024 * 1024).unwrap();
    }
    let markdown = (0..9).map(|name| format!("![]({name}.png)\n"));
    pages.write("work/report.md", markdown.collect::<String>());
    assert_eq!(
        pages.refused("report.md").await,
        "report.md was not shown: the files it names have more than 80 MB together."
    );
}

#[tokio::test]
async fn the_files_of_a_page_have_a_limit_together_with_two() {
    let pages = Pages::new(PageOpening::Opened);
    for name in 0..2 {
        pages.write(&format!("work/{name}.png"), "");
        let path = pages.scratch.0.join(format!("work/{name}.png"));
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        // Takes no room on the disk.
        file.set_len(41 * 1024 * 1024).unwrap();
    }
    let markdown = (0..2).map(|name| format!("![]({name}.png)\n"));
    pages.write("work/report.md", markdown.collect::<String>());
    assert_eq!(
        pages.refused("report.md").await,
        "report.md was not shown: the files it names have more than 80 MB together."
    );
}

#[tokio::test]
async fn a_document_with_a_mistake_is_not_shown_and_the_model_is_told_why() {
    let pages = Pages::new(PageOpening::Opened);
    pages.write("work/app.txt", "<p>");
    pages.write("work/bytes.html", b"\xff");
    pages.write("work/large.html", "x".repeat(20 * 1024 * 1024 + 1));
    pages.write("work/bytes.md", b"\xff");
    pages.write("work/large.md", "x".repeat(2 * 1024 * 1024 + 1));
    pages.write("work/chart.md", "```chart\ntype: pie\ndata: a.csv\n```\n");
    pages.write("work/a.csv", "a\n1\n");
    pages.write("work/no-picture.md", "![A dot](gone.png)");
    let many = |count: usize| {
        let pictures = (0..count).map(|at| format!("![]({at}.png)\n"));
        pictures.collect::<String>()
    };
    pages.write("work/many.md", many(101));
    pages.write("work/fewer.md", many(100));
    for (path, why) in [
        (
            "app.txt",
            "it is no Markdown or HTML file, whose name ends in .md or .html",
        ),
        ("bytes.html", "it is not UTF-8 text"),
        ("large.html", "it has more than 20 MB"),
        ("gone.md", "there is no such file"),
        ("bytes.md", "it is not UTF-8 text"),
        ("large.md", "it has more than 2 MB"),
        (
            "chart.md",
            "the chart in line 1: the type is \"pie\", and it has to be line or bar",
        ),
        (
            "no-picture.md",
            "gone.png, which it names: there is no such file",
        ),
        ("many.md", "it names 101 files, and a page has room for 100"),
        ("fewer.md", "0.png, which it names: there is no such file"),
    ] {
        let told = pages.refused(path).await;
        assert_eq!(told, format!("{path} was not shown: {why}."));
    }
}

#[tokio::test]
async fn a_call_that_is_stopped_or_takes_too_long_keeps_nothing() {
    let pages = Pages::new(PageOpening::Opened);
    pages.write("work/plan.md", "Words");
    let setup = pages.scratch.setup(Policy::default());
    let ToolRunner::Tool(runner) = pages.tool(&setup).runner else {
        panic!("the tool is no helper");
    };
    let input = json!({"path": "plan.md"});
    let limit = Duration::from_secs(5);
    let stopped = runner.run(SHOW, &input, limit, Box::pin(async {})).await;
    let why = "The user stopped this call, so nothing was shown.".to_owned();
    assert_eq!(stopped.ending, CallEnding::NotSent { why });
    let slow = runner
        .run(SHOW, &input, Duration::ZERO, Box::pin(pending()))
        .await;
    let CallEnding::Answered { text, is_error } = slow.ending else {
        panic!("a slow call fails");
    };
    assert_eq!(
        (text.as_str(), is_error),
        ("Nothing was shown: this took more than 0 seconds.", true)
    );
    assert_eq!(pages.store.pages().unwrap().pages, []);
}

#[tokio::test]
async fn an_input_that_does_not_fit_is_refused() {
    let pages = Pages::new(PageOpening::Opened);
    let setup = pages.scratch.setup(Policy::default());
    let tool = pages.tool(&setup);
    assert_eq!(tool.own, Some(OwnTool::Show));
    let ToolRunner::Tool(runner) = tool.runner else {
        panic!("the tool is no helper");
    };
    for input in [json!({}), json!({"path": "a.md", "open": true})] {
        let limit = Duration::from_secs(5);
        let answer = runner.run(SHOW, &input, limit, Box::pin(pending())).await;
        let CallEnding::Answered { text, is_error } = answer.ending else {
            panic!("a wrong input fails");
        };
        assert!(is_error);
        assert!(
            text.starts_with("the input does not fit the show tool: "),
            "{text}"
        );
        assert_eq!(asked_for(&input), input.to_string());
    }
    let input: Value = json!({"path": "a.md"});
    assert_eq!(asked_for(&input), "a.md");
}

#[tokio::test]
async fn what_the_user_wrote_becomes_the_file_and_the_newest_version() {
    let pages = Pages::new(PageOpening::Opened);
    let setup = pages.scratch.setup(Policy::default());
    let (_, editor) = pages.tool_and_editor(&setup);
    pages.write("halter/pages/work/files/a/report.md", "# One\n");
    let source = pages.scratch.0.join("halter/pages/work/files/a/report.md");
    assert_eq!(editor.text(&source).await.as_deref(), Ok("# One\n"));

    let kept = editor
        .replace(&source, Some("# One\n"), "# Two\n")
        .await
        .unwrap();
    assert_eq!(kept.version, 1);
    assert_eq!(fs::read_to_string(&source).unwrap(), "# Two\n");
    let content = pages.store.content(&kept.page, 1).unwrap().unwrap();
    assert!(content.contains("Two"), "{content}");
    // It opens nothing by itself.
    assert_eq!(*pages.browser.opened.lock().unwrap(), []);

    // A file that is gone is written again.
    fs::remove_file(&source).unwrap();
    assert!(editor.text(&source).await.is_err());
    let kept = editor.replace(&source, None, "# Three\n").await.unwrap();
    assert_eq!(kept.version, 2);
    assert_eq!(fs::read_to_string(&source).unwrap(), "# Three\n");
}

#[tokio::test]
async fn what_the_user_wrote_goes_nowhere_that_they_or_a_command_would_not() {
    let pages = Pages::new(PageOpening::Opened);
    let setup = pages.scratch.setup(Policy::default());
    let (_, editor) = pages.tool_and_editor(&setup);
    let files = pages.scratch.0.join("halter/pages/work/files");

    // Another text came in between, or a file where there was none.
    let source = files.join("report.md");
    pages.write("halter/pages/work/files/report.md", "# One, and more\n");
    for was in [Some("# One\n"), None] {
        let changed = editor.replace(&source, was, "# Mine\n").await;
        assert_eq!(changed, Err(NotEdited::Changed), "{was:?}");
    }
    assert_eq!(fs::read_to_string(&source).unwrap(), "# One, and more\n");

    // A command put a link there.
    let mine = files.join("mine.md");
    pages.write("halter/pages/work/files/mine.md", "# One\n");
    assert_eq!(editor.keeps_out(&source), None);
    fs::remove_file(&source).unwrap();
    symlink(&mine, &source).unwrap();
    let linked = editor.replace(&source, Some("# One\n"), "# Mine\n").await;
    let why = editor.keeps_out(&source).unwrap();
    assert!(why.contains("it is a link"), "{why}");
    assert_eq!(linked, Err(NotEdited::NotWritten(why.to_owned())));
    assert_eq!(fs::read_to_string(&mine).unwrap(), "# One\n");

    // No command may write here.
    let outside = pages.scratch.0.join("halter/pages/work/out.md");
    let refused = editor.replace(&outside, None, "# Mine\n").await;
    assert!(
        matches!(refused, Err(NotEdited::NotWritten(_))),
        "{refused:?}"
    );
    assert!(!outside.exists());
    assert_eq!(pages.store.pages().unwrap().pages, []);
}

#[tokio::test]
async fn a_change_that_can_not_be_shown_is_in_the_file_all_the_same() {
    let pages = Pages::new(PageOpening::Opened);
    let setup = pages.scratch.setup(Policy::default());
    let (_, editor) = pages.tool_and_editor(&setup);
    pages.write("halter/pages/work/files/report.md", "# One\n");
    let source = pages.scratch.0.join("halter/pages/work/files/report.md");
    let text = "# Two\n\n```table\ndata: gone.csv\n```\n";
    let shown = editor.replace(&source, Some("# One\n"), text).await;
    let Err(NotEdited::NotShown(why)) = shown else {
        panic!("it can't be shown: {shown:?}");
    };
    assert!(why.contains("gone.csv"), "{why}");
    assert_eq!(fs::read_to_string(&source).unwrap(), text);
}
