//! Turns Markdown into web pages that run no script of their own, and HTML with a script into an app in
//! a locked frame. Neither loads anything from outside.
//!
//! It works on the text and the bytes it is given and opens nothing itself.

mod app;
mod chart;
pub mod code_colours;
mod code_html;
mod csv_table;
mod data_block;
mod document;
mod escaped;
mod link_target;
mod local_picture;
mod page_file;
mod scale;
mod served_page;
mod table_html;
mod x_axis;

pub use app::{App, app, app_file, app_in_its_frame};
pub use csv_table::CsvError;
pub use data_block::{BlockProblem, DataBlock};
pub use document::{
    Document, DocumentError, MOST_CSV, MOST_MARKDOWN, MOST_PAGE, document, named_files,
};
pub use local_picture::MOST_PICTURE;
pub use page_file::page_file;
pub use served_page::{ServedPage, file_that_leads_to, served_app, served_page, way_in};
