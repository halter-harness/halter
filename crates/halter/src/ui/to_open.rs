//! What a step or a message shows that opens outside the terminal.

use halter_core::picture::SavedPicture;
use halter_core::shown_page::ShownPage;

/// Something the user can open in a program of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToOpen {
    /// A picture, in their viewer.
    Picture(SavedPicture),
    /// A page, in their browser.
    Page(ShownPage),
    /// One version of the page with this name, in their browser, which it never changes in.
    OnePageVersion(String, u32),
}

impl ToOpen {
    /// The note while it opens.
    pub(crate) fn opening(&self) -> &'static str {
        match self {
            ToOpen::Picture(_) => "Opening the picture in your viewer.",
            ToOpen::Page(_) | ToOpen::OnePageVersion(..) => "Opening the page in your browser.",
        }
    }
}
