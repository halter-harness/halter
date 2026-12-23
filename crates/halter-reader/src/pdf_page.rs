//! Draws a page of a PDF, or a part of one, as a picture.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use halter_core::file_reader::request::{PixelSize, Region, Unreadable, WrittenPicture};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{InterpreterCache, InterpreterSettings};
use hayro::hayro_syntax::PdfData;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, Vec2};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};
use image::RgbImage;

use crate::page_letters::page_letters;
use crate::pdf::{open, page_count};
use crate::picture::{PictureError, write};
use crate::shown_size::{largest_shown, original_region};

/// Draws the page numbered `page`, from 1, of the PDF `file`, or only `region` of it, as large as
/// every model takes a picture.
///
/// A region is in the pixels of the picture of the whole page, and it is drawn anew, so it shows
/// more. The size of that whole picture is the `original` one in the reply.
pub fn read_pdf_page(
    file: &[u8],
    page: u32,
    region: Option<Region>,
) -> Result<(WrittenPicture, Vec<u8>), PictureError> {
    let pdf = open(&PdfData::from(file.to_vec())).map_err(PictureError::Unreadable)?;
    let found = usize::try_from(page)
        .ok()
        .and_then(|page| pdf.pages().get(page.checked_sub(1)?))
        .ok_or(PictureError::Unreadable(Unreadable::NoSuchPage {
            page,
            pages: page_count(&pdf),
        }))?;
    let (width, height) = found.render_dimensions();
    let (width, height) = (f64::from(width), f64::from(height));
    let whole = largest_shown(width, height).ok_or_else(|| {
        PictureError::Unreadable(Unreadable::Damaged {
            problem: "this page has no size".to_owned(),
        })
    })?;
    let everything = Region {
        x: 0,
        y: 0,
        width: whole.width,
        height: whole.height,
    };
    let part = original_region(region.unwrap_or(everything), whole, whole).ok_or(
        PictureError::Unreadable(Unreadable::EmptyRegion { shown: whole }),
    )?;
    let (part_width, part_height) = (f64::from(part.width), f64::from(part.height));
    let size = largest_shown(part_width, part_height).unwrap_or(whole);
    let to_whole = Affine::scale_non_uniform(
        f64::from(whole.width) / width,
        f64::from(whole.height) / height,
    );
    let to_part = Affine::scale_non_uniform(
        f64::from(size.width) / part_width,
        f64::from(size.height) / part_height,
    ) * Affine::translate(-Vec2::new(part.x.into(), part.y.into()));

    let place = to_part * to_whole * found.initial_transform(true).to_kurbo();
    let (drawn, is_whole) = draw(found, size, place, &RenderCache::new());
    let (format, bytes) = write(&drawn.into())?;
    let letters = page_letters(found, &InterpreterCache::new());
    let lacks_letter = letters
        .letters
        .iter()
        .any(|letter| letter.lacks_shape && !letter.text.trim().is_empty());
    let picture = WrittenPicture {
        format,
        size,
        original: whole,
        is_flawed: !is_whole || lacks_letter,
    };
    Ok((picture, bytes))
}

/// Draws `page` on white, each point where `place` puts it. Says too whether every font and picture
/// of it could be read.
pub(crate) fn draw<'a>(
    page: &'a Page<'a>,
    size: PixelSize,
    place: Affine,
    cache: &RenderCache<'a>,
) -> (RgbImage, bool) {
    let [width, height] = [size.width, size.height]
        .map(|side| u16::try_from(side).expect("no page is drawn that large"));
    let has_failed = Arc::new(AtomicBool::new(false));
    let told = Arc::clone(&has_failed);
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |_| told.store(true, Ordering::Relaxed)),
        ..InterpreterSettings::default()
    };
    let mut context = RenderContext::new(width, height);
    render_into(
        page,
        cache,
        &settings,
        &RenderSettings::default(),
        &mut context,
        place,
    );
    context.flush();
    let mut drawn = Pixmap::new(width, height);
    let settings = RasterizerSettings {
        target_init: TargetInit::Clear(WHITE),
        ..RasterizerSettings::default()
    };
    context.render_with(&mut drawn, &mut Resources::default(), settings);
    // The page is white, so no pixel is clear.
    let pixels = drawn.data().iter().flat_map(|it| [it.r, it.g, it.b]);
    let drawn = RgbImage::from_raw(size.width, size.height, pixels.collect())
        .expect("there are three bytes for each pixel");
    (drawn, !has_failed.load(Ordering::Relaxed))
}
