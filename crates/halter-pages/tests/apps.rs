//! Tests of the apps that run in a locked frame.

use halter_pages::{app, app_file, app_in_its_frame, served_app};

#[test]
fn the_title_of_an_app_is_the_words_in_its_first_title() {
    for (html, title) in [
        (
            "<title>Retry budget</title><title>b</title>",
            Some("Retry budget"),
        ),
        (
            "<HEAD><TITLE lang=\"en\">\n A &amp;lt; B&nbsp;\n c </TITLE>",
            Some("A &lt; B c"),
        ),
        ("<titles>no</titles><title>yes</title>", Some("yes")),
        ("<title> </title>", None),
        ("<title>never ends", None),
        ("<title", None),
        ("<h1>Budget</h1>", None),
        ("é<title>&quot;é&quot;</title>", Some("\"é\"")),
    ] {
        assert_eq!(app(html).title.as_deref(), title, "{html}");
    }
}

#[test]
fn an_app_names_each_address_that_it_would_load_once() {
    let html = "<script src='https://cdn.example.com/a.js?b=1'></script>\
        <link href=\"//fonts.example.com/x.css\"><svg xmlns=\"http://www.w3.org/2000/svg\">\
        <script>fetch('HTTPS://api.example.com:8443/v1'); new WebSocket(`wss://s.example.com`)\n\
        // a comment about it\n//comment\nconst a = 1 //2\nurl(//img.example.com/y.png)\n\
        again('https://cdn.example.com/a.js?b=1'); x = \"//note\"; y = 'xhttp://no'\n\
        z = 'https://a.example.com/?to=https://b.example.com/'</script>https://";
    assert_eq!(
        app(html).addresses,
        [
            "https://cdn.example.com/a.js?b=1",
            "//fonts.example.com/x.css",
            "https://api.example.com:8443/v1",
            "wss://s.example.com",
            "//img.example.com/y.png",
            "https://a.example.com/?to=https://b.example.com/",
        ]
    );
}

#[test]
fn only_an_app_without_a_style_turns_dark_with_the_system() {
    let turns = |html: &str| app(html).content.contains("color-scheme: light dark");
    assert!(turns("<h1>Budget</h1>"));
    for html in [
        "<STYLE>body { background: #fff }</STYLE>",
        "<body style='background: #fff'>",
    ] {
        assert!(!turns(html), "{html}");
        assert!(app(html).content.contains("color-scheme: light;"), "{html}");
    }
}

#[test]
fn what_an_app_holds_reaches_nothing_around_its_frame() {
    let html = "<title>\"></iframe><script>1</script></title>\u{202e}<p class=\"a\">&lt;</p>\
                </iframe><script>out()</script>";
    let made = app(html);
    let title = made.title.unwrap();
    assert_eq!(title, "\"></iframe><script>1</script>");

    let around = served_app("budget-1a2b3c", 2, &title).html;
    let (_, after_the_bar) = around.split_once("</header>").unwrap();
    assert!(
        !around.contains("out()") && !around.contains("<script>1"),
        "{around}"
    );
    assert_eq!(after_the_bar.matches("</iframe>").count(), 1, "{around}");

    let file = app_file(&title, &made.content);
    // A browser ends the attribute at the first plain quotation mark, and that is the last one.
    let (before, app) = file.split_once(" srcdoc=\"").unwrap();
    assert!(!before.contains("<script>"), "{before}");
    let (app, after) = app.split_once('"').unwrap();
    assert_eq!(after, "></iframe>\n</body>\n</html>\n");
    // Every character of the app is there, also those that Halter takes out of its own text.
    let app = app.replace("&quot;", "\"").replace("&amp;", "&");
    assert!(app.ends_with(html), "{app}");
    assert!(app.starts_with("<!doctype html>\n"), "{app}");
}

#[test]
fn the_frame_of_an_app_lets_it_run_and_nothing_else() {
    let framed = app_in_its_frame("<p>app</p>");
    assert_eq!(framed.html, "<p>app</p>");
    let rules: Vec<&str> = framed.policy.split("; ").collect();
    for rule in [
        "default-src 'none'",
        "script-src 'unsafe-inline'",
        "form-action 'none'",
        "base-uri 'none'",
        "frame-src 'none'",
        "frame-ancestors 'self'",
        "sandbox allow-scripts",
    ] {
        assert!(rules.contains(&rule), "{rule} is not in {rules:?}");
    }
    let around = served_app("budget-1a2b3c", 2, "Budget");
    assert!(around.policy.contains("; frame-src 'self'; "));
    let lock = "<iframe sandbox=\"allow-scripts\" ";
    assert!(around.html.contains(lock), "{}", around.html);
    let file = app_file("Budget", "<p>");
    assert!(file.contains(lock), "{file}");
    let policy = "content=\"default-src 'none'; script-src 'unsafe-inline'; ";
    assert!(file.contains(policy), "{file}");
}
