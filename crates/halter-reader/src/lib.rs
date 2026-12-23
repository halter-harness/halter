//! What Halter's reader process does with a file: it works out what the file is, and decodes a
//! picture and writes it again, and it reads the text of a PDF and draws its pages.
//!
//! It works on bytes alone and opens nothing, so the process that runs it can be kept from files,
//! the network and other programs. A file made to break a decoder can still end the process that
//! calls it, by a panic or by using up its memory.

mod file_kind;
mod jpeg_end;
mod page_ink;
mod page_letters;
mod page_text;
mod pdf;
mod pdf_page;
mod picture;
mod shown_size;

pub use file_kind::file_kind;
pub use pdf::{read_pdf_text, read_pdf_text_unchecked};
pub use pdf_page::read_pdf_page;
pub use picture::{PictureError, read_picture};
