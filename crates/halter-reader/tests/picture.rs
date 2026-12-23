//! What a picture is once it was read and written again: its size, its pixels and what is gone.

use std::io::Cursor;

use halter_core::file_reader::request::{
    FileKind, PictureFormat, PixelSize, Region, Unreadable, WrittenPicture,
};
use halter_reader::{PictureError, read_picture};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

const RED: Rgb<u8> = Rgb([220, 20, 20]);
const BLUE: Rgb<u8> = Rgb([20, 20, 220]);

/// The formats Halter reads.
const FORMATS: [ImageFormat; 4] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::Gif,
    ImageFormat::WebP,
];

fn size(width: u32, height: u32) -> PixelSize {
    PixelSize { width, height }
}

/// A red picture whose top left quarter is blue.
fn marked(width: u32, height: u32) -> DynamicImage {
    let is_marked = |x, y| x < width / 2 && y < height / 2;
    RgbImage::from_fn(
        width,
        height,
        |x, y| if is_marked(x, y) { BLUE } else { RED },
    )
    .into()
}

fn file(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut file = Vec::new();
    picture
        .write_to(&mut Cursor::new(&mut file), format)
        .expect("the picture can be written in this format");
    file
}

fn read(file: &[u8], region: Option<Region>) -> (WrittenPicture, RgbImage) {
    let (picture, bytes) = read_picture(file, region).expect("the picture can be read");
    let format = match picture.format {
        PictureFormat::Png => ImageFormat::Png,
        PictureFormat::Jpeg => ImageFormat::Jpeg,
        other => panic!("{other:?} was written"),
    };
    let shown =
        image::load_from_memory_with_format(&bytes, format).expect("what was written is a picture");
    assert_eq!(size(shown.width(), shown.height()), picture.size);
    (picture, shown.to_rgb8())
}

