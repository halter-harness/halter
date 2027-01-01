//! Tests of the HTML that Halter's own server gives a browser.

use std::collections::BTreeMap;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use halter_pages::{document, served_app, served_page, way_in};
use sha2::{Digest, Sha256};

/// A browser runs a script only when its policy has the digest of the script's exact bytes.
#[test]
fn the_policy_lets_the_script_of_the_page_run_and_no_other() {
    for page in [
        served_page("report", 1, "Report", "<p>Tea</p>\n"),
        served_app("budget", 1, "Budget"),
        way_in("made-up secret", "/page/report"),
    ] {
        let (_, script) = page.html.split_once("<script>").unwrap();
        let (script, rest) = script.split_once("</script>").unwrap();
        assert!(!rest.contains("<script"), "{rest}");
        let digest = BASE64_STANDARD.encode(Sha256::digest(script));
        let only = format!("script-src 'sha256-{digest}';");
        assert!(page.policy.contains(&only), "{}", page.policy);
    }
}

/// A heading gets an id made of its words, so nothing of Halter's own may go by an id.
#[test]
fn a_heading_of_any_name_stays_a_heading() {
    let document = document("# Report\n\n## Closed\n", &BTreeMap::new()).unwrap();
    let html = served_page("report", 1, "Report", &document.content).html;
    assert!(html.contains("<h2 id=\"closed\">Closed</h2>"), "{html}");
    let (_, style) = html.split_once("<style>").unwrap();
    let (style, _) = style.split_once("</style>").unwrap();
    for rule in style.split('}') {
        let on_what = rule.split('{').next().unwrap();
        assert!(!on_what.contains('#'), "{on_what}");
    }
    assert!(!html.contains("getElementById"), "{html}");
}
