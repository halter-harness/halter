//! The colours of the terminal UI and the marks it draws with.

use ratatui::style::Color;

use crate::ui::background::Shade;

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

/// The light theme: the dark one's voices made deep enough to read on a pale grey-green.
pub(crate) const LIGHT: Theme = Theme {
    background: rgb(0xf3, 0xf5, 0xf2),
    text: rgb(0x1f, 0x28, 0x28),
    quiet: rgb(0x3f, 0x4b, 0x49),
    faint: rgb(0x56, 0x63, 0x60),
    amber: rgb(0x8a, 0x4f, 0x00),
    teal: rgb(0x0b, 0x66, 0x5b),
    green: rgb(0x28, 0x68, 0x2c),
    red: rgb(0xa8, 0x32, 0x1f),
    sand: rgb(0x6b, 0x4f, 0x10),
    rail: rgb(0xa9, 0xb6, 0xaf),
    band_fill: rgb(0xf4, 0xe8, 0xcf),
    writing_fill: rgb(0xe8, 0xec, 0xe8),
    chosen_fill: rgb(0xdb, 0xe2, 0xdd),
    removed_fill: rgb(0xf6, 0xdb, 0xd5),
    added_fill: rgb(0xd9, 0xec, 0xd5),
};

/// The terminal's own 16 colours, for a terminal that can't show the others. The library writes
/// them as the first 16 of the 256 indexed colours, which every 256-colour terminal shows as its
/// own. It has no fills,
/// since a fill from 16 colours rarely leaves the text on it readable, and leaves out blue and
/// yellow, one of which is hard to read on most of the terminal's own themes.
pub(crate) const TERMINAL: Theme = Theme {
    background: Color::Reset,
    text: Color::Reset,
    quiet: Color::Reset,
    faint: Color::DarkGray,
    amber: Color::Magenta,
    teal: Color::Cyan,
    green: Color::Green,
    red: Color::Red,
    sand: Color::Magenta,
    rail: Color::DarkGray,
    band_fill: Color::Reset,
    writing_fill: Color::Reset,
    chosen_fill: Color::Reset,
    removed_fill: Color::Reset,
    added_fill: Color::Reset,
};

/// No colour at all, for `NO_COLOR`. The marks and bold text carry the structure.
pub(crate) const PLAIN: Theme = Theme {
    background: Color::Reset,
    text: Color::Reset,
    quiet: Color::Reset,
    faint: Color::Reset,
    amber: Color::Reset,
    teal: Color::Reset,
    green: Color::Reset,
    red: Color::Reset,
    sand: Color::Reset,
    rail: Color::Reset,
    band_fill: Color::Reset,
    writing_fill: Color::Reset,
    chosen_fill: Color::Reset,
    removed_fill: Color::Reset,
    added_fill: Color::Reset,
};

/// How much colour the terminal shows, from what its environment says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ColourSupport {
    /// Any colour, as `COLORTERM=truecolor` or `24bit`, or a `TERM` with 256 colours, says.
    #[default]
    Full,
    /// Only the terminal's own 16 colours.
    Sixteen,
    /// None, because `NO_COLOR` is set.
    None,
}

impl ColourSupport {
    /// The support the variables `NO_COLOR`, `COLORTERM` and `TERM` describe. A `NO_COLOR` that
    /// is set and not empty turns colour off, as no-color.org asks. A `TERM` with 256 colours
    /// counts as every colour, since `COLORTERM` is often lost over ssh, sudo and tmux while
    /// nearly every such terminal shows any colour.
    pub(crate) fn from_environment(
        no_color: Option<&str>,
        colorterm: Option<&str>,
        term: Option<&str>,
    ) -> Self {
        if no_color.is_some_and(|value| !value.is_empty()) {
            ColourSupport::None
        } else if matches!(colorterm, Some("truecolor" | "24bit"))
            || term.is_some_and(|term| term.contains("256color"))
        {
            ColourSupport::Full
        } else {
            ColourSupport::Sixteen
        }
    }

    /// The colours to draw `chosen` in on this terminal, whose background is `background`.
    pub(crate) fn colours(self, chosen: ThemeName, background: Shade) -> Theme {
        match self {
            ColourSupport::Full => chosen.colours(background),
            ColourSupport::Sixteen => TERMINAL,
            ColourSupport::None => PLAIN,
        }
    }
}

/// Which of the themes the screen is drawn in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ThemeName {
    /// Dark or light, to match the terminal's background.
    #[default]
    Auto,
    /// Light text on dark ink.
    Dark,
    /// Dark text on a pale background.
    Light,
    /// The terminal's own 16 colours, with no fills.
    Terminal,
}

impl ThemeName {
    /// The theme's colours on a terminal whose background is `background`.
    pub(crate) fn colours(self, background: Shade) -> Theme {
        match self {
            ThemeName::Auto => match background {
                Shade::Dark => DARK,
                Shade::Light => LIGHT,
            },
            ThemeName::Dark => DARK,
            ThemeName::Light => LIGHT,
            ThemeName::Terminal => TERMINAL,
        }
    }

