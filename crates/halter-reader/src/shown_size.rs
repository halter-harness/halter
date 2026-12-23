//! How large a picture is shown to a model, and which part of the original a region of that is.

use halter_core::file_reader::request::{PixelSize, Region};

/// The most pixels a side.
const MOST_SIDE: u32 = 1568;

/// The side of the squares in which providers count a picture's tokens.
const SQUARE: u32 = 28;

/// The most squares.
const MOST_SQUARES: u32 = 1568;

/// A side that is shrunk for sure, and long enough to give a shape exactly.
const LARGE_SIDE: u32 = 1_000_000;

/// The size at which a picture of `original` size is shown: the largest of its shape that no
/// provider shrinks again. A picture that is small enough keeps its size.
pub(crate) fn shown_size(original: PixelSize) -> PixelSize {
    let longer = original.width.max(original.height);
    let with_longer_side = |side: u32| PixelSize {
        width: scaled(original.width, side, longer).max(1),
        height: scaled(original.height, side, longer).max(1),
    };
    let sides: Vec<u32> = (1..=longer.min(MOST_SIDE)).collect();
    let fitting = sides.partition_point(|&side| squares(with_longer_side(side)) <= MOST_SQUARES);
    with_longer_side(u32::try_from(fitting).unwrap_or(MOST_SIDE))
}

/// The largest size at which something of this shape is shown, when it can be drawn at any size.
/// None when the shape has no area or no end.
pub(crate) fn largest_shown(width: f64, height: f64) -> Option<PixelSize> {
    let longer = width.max(height);
    if !(width > 0.0 && height > 0.0 && longer.is_finite()) {
        return None;
    }
    let side = |length: f64| whole_pixels((length / longer * f64::from(LARGE_SIDE)).round());
    Some(shown_size(PixelSize {
        width: side(width),
        height: side(height),
    }))
}

/// `length` without its fraction, and nothing when it is below zero.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a length out of range becomes the nearest one in it, as is wanted"
)]
pub(crate) fn whole_pixels(length: f64) -> u32 {
    length as u32
}

fn squares(size: PixelSize) -> u32 {
    size.width.div_ceil(SQUARE) * size.height.div_ceil(SQUARE)
}

/// `length` times `part` over `whole`, rounded to the nearest number.
fn scaled(length: u32, part: u32, whole: u32) -> u32 {
    let (length, part, whole) = (u64::from(length), u64::from(part), u64::from(whole));
    u32::try_from((length * part + whole / 2) / whole).unwrap_or(u32::MAX)
}

/// The part of the original that `region` of the shown picture covers, with every pixel it
/// touches. What lies beyond the picture is left out. None when nothing is left.
pub(crate) fn original_region(
    region: Region,
    shown: PixelSize,
    original: PixelSize,
) -> Option<Region> {
    let (x, width) = original_span(region.x, region.width, shown.width, original.width)?;
    let (y, height) = original_span(region.y, region.height, shown.height, original.height)?;
    Some(Region {
        x,
        y,
        width,
        height,
    })
}

/// The start and the length on a side of the original, for those on the same side as shown.
fn original_span(start: u32, length: u32, shown: u32, original: u32) -> Option<(u32, u32)> {
    let end = start.saturating_add(length).min(shown);
    if start >= end {
        return None;
    }
    let (shown, original) = (u64::from(shown), u64::from(original));
    let first = u64::from(start) * original / shown;
    let last = (u64::from(end) * original).div_ceil(shown);
    Some((
        u32::try_from(first).ok()?,
        u32::try_from(last - first).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> PixelSize {
        PixelSize { width, height }
    }

    #[test]
    fn a_picture_is_shown_as_large_as_both_limits_allow() {
        for (original, shown) in [
            (size(1, 1), size(1, 1)),
            (size(1092, 1092), size(1092, 1092)),
            (size(1568, 784), size(1568, 784)),
            // One square fewer than the limit on either side of it.
            (size(1108, 1108), size(1092, 1092)),
            (size(2880, 1800), size(1389, 868)),
            (size(1800, 2880), size(868, 1389)),
            (size(3136, 1568), size(1568, 784)),
            (size(20_000, 100), size(1568, 8)),
            (size(20_000, 1), size(1568, 1)),
        ] {
            assert_eq!(shown_size(original), shown, "{original}");
        }
    }

    #[test]
    fn a_shape_with_no_area_or_no_end_is_not_shown() {
        for (width, height) in [
            (0.0, 5.0),
            (5.0, 0.0),
            (-5.0, 5.0),
            (f64::INFINITY, 5.0),
            (f64::NAN, 5.0),
        ] {
            assert_eq!(largest_shown(width, height), None, "{width} by {height}");
        }
        assert_eq!(largest_shown(0.2, 0.1), Some(size(1568, 784)));
    }

    #[test]
    fn a_region_covers_every_original_pixel_it_touches_and_stops_at_the_edge() {
        let region = |x, y, width, height| Region {
            x,
            y,
            width,
            height,
        };
        let (shown, original) = (size(100, 50), size(250, 125));
        for (asked, covered) in [
            (region(0, 0, 100, 50), Some(region(0, 0, 250, 125))),
            (region(10, 20, 10, 10), Some(region(25, 50, 25, 25))),
            (region(1, 1, 1, 1), Some(region(2, 2, 3, 3))),
            (
                region(90, 40, u32::MAX, 500),
                Some(region(225, 100, 25, 25)),
            ),
            (region(100, 0, 10, 10), None),
            (region(0, 50, 10, 10), None),
            (region(10, 10, 0, 10), None),
            (region(10, 10, 10, 0), None),
        ] {
            assert_eq!(
                original_region(asked, shown, original),
                covered,
                "{asked:?}"
            );
        }
    }
}
