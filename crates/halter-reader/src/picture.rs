//! Decodes a picture, turns it upright, shrinks it and writes it again.

use std::io::Cursor;

use halter_core::file_reader::request::{
    FileKind, MOST_PIXELS, MOST_SIDE, PictureFormat, PixelSize, Region, Unreadable, WrittenPicture,
};
use image::codecs::jpeg::JpegEncoder;
use image::error::LimitErrorKind;
use image::imageops::{FilterType, resize};
use image::{
    DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits, Rgb, RgbImage, Rgba,
};
use zune_core::bytestream::ZCursor;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::file_kind::file_kind;
use crate::jpeg_end::reaches_its_end;
use crate::shown_size::{original_region, shown_size};

/// The largest PNG that is sent. Every request carries all its pictures again, so a larger one is
/// sent as a JPEG.
const MOST_PNG_BYTES: usize = 500_000;

/// The quality of a JPEG, of 100.
const JPEG_QUALITY: u8 = 90;

/// The most memory for a picture as it is decoded: 100 megapixels with 4 bytes each.
const MOST_DECODED: u64 = MOST_PIXELS * 4;

/// Why there is no picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureError {
    /// The file cannot be read.
    Unreadable(Unreadable),
    /// It takes more memory than there is for it.
    OutOfMemory,
}

/// Reads the picture `file`, or only `region` of it, and writes it again as a PNG, or as a JPEG
/// when that PNG is over 500 KB.
///
/// The size is taken from the file's first bytes and checked before anything is decoded. The
/// picture is turned as the file says it is to be seen, and shrunk so that no provider shrinks it
/// again. A region is cut out of the original first, so it shows more. Of an animation only the
/// first frame is read. Nothing else that the file holds, such as where a photo was taken, is in
/// what is returned. A JPEG that was cut short is damaged, and one with another error in it is read
/// and said to have one.
pub fn read_picture(
    file: &[u8],
    region: Option<Region>,
) -> Result<(WrittenPicture, Vec<u8>), PictureError> {
    let (whole, is_flawed) = decode(file)?;
    let original = size_of(&whole);
    let part = match region {
        None => whole,
        Some(region) => {
            let shown = shown_size(original);
            let part = original_region(region, shown, original)
                .ok_or(PictureError::Unreadable(Unreadable::EmptyRegion { shown }))?;
            whole.crop_imm(part.x, part.y, part.width, part.height)
        }
    };
    let part_size = size_of(&part);
    let size = shown_size(part_size);
    let shown = if size == part_size {
        part
    } else {
        shrunk(part, size)
    };
    let (format, bytes) = write(&shown)?;
    let picture = WrittenPicture {
        format,
        size,
        original,
        is_flawed,
    };
    Ok((picture, bytes))
}

/// The picture at a smaller size. Every pixel is weighed, so no single ones can be placed to show
/// another picture.
fn shrunk(picture: DynamicImage, size: PixelSize) -> DynamicImage {
    let filter = FilterType::CatmullRom;
    if !picture.color().has_alpha() {
        return picture.resize_exact(size.width, size.height, filter);
    }
    // A clear pixel has a colour nobody sees. Each colour counts by how much of it is seen, or
    // that one would show along the edges.
    let mut pixels = picture.into_rgba8();
    for Rgba([red, green, blue, alpha]) in pixels.pixels_mut() {
        for colour in [red, green, blue] {
            *colour = share(*colour, *alpha, u8::MAX);
        }
    }
    let mut pixels = resize(&pixels, size.width, size.height, filter);
    for Rgba([red, green, blue, alpha]) in pixels.pixels_mut() {
        for colour in [red, green, blue] {
            *colour = share(*colour, u8::MAX, (*alpha).max(1));
        }
    }
    pixels.into()
}

/// `colour` times `part` over `whole`, and 255 at most.
fn share(colour: u8, part: u8, whole: u8) -> u8 {
    let (colour, part, whole) = (u32::from(colour), u32::from(part), u32::from(whole));
    u8::try_from((colour * part + whole / 2) / whole).unwrap_or(u8::MAX)
}

fn size_of(picture: &DynamicImage) -> PixelSize {
    PixelSize {
        width: picture.width(),
        height: picture.height(),
    }
}

