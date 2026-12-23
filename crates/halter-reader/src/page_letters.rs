//! Finds the letters of a PDF's page and where each one stands.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use halter_core::unseen_characters::is_unseen;
use hayro::hayro_interpret::font::{FontData, Glyph, GlyphRun, StandardFont};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, InterpreterWarning, SoftMask, interpret_page,
};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, BezPath, Point, Rect, Vec2};

/// The height of a font's square in the units its letters are drawn in.
const EM: f64 = 1000.0;

/// How high a capital letter is in them, about, and how wide a letter counts as when its font
/// doesn't say.
const CAPITAL: f64 = 700.0;
const USUAL_WIDTH: f64 = 500.0;

/// What stands for a letter with no name.
const NO_NAME: char = char::REPLACEMENT_CHARACTER;

/// How near two letters are when one is drawn over the other, as a part of the font's height.
const SAME_PLACE: f64 = 0.1;

/// One letter as it stands on the page, where y grows downwards.
pub(crate) struct Letter {
    /// What it says. A few letters joined into one shape are apart here.
    pub(crate) text: String,
    /// Where it starts and where the next one is expected.
    pub(crate) start: Point,
    pub(crate) end: Point,
    /// Which way is up for it, as long as the font is high.
    pub(crate) up: Vec2,
    /// What it covers.
    pub(crate) area: Rect,
    /// Whether it is meant to be seen and Halter has no shape for it, since the file leaves its font
    /// out. Another program may have that font. A letter that the file's own font leaves blank is
    /// blank everywhere.
    pub(crate) lacks_shape: bool,
}

/// What a page shows.
#[derive(Default)]
pub(crate) struct PageLetters {
    /// In the order in which the file draws them.
    pub(crate) letters: Vec<Letter>,
    /// Whether it shows a picture or a drawing too.
    has_drawing: bool,
    /// Whether a font could not be read, so that letters are missing or wrong.
    has_broken_font: bool,
    /// Whether each shape that was looked at is lacking, since looking takes most of the time.
    lacking_shapes: HashMap<u128, bool>,
}

impl PageLetters {
    /// Whether the page is to be looked at, since its text says too little: it has a picture and no
    /// letters, a font of it can't be read, or more than a tenth of its letters have no name.
    pub(crate) fn is_better_seen(&self) -> bool {
        let seen = self.letters.iter().filter(|it| !it.text.trim().is_empty());
        let (all, nameless) = seen.fold((0, 0), |(all, nameless), letter| {
            let is_nameless = letter.text.contains(NO_NAME);
            (all + 1, nameless + usize::from(is_nameless))
        });
        self.has_broken_font || (all == 0 && self.has_drawing) || nameless * 10 > all
    }

    /// Whether `run` is what was found last, drawn a second time in the same place. That is how
    /// some files make letters bold.
    fn has_just_found(&self, run: &[Letter]) -> bool {
        let before = self.letters.len().checked_sub(run.len());
        before.is_some_and(|before| {
            self.letters[before..].iter().zip(run).all(|(one, other)| {
                let distance = one.start.distance(other.start);
                one.text == other.text && distance <= SAME_PLACE * other.up.hypot()
            })
        })
    }

    fn lacks_shape(&mut self, glyph: &Glyph<'_>) -> bool {
        let Glyph::Outline(letter) = glyph else {
            return false;
        };
        let known = self.lacking_shapes.entry(letter.identifier().glyph_key());
        *known.or_insert_with(|| {
            // Of a font of the oldest kind it isn't known where it comes from.
            let may_be_left_out = letter
                .font_data()
                .is_none_or(|font| is_substitute(&font.data));
            may_be_left_out && letter.outline().elements().is_empty()
        })
    }
}

/// The letters of `page`, those that nobody can see on it included.
pub(crate) fn page_letters<'a>(page: &'a Page<'a>, cache: &InterpreterCache<'a>) -> PageLetters {
    let (width, height) = page.render_dimensions();
    let has_broken_font = Arc::new(AtomicBool::new(false));
    let told = Arc::clone(&has_broken_font);
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| {
            if matches!(warning, InterpreterWarning::UnsupportedFont) {
                told.store(true, Ordering::Relaxed);
            }
        }),
        ..InterpreterSettings::default()
    };
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, width.into(), height.into()),
        cache,
        page.xref(),
        settings,
    );
    let mut found = PageLetters::default();
    interpret_page(page, &mut context, &mut found);
    found.has_broken_font = has_broken_font.load(Ordering::Relaxed);
    found
}

