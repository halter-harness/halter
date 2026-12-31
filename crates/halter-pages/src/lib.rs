//! Turns Markdown into web pages that run no script and load nothing from outside.
//!
//! It works on the text and the bytes it is given and opens nothing itself.

pub mod code_colours;
mod code_html;
mod document;
mod escaped;
mod link_target;
mod local_picture;
mod page_file;

pub use document::{Document, DocumentError, MOST_MARKDOWN, MOST_PAGE, document, named_pictures};
pub use local_picture::MOST_PICTURE;
pub use page_file::page_file;