/// The pixels of `file`, upright, and whether some of them may be wrong.
fn decode(file: &[u8]) -> Result<(DynamicImage, bool), PictureError> {
    let kind = file_kind(file);
    let FileKind::Picture { format } = kind else {
        return Err(PictureError::Unreadable(Unreadable::NotAPicture { kind }));
    };
    let mut reader = ImageReader::with_format(Cursor::new(file), library_format(format));
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MOST_DECODED);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if width.min(height) == 0 {
        return Err(damaged("it has no pixels"));
    }
    if width.max(height) > MOST_SIDE || u64::from(width) * u64::from(height) > MOST_PIXELS {
        let size = PixelSize { width, height };
        return Err(PictureError::Unreadable(Unreadable::TooLarge { size }));
    }
    if decoder.total_bytes() > MOST_DECODED {
        return Err(PictureError::OutOfMemory);
    }
    if format == PictureFormat::Jpeg && !reaches_its_end(file) {
        return Err(damaged("the end of the picture is missing"));
    }
    let orientation = decoder.orientation()?;
    let is_flawed = format == PictureFormat::Jpeg && !is_flawless_jpeg(file);
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    Ok((picture, is_flawed))
}

/// Whether the JPEG `file` decodes with no error. The decoder below passes over errors, since
/// many a photo with one is fine to look at, and says nothing of them.
fn is_flawless_jpeg(file: &[u8]) -> bool {
    let options = DecoderOptions::default()
        .set_strict_mode(true)
        .set_max_width(usize::MAX)
        .set_max_height(usize::MAX);
    JpegDecoder::new_with_options(ZCursor::new(file), options)
        .decode()
        .is_ok()
}

fn library_format(format: PictureFormat) -> ImageFormat {
    match format {
        PictureFormat::Png => ImageFormat::Png,
        PictureFormat::Jpeg => ImageFormat::Jpeg,
        PictureFormat::Gif => ImageFormat::Gif,
        PictureFormat::WebP => ImageFormat::WebP,
    }
}

/// The picture as a file, with one byte for each colour of a pixel.
pub(crate) fn write(picture: &DynamicImage) -> Result<(PictureFormat, Vec<u8>), PictureError> {
    let mut png = Vec::new();
    let mut to = Cursor::new(&mut png);
    if picture.color().has_alpha() {
        let mut pixels = picture.to_rgba8();
        // What a clear pixel hides is not for the model to see either.
        for pixel in pixels.pixels_mut().filter(|pixel| pixel.0[3] == 0) {
            *pixel = Rgba([0; 4]);
        }
        pixels.write_to(&mut to, ImageFormat::Png)?;
    } else {
        picture.to_rgb8().write_to(&mut to, ImageFormat::Png)?;
    }
    if png.len() <= MOST_PNG_BYTES {
        return Ok((PictureFormat::Png, png));
    }
    let mut jpeg = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY);
    on_white(picture).write_with_encoder(encoder)?;
    Ok((PictureFormat::Jpeg, jpeg))
}

/// The picture on a white page, since a JPEG has no clear pixels.
fn on_white(picture: &DynamicImage) -> RgbImage {
    if !picture.color().has_alpha() {
        return picture.to_rgb8();
    }
    let clear = picture.to_rgba8();
    RgbImage::from_fn(clear.width(), clear.height(), |x, y| {
        let [red, green, blue, alpha] = clear.get_pixel(x, y).0;
        let over_white = |colour: u8| {
            let (colour, alpha) = (u32::from(colour), u32::from(alpha));
            u8::try_from((colour * alpha + 255 * (255 - alpha)) / 255).unwrap_or(u8::MAX)
        };
        Rgb([red, green, blue].map(over_white))
    })
}

fn damaged(problem: &str) -> PictureError {
    PictureError::Unreadable(Unreadable::Damaged {
        problem: problem.to_owned(),
    })
}

impl From<ImageError> for PictureError {
    fn from(error: ImageError) -> PictureError {
        match &error {
            ImageError::Limits(limit) if limit.kind() == LimitErrorKind::InsufficientMemory => {
                PictureError::OutOfMemory
            }
            ImageError::Unsupported(_) => PictureError::Unreadable(Unreadable::Unsupported {
                problem: error.to_string(),
            }),
            _ => damaged(&error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_rounded_to_the_nearest_and_never_wraps() {
        assert_eq!(share(100, 128, 255), 50);
        assert_eq!(share(100, 129, 255), 51);
        assert_eq!(share(100, 255, 200), 128);
        assert_eq!(share(200, 255, 100), 255);
    }

    #[test]
    fn a_pixel_is_as_white_as_it_is_clear() {
        let clear = [[100, 0, 255, 0], [100, 0, 255, 128], [100, 0, 255, 255]].concat();
        let clear = image::RgbaImage::from_raw(3, 1, clear).unwrap();
        let white = on_white(&clear.into());
        let pixels: Vec<_> = white.pixels().map(|pixel| pixel.0).collect();
        assert_eq!(pixels, [[255; 3], [177, 127, 255], [100, 0, 255]]);
    }
}
