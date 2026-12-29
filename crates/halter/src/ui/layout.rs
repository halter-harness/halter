//! How much of the conversation the screen shows, and how closely it is spaced.

/// How much of each step the conversation shows. Ctrl+O steps through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum View {
    /// One line for each step, so a long run fits on a few screens.
    Outline,
    /// Each step's heading and status, with details closed until opened.
    #[default]
    Folded,
    /// Everything: output as the model got it, and whole diffs.
    Full,
}

impl View {
    /// The view Ctrl+O goes to from this one: from the folded steps to everything, from there
    /// to one line each, and back.
    pub(crate) fn next(self) -> View {
        match self {
            View::Folded => View::Full,
            View::Full => View::Outline,
            View::Outline => View::Folded,
        }
    }

    /// The view's name, as the status line gives it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            View::Outline => "outline",
            View::Folded => "folded",
            View::Full => "full",
        }
    }
}

/// How much empty space parts the screen's pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spacing {
    /// An empty row between steps and around the prompt and the writing area.
    Roomy,
    /// No empty rows but the ones between prompts, for a small window.
    Compact,
}

/// Windows with fewer rows than this are spaced compactly, since the empty rows would take
/// too much of them.
const ROOMY_FROM_ROWS: u16 = 24;

impl Spacing {
    /// The spacing for a window `rows` high.
    pub(crate) fn for_rows(rows: u16) -> Spacing {
        if rows < ROOMY_FROM_ROWS {
            Spacing::Compact
        } else {
            Spacing::Roomy
        }
    }

    /// The empty rows of padding inside a panel, above and below its text.
    pub(crate) fn padding(self) -> u16 {
        match self {
            Spacing::Roomy => 1,
            Spacing::Compact => 0,
        }
    }
}

/// The view and the spacing the conversation is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    /// How much of each step shows.
    pub(crate) view: View,
    /// How much empty space parts the steps.
    pub(crate) spacing: Spacing,
    /// How the newest picture is opened, or none where it can't be, as on paper.
    pub(crate) picture_hint: Option<PictureHint>,
}

/// How the newest picture is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureHint {
    /// The key that opens it.
    pub(crate) key: &'static str,
    /// Whether a click does that too.
    pub(crate) clicks: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_o_steps_through_all_three_views_and_back() {
        let mut seen = vec![View::default()];
        for _ in 0..3 {
            seen.push(seen.last().unwrap().next());
        }

        assert_eq!(
            seen,
            [View::Folded, View::Full, View::Outline, View::Folded]
        );
    }

    #[test]
    fn a_window_under_24_rows_is_spaced_compactly() {
        assert_eq!(Spacing::for_rows(23), Spacing::Compact);
        assert_eq!(Spacing::for_rows(24), Spacing::Roomy);
    }
}
