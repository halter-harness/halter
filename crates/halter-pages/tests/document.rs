//! Tests of what a Markdown text becomes on a page.

use std::collections::BTreeMap;

use halter_pages::{
    DocumentError, MOST_MARKDOWN, MOST_PICTURE, document, named_pictures, page_file,
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade up";

fn content(markdown: &str) -> String {
    let document = document(markdown, &BTreeMap::new());
    document.expect("no picture is named").content
}

fn with_picture(markdown: &str, path: &str, file: &[u8]) -> Result<String, DocumentError> {
    let pictures = BTreeMap::from([(path.to_owned(), file.to_owned())]);
    document(markdown, &pictures).map(|document| document.content)
}

/// Every tag in `html`, without what surrounds it.
fn tags(html: &str) -> Vec<&str> {
    html.split('<')
        .skip(1)
        .filter_map(|rest| Some(rest.split_once('>')?.0))
        .collect()
}

#[test]
fn what_markdown_marks_shows_on_the_page() {
    let html = content(
        "# Report\n\nIt is **done**, ~~late~~ and *new*.[^1]\n\n- [x] one\n- [ ] two\n\n\
         | a | b |\n|---|--:|\n| 1 | 2 |\n\n> said\n\n---\n\n3. three\n\n[^1]: A note.\n",
    );
    for part in [
        "<h1 id=\"report\">Report</h1>",
        "<strong>done</strong>",
        "<del>late</del>",
        "<em>new</em>",
        "<li><input disabled=\"\" type=\"checkbox\" checked=\"\"/>\none</li>",
        "<li><input disabled=\"\" type=\"checkbox\"/>\ntwo</li>",
        "<div class=\"wide\">\n<table><thead><tr><th>a</th>",
        "<td style=\"text-align: right\">2</td></tr>\n</tbody></table>\n</div>",
        "<blockquote>\n<p>said</p>\n</blockquote>",
        "<hr />",
        "<ol start=\"3\">\n<li>three</li>",
        "<a href=\"#note:1\">1</a>",
        "<div class=\"footnote-definition\" id=\"note:1\">",
    ] {
        assert!(html.contains(part), "{part} is not in {html}");
    }
}

#[test]
fn the_first_heading_with_words_is_the_title() {
    let title = |markdown: &str| document(markdown, &BTreeMap::new()).unwrap().title;
    assert_eq!(
        title("Words.\n\n#\n\n## The `retry_budget`\n<br>of *two*  runs\n\n# Later"),
        Some("The retry_budget".to_owned())
    );
    assert_eq!(
        title("One `a` &\n<b>of  *two*\n[runs](https://docs.example)\n==="),
        Some("One a & <b>of two runs".to_owned())
    );
    assert_eq!(title("Words alone."), None);
}

#[test]
fn a_link_in_the_page_finds_its_heading() {
    let html = content(
        "[go](#the-2nd-run_a) [on](#The-2nd-run_a?) [to](#%E0%A4%B9%E0%A4%BF%E0%A4%A8%E0%A5%8D)\n\n\
         ## The *2nd* run_a?\n\n## हिन्\n\n",
    );
    for part in [
        "<a href=\"#the-2nd-run_a\">go</a>",
        "<a href=\"#the-2nd-run_a\">on</a>",
        "<h2 id=\"the-2nd-run_a\">",
        "<a href=\"#हिन\">to</a>",
        "<h2 id=\"हिन\">",
    ] {
        assert!(html.contains(part), "{part} is not in {html}");
    }
}

#[test]
fn no_two_places_in_a_page_have_one_name() {
    let html =
        content("# Same\n# Same\n# Same 1\n# Same\n#\n# Notes\n\na[^notes]\n\n[^notes]: b\n");
    let names: Vec<&str> = html
        .split(" id=\"")
        .skip(1)
        .filter_map(|rest| Some(rest.split_once('"')?.0))
        .collect();
    let wanted = [
        "same",
        "same-1",
        "same-1-1",
        "same-2",
        "notes",
        "note:notes",
    ];
    assert_eq!(names, wanted);
}

#[test]
fn html_in_the_text_shows_as_text() {
    let html = content(
        "<script>alert(1)</script>\n\nA <img src=x onerror=alert(1)> b\n\n\
         <meta http-equiv=refresh content=\"0;url=https://evil.example\">\n\n\
         `<b>` \n\n```\n</code><script>\n```\n\n```js\n\"</code><script>\"\n```\n\n\
         # <i onclick=x>\n\n[<b>](#\"onclick=\"x)\n\n![\"><script>](http://evil.example/\"><b>)\n\n\
         [^\"><script>]\n\n[^\"><script>]: <iframe>\n\n<https://a.example/\"onclick=x>\n",
    );
    let known = [
        "p", "h1", "a", "code", "pre", "span", "sup", "div", "/p", "/h1", "/a", "/code", "/pre",
        "/span", "/sup", "/div",
    ];
    for tag in tags(&html) {
        let name = tag.split(' ').next().unwrap();
        assert!(known.contains(&name), "{tag} in {html}");
        let outside_quotes: String = tag.split('"').step_by(2).collect();
        assert!(!outside_quotes.contains("onclick"), "{tag}");
    }
    assert!(html.contains("<p>&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("A &lt;img src=x onerror=alert(1)&gt; b"));
}

#[test]
fn a_line_break_works_in_a_cell() {
    let html = content("| a |\n|---|\n| one<br>two<br/>three<br />four <br class=x> |\n");
    let cell = "one<br />\ntwo<br />\nthree<br />\nfour &lt;br class=x&gt;";
    assert!(html.contains(cell), "{html}");
    assert_eq!(content("one\n\n<br>\n"), "<p>one</p>\n<p><br />\n</p>\n");
}

#[test]
fn a_link_out_says_which_computer_it_leads_to() {
    let out = "target=\"_blank\" rel=\"noopener noreferrer\"";
    for (markdown, wanted) in [
        (
            "[the guide](https://docs.example/a)",
            format!(
                "<a href=\"https://docs.example/a\" {out}>the guide</a> \
                 <span class=\"host\">(docs.example)</span>"
            ),
        ),
        (
            "[docs.example/**a**](https://docs.example/a)",
            format!("<a href=\"https://docs.example/a\" {out}>docs.example/<strong>a</strong></a>"),
        ),
        (
            "[`bank.example`](https://evil.example)",
            format!(
                "<a href=\"https://evil.example/\" {out}><code>bank.example</code></a> \
                 <span class=\"host\">(evil.example)</span>"
            ),
        ),
        (
            "[https://bank.example/ <https://bank.example/in> x](https://evil.example)",
            format!(
                "<a href=\"https://evil.example/\" {out}>https://bank.example/ \
                 https://bank.example/in x</a> <span class=\"host\">(evil.example)</span>"
            ),
        ),
        (
            "<https://docs.example/a>",
            format!("<a href=\"https://docs.example/a\" {out}>https://docs.example/a</a>"),
        ),
        (
            "[write](mailto:kim@docs.example?bcc=x@evil.example)",
            "<a href=\"mailto:kim@docs.example\">write</a> \
             <span class=\"host\">(kim@docs.example)</span>"
                .to_owned(),
        ),
        (
            "<kim@docs.example>",
            "<a href=\"mailto:kim@docs.example\">kim@docs.example</a>".to_owned(),
        ),
    ] {
        assert_eq!(content(markdown), format!("<p>{wanted}</p>\n"));
    }
}

#[test]
fn nothing_in_a_link_hides_where_it_leads() {
    let link = "<a href=\"https://evil.example/\" target=\"_blank\" rel=\"noopener noreferrer\">";
    let note = "<span class=\"host\">(evil.example)</span>";
    let long = "x".repeat(200);
    for (words, wanted) in [
        ("a<br>b  \nc\nd", format!("{link}a b c d</a> {note}")),
        (
            "~~evil.example~~/bank.example",
            format!("{link}<del>evil.example</del>/bank.example</a> {note}"),
        ),
        (&long, format!("{link}{long}</a> {note}")),
        (&format!("{long}x"), format!("{note} {link}{long}x</a>")),
    ] {
        let html = content(&format!("[{words}](https://evil.example)"));
        assert_eq!(html, format!("<p>{wanted}</p>\n"));
    }
    let html = with_picture("[![bank](a.png)](https://evil.example)", "a.png", PNG).unwrap();
    assert!(
        html.starts_with(&format!("<p>{note} {link}<img src=")),
        "{html}"
    );
}

#[test]
fn no_text_on_a_page_is_turned_around() {
    let turning = "&#8238;\u{202a}\u{202e}\u{2066}\u{2069}";
    let raw = "\u{202b}\u{202d}\u{2067}\u{2068}";
    let markdown = format!(
        "# {turning}Title{raw}\n\n{turning}a `{raw}b`<i id='{raw}'> ![{turning}c](d.png)\n\n\
         <div {raw}>\n\n```rust\nfn {raw}e() {{}}\n```\n"
    );
    let pictures = BTreeMap::from([("d.png".to_owned(), PNG.to_vec())]);
    let document = document(&markdown, &pictures).unwrap();
    let file = page_file(&format!("{raw}T"), &document.content);
    assert!(!file.contains(|character| {
        matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }));
    for part in [
        "<title>T</title>",
        ">a <code>b</code>&lt;i id=''&gt; <img",
        "alt=\"c\"",
    ] {
        assert!(file.contains(part), "{part} is not in {file}");
    }
    assert_eq!(document.title, Some("Title".to_owned()));
}

#[test]
fn a_link_to_anywhere_else_keeps_only_its_words() {
    for address in ["javascript:alert(1)", "data:text/html,x", "other.md", ""] {
        assert_eq!(
            content(&format!("See [this *one*]({address}) here.")),
            "<p>See this <em>one</em> here.</p>\n"
        );
    }
}

#[test]
fn a_local_picture_stands_in_the_page_itself() {
    let html = with_picture(
        "![A \"small\" *run*\nof `x` and ![more](b.png) !](my%20run.png \"title\")",
        "my run.png",
        PNG,
    )
    .unwrap();
    assert_eq!(
        html,
        "<p><img src=\"data:image/png;base64,iVBORw0KGgptYWRlIHVw\" \
         alt=\"A &quot;small&quot; run of x and more !\"></p>\n"
    );
}

#[test]
fn a_picture_of_another_computer_becomes_a_link() {
    let html = content("![The run](https://evil.example/a.png?s=1) ![](//evil.example/b)");
    let link = |address: &str, words: &str| {
        format!(
            "<a href=\"{address}\" target=\"_blank\" rel=\"noopener noreferrer\">{words}</a> \
             <span class=\"host\">(evil.example)</span>"
        )
    };
    assert_eq!(
        html,
        format!(
            "<p>{} {}</p>\n",
            link("https://evil.example/a.png?s=1", "The run"),
            link("https://evil.example/b", "picture")
        )
    );
}

#[test]
fn a_picture_that_a_page_cannot_take_leaves_its_words() {
    for address in [
        "data:image/png;base64,AAAA",
        "file:///etc/x.png",
        "#x",
        "mailto:a@b",
        "http://docs.example:PORT/x.png",
        "",
    ] {
        let markdown = format!("A ![small ![inner](x.png) run]({address}) here");
        assert_eq!(content(&markdown), "<p>A small inner run here</p>\n");
        assert_eq!(named_pictures(&markdown), Vec::<String>::new());
    }
    let html = content("[![badge](https://ci.example/b.svg)](https://docs.example)");
    assert!(
        html.contains("rel=\"noopener noreferrer\">badge</a> <span"),
        "{html}"
    );
    assert!(!html.contains("ci.example"), "{html}");
    let html = content("[![](https://ci.example/b.svg)](https://docs.example)");
    assert!(html.contains(">picture</a> <span"), "{html}");
}

#[test]
fn the_pictures_to_read_are_named_once_each_in_order() {
    let markdown = "![](b.png) ![x](<a b.png>)\n\n![](a%20b.png) ![](../c%ff.svg?raw=true#x)\n\n\
        ![](https://evil.example/x.png)\n\n`![](code.png)`\n\n| a |\n|---|\n| ![](/tmp/d.png) |\n";
    assert_eq!(
        named_pictures(markdown),
        ["b.png", "a b.png", "../c%ff.svg", "/tmp/d.png"]
    );
}

#[test]
fn a_picture_that_cannot_be_shown_fails_the_page() {
    let path = "a.png";
    let failure = |file: &[u8]| with_picture("![](a.png)", path, file).unwrap_err();
    assert_eq!(
        document("![](b.png)", &BTreeMap::new()),
        Err(DocumentError::NoPicture("b.png".to_owned()))
    );
    assert_eq!(
        failure(b"words"),
        DocumentError::NotAPicture(path.to_owned())
    );
    let mut large = PNG.to_vec();
    large.resize(MOST_PICTURE, 0);
    assert!(with_picture("![](a.png)", path, &large).is_ok());
    large.push(0);
    assert_eq!(
        failure(&large),
        DocumentError::PictureTooLarge(path.to_owned())
    );
}

#[test]
fn a_page_stops_growing_at_its_limit() {
    let mut picture = PNG.to_vec();
    picture.resize(MOST_PICTURE, 0);
    assert!(with_picture(&"![](a.png)\n".repeat(2), "a.png", &picture).is_ok());
    // Three fit as they are, and are too large once they are written as text.
    for times in [3, 100] {
        let markdown = "![](a.png)\n".repeat(times);
        assert_eq!(
            with_picture(&markdown, "a.png", &picture),
            Err(DocumentError::PageTooLarge)
        );
    }
}

#[test]
fn markdown_past_its_limit_is_refused() {
    assert_eq!(MOST_MARKDOWN, 2_097_152);
    let markdown = "a".repeat(MOST_MARKDOWN);
    assert!(document(&markdown, &BTreeMap::new()).is_ok());
    assert_eq!(
        document(&(markdown + "a"), &BTreeMap::new()),
        Err(DocumentError::MarkdownTooLong)
    );
}

#[test]
fn code_is_coloured_by_the_language_its_fence_names() {
    let html = content("```rust,ignore\nfn main() {} // <go>\n```\n");
    assert!(
        html.starts_with(
            "<pre><code><span class=\"keyword\">fn</span> <span class=\"function\">main</span>"
        ),
        "{html}"
    );
    assert!(
        html.ends_with("<span class=\"comment\"> &lt;go&gt;</span>\n</code></pre>\n"),
        "{html}"
    );
    assert_eq!(
        content("```\nlet a = <b>\n```\n\n    plain\n"),
        "<pre><code>let a = &lt;b&gt;\n</code></pre>\n<pre><code>plain\n</code></pre>\n"
    );
    let python = content("```py title=x\n\"text\" + 1\n```\n");
    assert!(
        python.contains("<span class=\"string\">text</span>"),
        "{python}"
    );
    assert!(
        python.contains("<span class=\"constant\">1</span>"),
        "{python}"
    );
}

#[test]
fn the_file_of_a_page_may_run_and_load_nothing() {
    let file = page_file("A </title><script> & \"b\"", "<p>words</p>\n");
    let (head, body) = file.split_once("</head>").unwrap();
    let policy = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
        style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'\">";
    assert!(head.contains(policy), "{head}");
    // The policy holds only for what comes after it.
    assert!(head.find(policy) < head.find("<style>"));
    assert!(head.contains("<title>A &lt;/title&gt;&lt;script&gt; &amp; &quot;b&quot;</title>"));
    assert!(!file.contains("<script"));
    assert_eq!(
        body,
        "\n<body>\n<main>\n<p>words</p>\n</main>\n</body>\n</html>\n"
    );
}
