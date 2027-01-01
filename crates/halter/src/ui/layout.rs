//! How much of the conversation the screen shows, and how closely it is spaced.

/// How much of the work the conversation shows. Ctrl+O steps through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum View {
    /// A title for each part of the work, with its steps closed inside.
    #[default]
    Summary,
    /// The titles, with one row for each step under them.
    Steps,
    /// Everything: output as the model got it, and whole diffs.
    Full,
}

impl View {
    /// The view Ctrl+O goes to from this one: each shows more than the one before it, and after the
    /// last comes the first.
    pub(crate) fn next(self) -> View {
        match self {
            View::Summary => View::Steps,
            View::Steps => View::Full,
            View::Full => View::Summary,
        }
    }

    /// The view's name, as `/view` and the settings file write it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            View::Summary => "summary",
            View::Steps => "steps",
            View::Full => "full",
        }
    }
}

/// Whether something in the conversation that opens shows what is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Detail {
    /// It is one row.
    Closed,
    /// What is in it stands below that row.
    Open,
}

impl Detail {
    /// The other one.
    pub(crate) fn turned(self) -> Detail {
        match self {
            Detail::Closed => Detail::Open,
            Detail::Open => Detail::Closed,
        }
    }
}

/// A row in the conversation that opens and closes what is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Heading {
    /// The title of the part of the work that starts with this item.
    Part(usize),
    /// The row that commands which only looked at the project share, of which this item is the first.
    Reads(usize),
    /// The step that is this item.
    Step(usize),
}

impl Heading {
    /// The index of its item in the conversation.
    pub(crate) fn item(self) -> usize {
        match self {
            Heading::Part(item) | Heading::Reads(item) | Heading::Step(item) => item,
        }
    }
}

/// How much empty space parts the screen's pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spacing {
    /// An empty row around the prompt, what was said, the titles that show steps and the writing area.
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
    /// How much of the work shows.
    pub(crate) view: View,
    /// How much empty space parts them.
    pub(crate) spacing: Spacing,
    /// How the newest picture is opened, or none where it can't be, as on paper.
    pub(crate) picture_hint: Option<PictureHint>,
    /// The key that opens the newest page, or none where no key works, as on paper.
    pub(crate) page_key: Option<&'static str>,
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
            [View::Summary, View::Steps, View::Full, View::Summary]
        );
    }

    #[test]
    fn a_window_under_24_rows_is_spaced_compactly() {
        assert_eq!(Spacing::for_rows(23), Spacing::Compact);
        assert_eq!(Spacing::for_rows(24), Spacing::Roomy);
    }
}