    /// The name /theme and ui.toml use.
    pub(crate) fn name(self) -> &'static str {
        match self {
            ThemeName::Auto => "auto",
            ThemeName::Dark => "dark",
            ThemeName::Light => "light",
            ThemeName::Terminal => "terminal",
        }
    }
}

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
    /// A part of the work that is over.
    pub(crate) const PART: &str = "▪";
    /// A part of the work that Halter is at.
    pub(crate) const PART_LIVE: &str = "◐";
    /// Halter's reply.
    pub(crate) const REPLY: &str = "●";
    /// A shell command.
    pub(crate) const COMMAND: &str = "$";
    /// A call to a tool that is no command and no edit, such as one of an MCP server.
    pub(crate) const TOOL: &str = "◇";
    /// The user's check of the work.
    pub(crate) const CHECK: &str = "◈";
    /// A picture or a PDF, which the model was shown.
    pub(crate) const PICTURE: &str = "◫";
    /// A page, which the user was shown.
    pub(crate) const PAGE: &str = "▤";
    /// Commands that only looked at the project, which share a row.
    pub(crate) const READS: &str = "≡";
    /// A file edit.
    pub(crate) const EDIT: &str = "±";
    /// A notice from Halter itself, and a tool call that never ran.
    pub(crate) const NOTICE: &str = "!";
    /// A message the user added while a prompt ran.
    pub(crate) const MESSAGE: &str = "↳";
    /// Before a model that is being downloaded.
    pub(crate) const LOADING: &str = "↓";
    /// What a rewind did.
    pub(crate) const REWOUND: &str = "↶";
    /// A step that passed.
    pub(crate) const PASSED: &str = "✓";
    /// A step that failed.
    pub(crate) const FAILED: &str = "✗";
    /// Text that goes on where it is cut.
    pub(crate) const FOLDED: &str = "…";
    /// Unchanged lines left out between two changes of a diff.
    pub(crate) const GAP: &str = "⋯";
    /// A line an edit took out. A true minus sign, the width of the plus.
    pub(crate) const REMOVED: &str = "−";
    /// A line an edit put in.
    pub(crate) const ADDED: &str = "+";
    /// One column of a line across a reply, such as the one under a table's headings.
    pub(crate) const RULE: &str = "─";
    /// The end of a prompt's rail.
    pub(crate) const END: &str = "╰─";
    /// The header's mark before Halter's name.
    pub(crate) const HALTER: &str = "◆";
    /// One cell of the context bar in the status line.
    pub(crate) const METER: &str = "━";
    /// Half a cell of the context bar, its left half lit.
    pub(crate) const METER_HALF: &str = "╸";
    /// The row of a full-screen list that the send key opens.
    pub(crate) const CHOSEN: &str = "❯";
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
        for theme in [DARK, LIGHT] {
            text_reads_on_every_fill(theme);
        }
    }

    fn text_reads_on_every_fill(theme: Theme) {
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
        for (theme, text) in [DARK, LIGHT]
            .into_iter()
            .flat_map(|theme| [(theme, theme.text), (theme, theme.quiet)])
        {
            let ratio = contrast(text, theme.chosen_fill);
            assert!(
                ratio >= 4.5,
                "{text:?} on the chosen fill is {ratio:.2} to 1"
            );
        }
    }

    #[test]
    fn no_color_turns_colour_off_and_truecolor_or_256_colours_get_every_colour() {
        let support = ColourSupport::from_environment;
        let wide = Some("xterm-256color");
        assert_eq!(
            support(Some("1"), Some("truecolor"), wide),
            ColourSupport::None
        );
        assert_eq!(
            support(Some(""), Some("truecolor"), None),
            ColourSupport::Full
        );
        assert_eq!(support(None, Some("24bit"), None), ColourSupport::Full);
        assert_eq!(support(None, None, wide), ColourSupport::Full);
        assert_eq!(
            support(None, Some("yes"), Some("xterm")),
            ColourSupport::Sixteen
        );
        assert_eq!(support(None, None, None), ColourSupport::Sixteen);
    }

    #[test]
    fn a_terminal_short_of_colours_draws_every_theme_in_what_it_has() {
        let themes = [
            ThemeName::Auto,
            ThemeName::Dark,
            ThemeName::Light,
            ThemeName::Terminal,
        ];
        for chosen in themes {
            for background in [Shade::Dark, Shade::Light] {
                assert_eq!(ColourSupport::Sixteen.colours(chosen, background), TERMINAL);
                assert_eq!(ColourSupport::None.colours(chosen, background), PLAIN);
                assert_eq!(
                    ColourSupport::Full.colours(chosen, background),
                    chosen.colours(background)
                );
            }
        }
    }

    #[test]
    fn auto_follows_the_background_and_the_others_keep_their_colours() {
        assert_eq!(ThemeName::Auto.colours(Shade::Dark), DARK);
        assert_eq!(ThemeName::Auto.colours(Shade::Light), LIGHT);
        assert_eq!(ThemeName::Dark.colours(Shade::Light), DARK);
        assert_eq!(ThemeName::Light.colours(Shade::Dark), LIGHT);
        assert_eq!(ThemeName::Terminal.colours(Shade::Light), TERMINAL);
    }
}