fn unreadable(file: &[u8], region: Option<Region>) -> Unreadable {
    match read_picture(file, region) {
        Err(PictureError::Unreadable(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

/// Whether two colours look the same. A JPEG changes each a little.
fn is_near(one: Rgb<u8>, other: Rgb<u8>) -> bool {
    one.0.iter().zip(other.0).all(|(a, b)| a.abs_diff(b) < 24)
}

#[test]
fn a_small_picture_of_each_format_keeps_its_size_and_its_colours() {
    for format in FORMATS {
        let (picture, shown) = read(&file(&marked(60, 40), format), None);
        assert_eq!(picture.original, size(60, 40), "{format:?}");
        assert_eq!(picture.size, size(60, 40), "{format:?}");
        assert_eq!(picture.format, PictureFormat::Png, "{format:?}");
        assert!(!picture.is_flawed, "{format:?}");
        assert!(is_near(*shown.get_pixel(5, 5), BLUE), "{format:?}");
        assert!(is_near(*shown.get_pixel(55, 5), RED), "{format:?}");
        assert!(is_near(*shown.get_pixel(5, 35), RED), "{format:?}");
    }
}

/// `jpeg` with a part that says how to turn it, and where the photo was taken.
fn with_hidden_data(jpeg: &[u8], orientation: u8) -> Vec<u8> {
    let mut data = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    data.extend([orientation, 0, 0, 0, 0, 0, 0]);
    data.extend(b"12 Example Street");
    let length = u16::try_from(data.len() + 2).expect("the part is short");
    let part = [b"\xff\xe1", length.to_be_bytes().as_slice(), &data].concat();
    [&jpeg[..2], &part, &jpeg[2..]].concat()
}

#[test]
fn a_photo_is_turned_upright_and_its_hidden_data_is_gone() {
    let jpeg = file(&marked(64, 32), ImageFormat::Jpeg);
    // Where the blue quarter is to be seen, by the orientation's number.
    for (orientation, upright, left, top) in [
        (1, size(64, 32), true, true),
        (2, size(64, 32), false, true),
        (3, size(64, 32), false, false),
        (4, size(64, 32), true, false),
        (5, size(32, 64), true, true),
        (6, size(32, 64), false, true),
        (7, size(32, 64), false, false),
        (8, size(32, 64), true, false),
    ] {
        let photo = with_hidden_data(&jpeg, orientation);
        let (picture, shown) = read(&photo, None);
        assert_eq!(picture.original, upright, "{orientation}");
        assert_eq!(picture.size, upright, "{orientation}");
        let x = if left { 6 } else { upright.width - 6 };
        let y = if top { 6 } else { upright.height - 6 };
        assert!(is_near(*shown.get_pixel(x, y), BLUE), "{orientation}");
        let opposite = shown.get_pixel(upright.width - x, upright.height - y);
        assert!(is_near(*opposite, RED), "{orientation}");
        let (_, bytes) = read_picture(&photo, None).unwrap();
        let holds = |words: &[u8]| bytes.windows(words.len()).any(|part| part == words);
        assert!(
            !holds(b"Example Street") && !holds(b"Exif"),
            "{orientation}"
        );
    }
}

#[test]
fn a_large_picture_is_shrunk_and_a_region_of_it_is_not() {
    // Lines one pixel wide, which are gone once the picture is half as wide.
    let lines = RgbImage::from_fn(3136, 40, |x, _| Rgb([if x % 2 == 0 { 0 } else { 255 }; 3]));
    let png = file(&lines.into(), ImageFormat::Png);
    let (picture, shown) = read(&png, None);
    assert_eq!(picture.original, size(3136, 40));
    assert_eq!(picture.size, size(1568, 20));
    assert!(is_near(*shown.get_pixel(700, 10), Rgb([128; 3])));

    let region = Region {
        x: 1000,
        y: 5,
        width: 30,
        height: 10,
    };
    let (picture, shown) = read(&png, Some(region));
    assert_eq!(picture.original, size(3136, 40));
    assert_eq!(picture.size, size(60, 20));
    let first: Vec<u8> = shown.pixels().take(4).map(|pixel| pixel.0[0]).collect();
    assert_eq!(first, [0, 255, 0, 255]);
}

#[test]
fn a_region_beyond_the_picture_names_the_size_it_was_shown_at() {
    let png = file(&marked(3136, 40), ImageFormat::Png);
    let region = Region {
        x: 1568,
        y: 0,
        width: 10,
        height: 10,
    };
    let shown = size(1568, 20);
    assert_eq!(
        unreadable(&png, Some(region)),
        Unreadable::EmptyRegion { shown }
    );
}

/// Pixels with no pattern, so that a PNG of them is large.
fn noise(width: u32, height: u32) -> impl Iterator<Item = [u8; 3]> {
    let mut state = 1_u32;
    (0..width * height).map(move |_| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [red, green, blue, _] = (state >> 7).to_ne_bytes();
        [red, green, blue]
    })
}

#[test]
fn a_picture_whose_png_is_over_500_kb_becomes_a_jpeg_on_white() {
    let mut pixels = noise(500, 400);
    let mut picture = RgbaImage::from_fn(500, 400, |_, _| {
        let [red, green, blue] = pixels.next().unwrap();
        Rgba([red, green, blue, 255])
    });
    for y in 0..32 {
        for x in 0..32 {
            picture.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            picture.put_pixel(x + 32, y, Rgba([0, 0, 0, 127]));
        }
    }
    let (picture, shown) = read(&file(&picture.into(), ImageFormat::Png), None);
    assert_eq!(picture.format, PictureFormat::Jpeg);
    assert!(is_near(*shown.get_pixel(12, 12), Rgb([255; 3])));
    assert!(is_near(*shown.get_pixel(44, 12), Rgb([128; 3])));
}

/// What is written for `picture`, with how clear each pixel is.
fn read_with_alpha(picture: &DynamicImage) -> RgbaImage {
    let png = file(picture, ImageFormat::Png);
    let (_, bytes) = read_picture(&png, None).expect("the picture can be read");
    let shown = image::load_from_memory(&bytes).expect("what was written is a picture");
    shown.to_rgba8()
}

#[test]
fn a_shrunk_picture_keeps_its_colours_where_it_borders_on_clear_pixels() {
    let logo = Rgba([250, 120, 10, 255]);
    let picture = RgbaImage::from_fn(3136, 40, |x, _| if x % 7 < 4 { logo } else { Rgba([0; 4]) });
    let shown = read_with_alpha(&picture.into());
    let half_clear = |pixel: &&Rgba<u8>| (30..=225).contains(&pixel.0[3]);
    assert!(shown.pixels().filter(half_clear).count() > 1000);
    for pixel in shown.pixels().filter(|pixel| pixel.0[3] >= 30) {
        for (colour, wanted) in pixel.0.iter().zip(logo.0).take(3) {
            assert!(colour.abs_diff(wanted) < 12, "{pixel:?}");
        }
    }
}

#[test]
fn clear_pixels_stay_clear_in_a_png_and_lose_the_colour_nobody_saw() {
    let picture = RgbaImage::from_pixel(8, 8, Rgba([9, 9, 9, 0]));
    let shown = read_with_alpha(&picture.into());
    assert!(shown.pixels().all(|pixel| pixel.0 == [0; 4]));
}

/// The first part of a PNG of this size, and no pixels.
fn png_header(width: u32, height: u32, bits: u8) -> Vec<u8> {
    let mut part = b"IHDR".to_vec();
    part.extend(width.to_be_bytes());
    part.extend(height.to_be_bytes());
    part.extend([bits, 6, 0, 0, 0]);
    let mut check = u32::MAX;
    for &byte in &part {
        check ^= u32::from(byte);
        for _ in 0..8 {
            check = if check & 1 == 1 {
                check >> 1 ^ 0xEDB8_8320
            } else {
                check >> 1
            };
        }
    }
    let start = b"\x89PNG\r\n\x1a\n\0\0\0\x0d".as_slice();
    let pixels = b"\0\0\0\x04IDAT\0\0\0\0\0\0\0\0".as_slice();
    [start, &part, &(!check).to_be_bytes(), pixels].concat()
}

#[test]
fn a_picture_with_too_many_pixels_is_refused_by_the_size_it_gives() {
    for (width, height) in [(19_000, 19_000), (10_001, 10_000), (20_001, 1), (1, 20_001)] {
        let size = size(width, height);
        let reason = unreadable(&png_header(width, height, 8), None);
        assert_eq!(reason, Unreadable::TooLarge { size });
    }
    for (width, height) in [(10_000, 10_000), (20_000, 1)] {
        let reason = unreadable(&png_header(width, height, 8), None);
        assert!(matches!(reason, Unreadable::Damaged { .. }), "{reason:?}");
    }
}

#[test]
fn a_picture_whose_pixels_need_too_much_memory_says_so_before_it_takes_any() {
    let read = read_picture(&png_header(10_000, 10_000, 16), None);
    assert_eq!(read, Err(PictureError::OutOfMemory));
}

#[test]
fn a_picture_that_was_cut_short_is_damaged_and_no_half_is_shown() {
    let mut pixels = noise(90, 60);
    let picture = RgbImage::from_fn(90, 60, |_, _| Rgb(pixels.next().unwrap())).into();
    for format in FORMATS {
        let whole = file(&picture, format);
        for part in [whole.len() / 2, whole.len() * 9 / 10] {
            let reason = unreadable(&whole[..part], None);
            assert!(
                matches!(reason, Unreadable::Damaged { .. }),
                "{format:?} {reason:?}"
            );
        }
    }
}

#[test]
fn a_jpeg_with_a_gap_in_the_middle_is_read_and_said_to_have_one() {
    let mut pixels = noise(90, 60);
    let picture = RgbImage::from_fn(90, 60, |_, _| Rgb(pixels.next().unwrap()));
    let mut jpeg = file(&picture.clone().into(), ImageFormat::Jpeg);
    assert!(!read(&jpeg, None).0.is_flawed);
    let grey = DynamicImage::from(picture).to_luma8().into();
    assert!(!read(&file(&grey, ImageFormat::Jpeg), None).0.is_flawed);

    let middle = jpeg.len() / 2;
    jpeg.drain(middle..middle * 5 / 4);
    let (picture, _) = read(&jpeg, None);
    assert!(picture.is_flawed);
    assert_eq!(picture.size, size(90, 60));
}

#[test]
fn a_kind_of_jpeg_the_decoder_does_not_know_is_not_called_damaged() {
    let mut jpeg = file(&marked(16, 16), ImageFormat::Jpeg);
    let frame = jpeg.windows(2).position(|pair| pair == b"\xff\xc0");
    // The number of a frame packed with arithmetic coding.
    jpeg[frame.unwrap() + 1] = 0xC9;
    let reason = unreadable(&jpeg, None);
    assert!(
        matches!(reason, Unreadable::Unsupported { .. }),
        "{reason:?}"
    );
}

#[test]
fn a_picture_with_a_side_of_no_pixels_is_damaged() {
    let whole = file(&marked(10, 10), ImageFormat::Gif);
    for (width, height) in [(0, 0), (0, 10), (10, 0)] {
        let mut gif = whole.clone();
        (gif[6], gif[8]) = (width, height);
        let reason = unreadable(&gif, None);
        assert!(matches!(reason, Unreadable::Damaged { .. }), "{reason:?}");
    }
}

#[test]
fn what_is_no_picture_is_named() {
    let kind = FileKind::Pdf;
    assert_eq!(
        unreadable(b"%PDF-1.7", None),
        Unreadable::NotAPicture { kind }
    );
}

/// A program that shrinks a picture by picking single pixels shows only the chosen ones here, and
/// one that weighs them all shows next to nothing of them.
#[test]
fn a_picture_made_to_show_another_once_it_is_shrunk_shows_itself() {
    let factor = 8;
    let hidden = RgbImage::from_fn(1568 * factor, 16 * factor, |x, y| {
        let is_picked = x % factor == factor / 2 && y % factor == factor / 2;
        let is_dark = x / factor / 16 % 2 == 0;
        Rgb([if is_picked && is_dark { 0 } else { 230 }; 3])
    });
    let mut jpeg = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut jpeg, 100);
    hidden.write_with_encoder(encoder).unwrap();
    let png = file(&hidden.into(), ImageFormat::Png);
    for file in [png, jpeg] {
        let (picture, shown) = read(&file, None);
        assert_eq!(picture.size, size(1568, 16));
        let darkest = shown.pixels().map(|pixel| pixel.0[0]).min().unwrap();
        assert!(darkest > 210, "{darkest}");
    }
}
