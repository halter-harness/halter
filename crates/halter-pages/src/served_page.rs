//! Puts the content of a page into the HTML that Halter's own server gives a browser.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use sha2::{Digest, Sha256};

use crate::app::LOCK;
use crate::escaped::escaped;
use crate::page_file::STYLE;

/// Keeps an open page at its newest version, says when Halter has closed it, and sends the user's
/// comments.
const PAGE_SCRIPT: &str = include_str!("served_page/page.js");

/// What the page has beside the document: the bar with its buttons, the comments that are not sent
/// yet, and the box where one is written. The script finds each by its `data-part`.
const CONTROLS: &str = include_str!("served_page/controls.html");

/// The style of these.
const CONTROLS_STYLE: &str = include_str!("served_page/controls.css");

/// The style of a page whose frame has all the room that Halter's bar leaves.
const FRAME_STYLE: &str = "body { display: flex; flex-direction: column; height: 100dvh; }\n\
    iframe { flex: 1; min-height: 0; border: 0; }\n";

/// Gives a new tab its secret and goes on to the page.
const WAY_IN_SCRIPT: &str = include_str!("served_page/way_in.js");

/// HTML with the policy that it needs beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServedPage {
    /// The HTML.
    pub html: String,
    /// The value of its `Content-Security-Policy` header. Without that header a script in the HTML
    /// that isn't Halter's could do as it likes.
    pub policy: String,
}

/// The HTML of `version` of `page`, a page with this `title` and `content`, for a browser that asks
/// Halter for it. The content is that of a [`Document`](crate::Document).
///
/// One script runs in it, Halter's own. It asks `/page/PAGE/newest` once a second and loads the page
/// again when that is a higher number, unless the user has comments there that are not sent. A hidden
/// tab asks once a minute. It tells `/page/PAGE/tab` when the page is loaded again or closed, and
/// `/page/PAGE/comments` what the user wrote.
pub fn served_page(page: &str, version: u32, title: &str, content: &str) -> ServedPage {
    ServedPage {
        html: with_controls(
            (page, version, title),
            "document",
            STYLE,
            &format!("<main>\n{content}</main>"),
        ),
        policy: policy("'none'"),
    }
}

/// The HTML of `version` of `page`, an app with this `title`, for a browser that asks Halter for it.
///
/// The app is not in it. It runs in a frame, which asks for it at `/app/PAGE/VERSION` and can't reach
/// what is around it. The page is as [`served_page`] says, except that a newer version always waits
/// for the user's click, which goes to `/page/PAGE/VERSION`.
pub fn served_app(page: &str, version: u32, title: &str) -> ServedPage {
    let (address, name) = (escaped(page), escaped(title));
    let frame =
        format!("<iframe {LOCK} title=\"{name}\" src=\"/app/{address}/{version}\"></iframe>");
    ServedPage {
        html: with_controls(
            (page, version, title),
            "app",
            &[STYLE, FRAME_STYLE].concat(),
            &frame,
        ),
        // This is the site whose frames it may have. What is in the frame stays within it too, when it
        // tries to go elsewhere.
        policy: policy("'self'"),
    }
}

/// The HTML of a page of this `kind` with Halter's bar above its `body`.
fn with_controls(
    (page, version, title): (&str, u32, &str),
    kind: &str,
    style: &str,
    body: &str,
) -> String {
    let (page, title) = (escaped(page), escaped(title));
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>{title}</title>\n<style>\n{style}{CONTROLS_STYLE}</style>\n</head>\n\
         <body data-kind=\"{kind}\" data-page=\"{page}\" data-version=\"{version}\">\n\
         <header data-part=\"bar\">\n<b>{title}</b>\n<span>Version {version}</span>\n{CONTROLS}\
         {body}\n<script>{PAGE_SCRIPT}</script>\n</body>\n</html>\n"
    )
}

/// The policy of a page that Halter's own script runs in, and that may have frames from `frames`.
fn policy(frames: &str) -> String {
    format!(
        "default-src 'none'; script-src {}; connect-src 'self'; style-src 'unsafe-inline'; \
         img-src data:; form-action 'none'; base-uri 'none'; frame-src {frames}; \
         frame-ancestors 'none'",
        source(PAGE_SCRIPT)
    )
}

/// The HTML that a one-time address gives. It keeps `secret` in the tab's own storage and goes on to
/// the address `to`.
pub fn way_in(secret: &str, to: &str) -> ServedPage {
    let (secret, to) = (escaped(secret), escaped(to));
    let html = format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>Halter</title>\n</head>\n\
         <body data-secret=\"{secret}\" data-to=\"{to}\">\n<script>{WAY_IN_SCRIPT}</script>\n</body>\n\
         </html>\n"
    );
    let policy = format!(
        "default-src 'none'; script-src {}; form-action 'none'; base-uri 'none'; \
         frame-ancestors 'none'",
        source(WAY_IN_SCRIPT)
    );
    ServedPage { html, policy }
}

/// The HTML of a file that sends a browser on to `address`, so that no list of processes shows the
/// address.
pub fn file_that_leads_to(address: &str) -> String {
    let address = escaped(address);
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'\">\n\
         <meta name=\"referrer\" content=\"no-referrer\">\n\
         <meta http-equiv=\"refresh\" content=\"0;url={address}\">\n<title>Halter</title>\n</head>\n\
         </html>\n"
    )
}

/// How a policy names the one script it lets run.
fn source(script: &str) -> String {
    format!(
        "'sha256-{}'",
        BASE64_STANDARD.encode(Sha256::digest(script))
    )
}
