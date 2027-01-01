//! A page that a session showed the user: how the record names it, and how it was opened.

use std::fmt::Debug;
use std::pin::Pin;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One version of a page, as the result of the call that showed it names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShownPage {
    /// The page, as the project's store of pages names it.
    pub page: String,
    /// The version, from 1.
    pub version: u32,
    /// Its title.
    pub title: String,
    /// Whether the user had it before them when the call ended.
    pub opening: PageOpening,
}

/// Whether a page opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageOpening {
    /// Halter opened it in the user's browser.
    Opened,
    /// It is open in the user's browser already, and changes there to this version.
    Changed,
    /// It opens when the user presses a key.
    OnKey,
    /// The browser didn't start, or never came for the page.
    Failed,
    /// Halter runs where the user has no browser, as over SSH.
    NoBrowser,
}

/// A page under way to the user.
pub type OpeningPage<'a> = Pin<Box<dyn Future<Output = PageOpening> + Send + 'a>>;

/// Brings the pages of one session before the user.
pub trait PageOpener: Debug + Send + Sync {
    /// Brings `version` of `page` before the user, or leaves it for their key, and says which. The
    /// store has the version already. Dropping the future can leave a browser that is starting.
    fn open<'a>(&'a self, page: &'a str, version: u32) -> OpeningPage<'a>;
}
