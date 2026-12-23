//! Tells which words of a PDF's page nobody can see on it.

use hayro::RenderCache;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, Rect};
use image::{Rgb, RgbImage};

use crate::page_letters::Letter;
use crate::page_text::Word;
use crate::pdf_page::draw;
use crate::shown_size::whole_pixels;
use halter_core::file_reader::request::PixelSize;

/// How many pixels a point of the page is drawn with, which shows print of 5 points, and the most
/// pixels a side.
const USUAL_SCALE: f64 = 1.4;
const MOST_SIDE: f64 = 4000.0;

/// A word that is less than this many points across is too small to be seen.
const LEAST_ACROSS: f64 = 1.0;

/// How much more red, green or blue one pixel in a word's place must have than another, of 255.
/// Light grey print on white is well over it.
const LEAST_CONTRAST: u8 = 20;

/// So many characters in a row with nothing to be seen where they stand are hidden, also when they
/// touch others that are seen. Fewer can be accents and dots.
const LEAST_HIDDEN: usize = 3;

/// The most characters one shape on the page can say. The file itself says what each shape stands
/// for, and a dot could stand for a whole sentence. Honest ones join a few letters or a short word.
const MOST_IN_A_SHAPE: usize = 8;

/// What is to be seen where a word stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sight {
    /// Something. It need not be the word: a photo over it is ink too.
    Ink,
    /// Nothing, or too little to tell what it is.
    Nothing,
    /// Nothing, since the word runs beyond the edges of the page, as long lines do in honest files.
    BeyondPage,
    /// Nothing here, where the font has no shape for the letters. Another program may show them.
    NoShape,
}

/// A page as it is seen.
pub(crate) struct PageInk {
    drawn: RgbImage,
    scale: f64,
}

impl PageInk {
    /// Draws `page`.
    pub(crate) fn of<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>) -> PageInk {
        let (width, height) = page.render_dimensions();
        let (size, scale) = drawn_size(width.into(), height.into());
        let place = Affine::scale(scale) * page.initial_transform(true).to_kurbo();
        let (drawn, _) = draw(page, size, place, cache);
        PageInk { drawn, scale }
    }

    /// Says of each word what is to be seen of it. A word that is seen only in part is split.
    pub(crate) fn sort<'l>(&self, words: Vec<Word<'l>>) -> Vec<(Word<'l>, Sight)> {
        let mut sorted = Vec::with_capacity(words.len());
        for mut word in words {
            while let Some(end) = self.end_of_even_part(&word.letters) {
                let rest = word.split_off(end);
                let sight = self.at(&word.letters);
                sorted.push((word, sight));
                word = rest;
            }
            let sight = self.at(&word.letters);
            sorted.push((word, sight));
        }
        sorted
    }

    /// Where the part ends that is seen as a whole, or hidden as a whole, at the start of
    /// `letters`. None when that is all of them.
    fn end_of_even_part(&self, letters: &[&Letter]) -> Option<usize> {
        let is_seen = |letter: &&Letter| !says_too_much(letter) && self.has_ink(letter.area);
        let seen: Vec<bool> = letters.iter().map(is_seen).collect();
        let mut start = 0;
        for part in seen.chunk_by(|one, other| one == other) {
            let end = start + part.len();
            let texts = letters[start..end].iter().map(|it| &it.text);
            let characters: usize = texts.map(|text| text.chars().count()).sum();
            if !part[0] && characters >= LEAST_HIDDEN {
                let end = if start == 0 { end } else { start };
                return (end < letters.len()).then_some(end);
            }
            start = end;
        }
        None
    }

    /// What is to be seen where `letters` stand.
    fn at(&self, letters: &[&Letter]) -> Sight {
        let (width, height) = self.drawn.dimensions();
        let (right, bottom) = (
            f64::from(width) / self.scale,
            f64::from(height) / self.scale,
        );
        let is_beyond = |letter: &&Letter| {
            let area = letter.area;
            area.x1 <= 0.0 || area.y1 <= 0.0 || area.x0 >= right || area.y0 >= bottom
        };
        let honest = letters.iter().filter(|letter| !says_too_much(letter));
        let Some(area) = honest
            .map(|it| it.area)
            .reduce(|one, other| one.union(other))
        else {
            return Sight::Nothing;
        };
        let is_large_enough = area.width().min(area.height()) >= LEAST_ACROSS;
        if is_large_enough && self.has_ink(area) {
            Sight::Ink
        } else if letters.iter().any(is_beyond) {
            Sight::BeyondPage
        } else if letters.iter().all(|it| it.lacks_shape) {
            Sight::NoShape
        } else {
            Sight::Nothing
        }
    }

    /// Whether the pixels in `area` of the page differ enough for something to be seen there.
    fn has_ink(&self, area: Rect) -> bool {
        let place = area.scale_from_origin(self.scale);
        let (width, height) = self.drawn.dimensions();
        let across = whole_pixels(place.x0)..whole_pixels(place.x1.ceil()).min(width);
        let down = whole_pixels(place.y0)..whole_pixels(place.y1.ceil()).min(height);
        let (mut least, mut most) = ([u8::MAX; 3], [0; 3]);
        for y in down {
            for x in across.clone() {
                let Rgb(pixel) = *self.drawn.get_pixel(x, y);
                for (colour, value) in pixel.into_iter().enumerate() {
                    least[colour] = least[colour].min(value);
                    most[colour] = most[colour].max(value);
                    if most[colour] - least[colour] >= LEAST_CONTRAST {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// The pixels in which a page of `width` by `height` points is drawn, and how many each point gets.
fn drawn_size(width: f64, height: f64) -> (PixelSize, f64) {
    let scale = USUAL_SCALE.min(MOST_SIDE / width.max(height));
    // A page can be thinner than a pixel.
    let pixels = |length: f64| whole_pixels(length * scale).max(1);
    let size = PixelSize {
        width: pixels(width),
        height: pixels(height),
    };
    (size, scale)
}

fn says_too_much(letter: &Letter) -> bool {
    letter.text.chars().nth(MOST_IN_A_SHAPE).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_drawn_large_enough_for_small_print_and_no_side_is_too_long() {
        for (page, pixels, scale) in [
            ((600.0, 800.0), (840, 1120), 1.4),
            ((1000.0, 8000.0), (500, 4000), 0.5),
            ((8000.0, 1.0), (4000, 1), 0.5),
        ] {
            let size = PixelSize {
                width: pixels.0,
                height: pixels.1,
            };
            assert_eq!(drawn_size(page.0, page.1), (size, scale));
        }
    }
}
