//! The colours of the terminal UI and the marks it draws with.

use ratatui::style::Color;

/// Every colour the screen uses, by what it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Theme {
    /// The window's background.
    pub(crate) background: Color,
    /// Halter's replies, the user's prompt and commands.
    pub(crate) text: Color,
    /// Secondary facts, such as the folder and the model in the header.
    pub(crate) quiet: Color,
    /// Key hints, units and the words around a number.
    pub(crate) faint: Color,
    /// The user, and waiting: the prompt's band and the writing bar while Halter works.
    pub(crate) amber: Color,
    /// Halter: its marks on the rail and a running step.
    pub(crate) teal: Color,
    /// Passed and go: a warm cache and the writing bar on the user's turn.
    pub(crate) green: Color,
    /// Failed and stop: a cold cache.
    pub(crate) red: Color,
    /// Names from code inside a reply.
    pub(crate) sand: Color,
    /// The line that ties one prompt's steps together, and the start table's rules.
    pub(crate) rail: Color,
    /// The fill behind the user's prompt.
    pub(crate) band_fill: Color,
    /// The fill behind the writing area.
    pub(crate) writing_fill: Color,
    /// The fill behind the chosen row of a list.
    pub(crate) chosen_fill: Color,
    /// The fill behind a line an edit took out.
    pub(crate) removed_fill: Color,
    /// The fill behind a line an edit put in.
    pub(crate) added_fill: Color,
}

/// The dark theme: ink with a little green in it, so long sessions stay easy on the eyes.
pub(crate) const DARK: Theme = Theme {
    background: rgb(0x14, 0x18, 0x1b),
    text: rgb(0xdd, 0xe3, 0xe1),
    quiet: rgb(0xa3, 0xb0, 0xb1),
    faint: rgb(0x7f, 0x8e, 0x91),
    amber: rgb(0xe6, 0xb0, 0x66),
    teal: rgb(0x63, 0xc7, 0xb8),
    green: rgb(0x94, 0xcf, 0x8f),
    red: rgb(0xf0, 0x8f, 0x7d),
    sand: rgb(0xd8, 0xc7, 0xa0),
    rail: rgb(0x4a, 0x5b, 0x65),
    band_fill: rgb(0x27, 0x21, 0x17),
    writing_fill: rgb(0x1c, 0x23, 0x28),
    chosen_fill: rgb(0x27, 0x31, 0x38),
    removed_fill: rgb(0x30, 0x1d, 0x1b),
    added_fill: rgb(0x17, 0x29, 0x1f),
};

const fn rgb(red: u8, green: u8, blue: u8) -> Color {
    Color::Rgb(red, green, blue)
}

/// The marks the screen draws with. Each is one column wide in common terminal fonts.
pub(crate) mod marks {
    /// The bar on the left of the prompt's band and of the writing area.
    pub(crate) const BAR: &str = "┃";
    /// The rail that runs down one prompt's steps.
    pub(crate) const RAIL: &str = "│";
    /// The rail beside a step that is still running.
    pub(crate) const RAIL_RUNNING: &str = "┆";
    /// Halter's reply.
    pub(crate) const REPLY: &str = "●";
    /// A shell command.
    pub(crate) const COMMAND: &str = "$";
    /// A file edit.
    pub(crate) const EDIT: &str = "±";
    /// A notice from Halter itself, and a tool call that never ran.
    pub(crate) const NOTICE: &str = "!";
    /// A message the user added while a prompt ran.
    pub(crate) const MESSAGE: &str = "↳";
    /// A step that passed.
    pub(crate) const PASSED: &str = "✓";
    /// A step that failed.
    pub(crate) const FAILED: &str = "✗";
    /// Lines left out of a folded step.
    pub(crate) const FOLDED: &str = "…";
    /// Unchanged lines left out between two changes of a diff.
    pub(crate) const GAP: &str = "⋯";
    /// A line an edit took out. A true minus sign, the width of the plus.
    pub(crate) const REMOVED: &str = "−";
    /// A line an edit put in.
    pub(crate) const ADDED: &str = "+";
    /// The end of a prompt's rail.
    pub(crate) const END: &str = "╰─";
    /// The header's mark before Halter's name.
    pub(crate) const HALTER: &str = "◆";
    /// One cell of the context bar in the status line.
    pub(crate) const METER: &str = "━";
    /// Half a cell of the context bar, its left half lit.
    pub(crate) const METER_HALF: &str = "╸";
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The contrast of two colours by the WCAG 2 formula, from 1 to 21.
    fn contrast(one: Color, other: Color) -> f64 {
        let (a, b) = (luminance(one), luminance(other));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn luminance(color: Color) -> f64 {
        let Color::Rgb(red, green, blue) = color else {
            panic!("the theme holds only RGB colours: {color:?}");
        };
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    #[test]
    fn the_contrast_formula_gives_the_known_values() {
        assert!((contrast(rgb(0, 0, 0), rgb(255, 255, 255)) - 21.0).abs() < 1e-9);
        assert!((contrast(DARK.text, DARK.background) - 13.7).abs() < 0.05);
    }

    #[test]
    fn every_text_colour_reads_on_every_fill_it_sits_on() {
        let theme = DARK;
        let fills = [
            theme.background,
            theme.band_fill,
            theme.writing_fill,
            theme.removed_fill,
            theme.added_fill,
        ];
        let texts = [
            theme.text,
            theme.quiet,
            theme.faint,
            theme.amber,
            theme.teal,
            theme.green,
            theme.red,
            theme.sand,
        ];
        for fill in fills {
            for text in texts {
                let ratio = contrast(text, fill);
                assert!(ratio >= 4.5, "{text:?} on {fill:?} is {ratio:.2} to 1");
            }
        }
    }

    #[test]
    fn the_chosen_rows_text_reads_on_its_fill() {
        let theme = DARK;
        for text in [theme.text, theme.quiet] {
            let ratio = contrast(text, theme.chosen_fill);
            assert!(
                ratio >= 4.5,
                "{text:?} on the chosen fill is {ratio:.2} to 1"
            );
        }
    }
}
