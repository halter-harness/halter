//! Settles how each item of a conversation is drawn: in sight or closed away under the title of its
//! part, and with an empty row above it or without.

use std::collections::BTreeSet;

use halter_core::command_result::CommandVerdict;
use ratatui::text::Line;

use crate::ui::end_block::WorkResult;
use crate::ui::item_lines::{ItemLook, rail_row};
use crate::ui::layout::{Detail, Heading, Spacing, View};
use crate::ui::part_title::WIDE_FROM;
use crate::ui::read_rows::ShownReads;
use crate::ui::run_parts::{FailureNow, ShownFailure, ShownPart, ShownWork};
use crate::ui::state::Item;
use crate::ui::step_row::KnownOfCommand;
use crate::ui::theme::Theme;

/// The items with the parts they make, and what the user opened or closed by itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Arranged<'a> {
    /// The items.
    pub(crate) items: &'a [Item],
    /// The parts that they make, and what came of the work on each prompt.
    pub(crate) work: &'a ShownWork,
    /// What does not stand as the view has it.
    pub(crate) turned: &'a Turned,
}

/// What the user opened where the view has it closed, or the other way round.
#[derive(Debug, Clone, Default)]
pub(crate) struct Turned {
    steps: BTreeSet<usize>,
    /// The first item of each part.
    parts: BTreeSet<usize>,
    /// The first item of each row that commands share.
    reads: BTreeSet<usize>,
}

/// How one item is drawn.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shape<'a> {
    /// The title above it, when a part starts with it.
    pub(crate) title: Option<ShownTitle<'a>>,
    /// The row that it shares with the commands after it, when that starts with it and is in sight.
    pub(crate) reads: Option<ShownReadsRow<'a>>,
    /// What it stands under.
    pub(crate) place: StepPlace,
    /// Whether it is in sight, and not closed away under a title or in such a row.
    pub(crate) is_shown: bool,
    /// What parts it from what is above it.
    pub(crate) gap: Gap,
    /// Whether it stands further in than the titles do.
    pub(crate) is_inset: bool,
    /// Whether it shows what is in it.
    pub(crate) detail: Detail,
    /// What is known of its command besides what its step says.
    pub(crate) known: KnownOfCommand<'a>,
    /// Whether the newest output shows while its command runs.
    pub(crate) shows_live: bool,
    /// What came of the work on the prompt that ends with it.
    pub(crate) result: Option<&'a WorkResult>,
}

/// What a step stands under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepPlace {
    /// At most the title of its part.
    OnItsOwn,
    /// The row that it shares with other commands which only looked at the project.
    UnderReads,
}

/// The title of a part, where it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShownTitle<'a> {
    pub(crate) part: &'a ShownPart,
    /// What parts it from what is above it.
    pub(crate) gap: Gap,
    /// Whether it shows its steps.
    pub(crate) detail: Detail,
}

/// The row that some commands share, where it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShownReadsRow<'a> {
    pub(crate) reads: &'a ShownReads,
    /// What parts it from what is above it.
    pub(crate) gap: Gap,
    /// Whether it shows its commands.
    pub(crate) detail: Detail,
}

/// What parts two things in the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gap {
    /// Nothing.
    None,
    /// An empty row.
    Empty,
    /// A row with only the rail, which keeps the steps of one prompt together.
    Rail,
}

impl Gap {
    /// Its rows.
    pub(crate) fn rows(self, theme: &Theme) -> Vec<Line<'static>> {
        match self {
            Gap::None => Vec::new(),
            Gap::Empty => vec![Line::default()],
            Gap::Rail => vec![rail_row(theme)],
        }
    }

    /// A row with the rail where there is room for one.
    fn rail_if(is_wanted: bool, look: &ItemLook) -> Gap {
        if is_wanted && look.layout.spacing == Spacing::Roomy {
            Gap::Rail
        } else {
            Gap::None
        }
    }
}

impl Turned {
    /// Opens or closes what `heading` stands over.
    pub(crate) fn turn(&mut self, heading: Heading) {
        let (among, item) = match heading {
            Heading::Part(item) => (&mut self.parts, item),
            Heading::Reads(item) => (&mut self.reads, item),
            Heading::Step(item) => (&mut self.steps, item),
        };
        if !among.remove(&item) {
            among.insert(item);
        }
    }

    /// Forgets the item at `index`, which is gone.
    pub(crate) fn forget(&mut self, index: usize) {
        self.steps.remove(&index);
        self.parts.remove(&index);
        self.reads.remove(&index);
    }

    /// Whether what `heading` stands over is open in this `view`.
    pub(crate) fn detail_of(&self, heading: Heading, view: View) -> Detail {
        let titles = match view {
            View::Summary => Detail::Closed,
            View::Steps | View::Full => Detail::Open,
        };
        let steps = match view {
            View::Summary | View::Steps => Detail::Closed,
            View::Full => Detail::Open,
        };
        let (in_the_view, is_turned) = match heading {
            Heading::Part(item) => (titles, self.parts.contains(&item)),
            Heading::Reads(item) => (steps, self.reads.contains(&item)),
            Heading::Step(item) => (steps, self.steps.contains(&item)),
        };
        if is_turned {
            in_the_view.turned()
        } else {
            in_the_view
        }
    }
}

impl<'a> Arranged<'a> {
    /// The place among the parts of the one that the item at `index` is in, or none.
    fn part_of(&self, index: usize) -> Option<usize> {
        let after = self
            .work
            .parts
            .partition_point(|part| part.items.start <= index);
        let place = after.checked_sub(1)?;
        self.work.parts[place]
            .items
            .contains(&index)
            .then_some(place)
    }

    fn detail_of_part(&self, part: &ShownPart, view: View) -> Detail {
        let heading = Heading::Part(part.items.start);
        self.turned.detail_of(heading, view)
    }