impl Device<'_> for PageLetters {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, mode: &DrawMode) {
        let is_meant_to_be_seen = !matches!(mode, DrawMode::Invisible);
        let is_stretched = is_stretched(run);
        let run: Vec<Letter> = run
            .glyphs()
            .iter()
            .filter_map(|glyph| {
                let place = props.transform * glyph.transform();
                let across = match run.writing_mode() {
                    WritingMode::Vertical => Across::DownThePage,
                    WritingMode::Horizontal if is_stretched => Across::Stretched,
                    WritingMode::Horizontal => Across::AsPlaced,
                };
                let mut letter = letter(glyph, place, across)?;
                letter.lacks_shape = is_meant_to_be_seen && self.lacks_shape(glyph);
                Some(letter)
            })
            .collect();
        if !self.has_just_found(&run) {
            self.letters.extend(run);
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {
        self.has_drawing = true;
    }

    fn draw_image(&mut self, _: Image<'_, '_>, _: ImageDrawProps<'_>) {
        self.has_drawing = true;
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'_>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// Whether the font `data` is one that stands in for fonts which a file leaves out.
fn is_substitute(data: &FontData) -> bool {
    use StandardFont as Font;
    let substitutes = [
        Font::Helvetica,
        Font::HelveticaBold,
        Font::HelveticaOblique,
        Font::HelveticaBoldOblique,
        Font::Courier,
        Font::CourierBold,
        Font::CourierOblique,
        Font::CourierBoldOblique,
        Font::TimesRoman,
        Font::TimesBold,
        Font::TimesItalic,
        Font::TimesBoldItalic,
    ];
    let data = data.as_ref().as_ref();
    let mut substitutes = substitutes.iter().map(|font| font.get_font_data().0);
    substitutes.any(|substitute| substitute.as_ref().as_ref() == data)
}

/// How to get from a letter to the next one.
#[derive(Clone, Copy)]
enum Across {
    /// By its width, turned and scaled as the letter is.
    AsPlaced,
    /// By its width, which the shape was stretched to and must not be stretched again.
    Stretched,
    /// By its height.
    DownThePage,
}

/// Whether the letters of `run` come from another font than the one the file names, each made wider
/// or narrower to fit. A file that asks for wider letters makes all of them wider alike.
fn is_stretched(run: &GlyphRun<'_, '_>) -> bool {
    let scales = run.glyphs().iter().map(|glyph| {
        let [a, b, ..] = glyph.transform().as_coeffs();
        a.hypot(b)
    });
    let least = scales.clone().fold(f64::INFINITY, f64::min);
    scales.fold(0.0, f64::max) > least * 1.01
}

/// The letter that `glyph` draws at `place`. None for one that says nothing, such as a mark that
/// turns the reading direction around.
fn letter(glyph: &Glyph<'_>, place: Affine, across: Across) -> Option<Letter> {
    let text = glyph.as_unicode().map_or(NO_NAME.into(), readable);
    if text.is_empty() {
        return None;
    }
    let start = place * Point::ZERO;
    let up = place * Point::new(0.0, EM) - start;
    let own_width = match glyph {
        Glyph::Outline(outline) => outline.advance_width(),
        Glyph::Type3(drawn) => drawn.advance_width(),
    };
    let own_width = own_width.map_or(USUAL_WIDTH, f64::from);
    let (end, width) = match across {
        Across::AsPlaced => (place * Point::new(own_width, 0.0), own_width),
        Across::Stretched => (start + up.turn_90() * own_width / EM, own_width),
        // Asian letters are as wide as they are high, and the file gives the height of a letter
        // only when it isn't the usual one.
        Across::DownThePage => (place * Point::new(0.0, -EM), EM),
    };
    Some(Letter {
        text,
        start,
        end,
        up,
        area: place.transform_rect_bbox(Rect::new(0.0, 0.0, width, CAPITAL)),
        lacks_shape: false,
    })
}

/// `name` in letters that a search finds: joined ones apart, none that a screen doesn't show or
/// that steers a terminal, and none that only its own font has a meaning for.
fn readable(name: BfString) -> String {
    let name = match name {
        BfString::Char(letter) => letter.to_string(),
        BfString::String(letters) => letters,
    };
    let mut readable = String::new();
    for letter in name.chars() {
        match letter {
            '\u{fb00}' => readable.push_str("ff"),
            '\u{fb01}' => readable.push_str("fi"),
            '\u{fb02}' => readable.push_str("fl"),
            '\u{fb03}' => readable.push_str("ffi"),
            '\u{fb04}' => readable.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => readable.push_str("st"),
            // A place where a word may be broken, which shows as a dash where it is.
            '\u{ad}' => readable.push('-'),
            '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}' => readable.push(NO_NAME),
            letter if letter.is_control() || letter.is_whitespace() => readable.push(' '),
            letter if is_unseen(letter) => {}
            letter => readable.push(letter),
        }
    }
    readable
}