    fn detail_of_reads(&self, reads: &ShownReads, view: View) -> Detail {
        let heading = Heading::Reads(reads.items.start);
        self.turned.detail_of(heading, view)
    }

    /// Whether `part` shows more than its title.
    fn is_tall(&self, part: &ShownPart, view: View) -> bool {
        self.detail_of_part(part, view) == Detail::Open || !part.in_sight.is_empty()
    }

    /// How the item at `index` is drawn for this `look`.
    pub(crate) fn shape(&self, index: usize, look: &ItemLook) -> Shape<'a> {
        let view = look.layout.view;
        let detail = self.turned.detail_of(Heading::Step(index), view);
        let changed = self.work.changed.get(&index);
        let Some(place) = self.part_of(index) else {
            let gap = match &self.items[index] {
                Item::Prompt { .. } if index > 0 => Gap::Empty,
                Item::Prompt { .. } => Gap::None,
                _ => Gap::rail_if(true, look),
            };
            return Shape {
                title: None,
                reads: None,
                place: StepPlace::OnItsOwn,
                is_shown: true,
                gap,
                is_inset: false,
                detail,
                known: KnownOfCommand {
                    failure: failed_alone(&self.items[index]),
                    changed,
                },
                shows_live: true,
                result: self.work.results.get(&index),
            };
        };
        let part = &self.work.parts[place];
        let of_the_part = self.detail_of_part(part, view);
        let is_open = of_the_part == Detail::Open;
        let before = if is_open {
            index
                .checked_sub(1)
                .filter(|before| *before >= part.items.start)
        } else {
            part.in_sight.range(..index).next_back().copied()
        };
        let reads = part.reads.iter().find(|reads| reads.items.contains(&index));
        let reads = reads.filter(|_| is_open);
        let of_the_reads = reads.map(|reads| self.detail_of_reads(reads, view));
        let is_shown = match of_the_reads {
            Some(detail) => detail == Detail::Open,
            None => is_open || part.in_sight.contains(&index),
        };
        let is_parted = before.is_some_and(|before| {
            view == View::Full || [before, index].iter().any(|at| is_text(&self.items[*at]))
        });
        let title = (index == part.items.start).then(|| ShownTitle {
            part,
            gap: self.gap_above_part(place, look),
            detail: of_the_part,
        });
        let row_above = reads.filter(|reads| reads.items.start == index);
        Shape {
            title,
            reads: row_above
                .zip(of_the_reads)
                .map(|(reads, detail)| ShownReadsRow {
                    reads,
                    gap: Gap::rail_if(is_parted, look),
                    detail,
                }),
            place: match reads {
                Some(_) => StepPlace::UnderReads,
                None => StepPlace::OnItsOwn,
            },
            is_shown,
            gap: Gap::rail_if(is_shown && is_parted && reads.is_none(), look),
            is_inset: look.width >= WIDE_FROM,
            detail,
            known: KnownOfCommand {
                failure: part.failures.get(&index),
                changed,
            },
            shows_live: is_open,
            result: None,
        }
    }

    /// What parts the title of the part at `place` from what is above it. Titles with nothing between
    /// them stand together.
    fn gap_above_part(&self, place: usize, look: &ItemLook) -> Gap {
        let start = self.work.parts[place].items.start;
        let above = place.checked_sub(1).map(|above| &self.work.parts[above]);
        let stands_below_a_title = above.is_some_and(|above| {
            above.items.end == start && !self.is_tall(above, look.layout.view)
        });
        Gap::rail_if(!stands_below_a_title, look)
    }

    /// What parts the row that waits for the model from the last item. Under a part that goes on it
    /// takes the place of the step that ran last, so that the conversation does not jump.
    pub(crate) fn gap_above_waiting(&self, look: &ItemLook) -> Gap {
        let last = self.items.len().checked_sub(1);
        let is_in_a_part = last.and_then(|last| self.part_of(last)).is_some();
        Gap::rail_if(!is_in_a_part || look.layout.view == View::Full, look)
    }

    /// The row that hides the item at `index` in this `view`, or none when it is in sight: the title of
    /// its part, or the row that it shares with other commands.
    pub(crate) fn hidden_under(&self, index: usize, view: View) -> Option<Heading> {
        let part = &self.work.parts[self.part_of(index)?];
        if self.detail_of_part(part, view) == Detail::Closed {
            let title = Heading::Part(part.items.start);
            return (!part.in_sight.contains(&index)).then_some(title);
        }
        let reads = part
            .reads
            .iter()
            .find(|reads| reads.items.contains(&index))?;
        let is_hidden = self.detail_of_reads(reads, view) == Detail::Closed;
        is_hidden.then_some(Heading::Reads(reads.items.start))
    }
}

/// The failure of a command outside every part. It is a run of the user's check after the answer, so
/// nothing came after it that could settle it.
fn failed_alone(item: &Item) -> Option<&'static ShownFailure> {
    const ONCE: &ShownFailure = &ShownFailure {
        result: None,
        now: FailureNow::Stands { times: 1 },
    };
    let Item::Command { end: Some(end), .. } = item else {
        return None;
    };
    let result = end.result.as_ref()?;
    (result.verdict == CommandVerdict::Failed).then_some(ONCE)
}

/// Whether `item` is something that was said, which reads better with room around it.
fn is_text(item: &Item) -> bool {
    match item {
        Item::Reply { .. } | Item::Notice { .. } | Item::Message { .. } | Item::Rewound { .. } => {
            true
        }
        Item::Prompt { .. }
        | Item::Command { .. }
        | Item::Edit { .. }
        | Item::NotRun { .. }
        | Item::End { .. } => false,
    }
}
