//! The parts of the work on a prompt, by the titles that the model wrote for them.

use std::ops::Range;

use crate::event::{Entry, Line};
use crate::parts::parts_by_checks;
use crate::steps::{Step, Steps};

/// How many calls for a title may fail in a row before the prompt goes on without them.
const MOST_FAILURES: usize = 3;

/// One part of the work and what it is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitledPart {
    /// Its places among the steps.
    pub steps: Range<usize>,
    /// The title that the model wrote, or none when it wrote none for these steps.
    pub title: Option<String>,
}

/// The parts of the work on the prompt with these `steps`, as the titles in `path` tell.
///
/// Every step is in one part, and they stand in their order:
/// - Steps that the model has not been asked about yet go on with the part before them.
/// - Where there is no title, since none is written yet or the last call for one failed, the checks in
///   the work part it, as [`parts_by_checks`] does.
/// - Only the last part can still get another title or other steps.
#[must_use]
pub fn parts_by_titles(path: &[&Line], steps: &Steps) -> Vec<TitledPart> {
    let all = steps.all();
    let written = written_titles(path, all);
    let goes_on = written.failures == 0;
    let mut parts: Vec<_> = written.parts.into_iter().map(TitledPart::from).collect();
    let mut told = written.told;
    if let Some(last) = parts.last_mut().filter(|_| goes_on) {
        last.steps.end = all.len();
        told = all.len();
    }
    let untitled = parts_by_checks(&all[told..]).into_iter();
    parts.extend(untitled.map(|steps| TitledPart {
        steps: steps.start + told..steps.end + told,
        title: None,
    }));
    parts
}

/// The titles of one prompt, as the calls for them that have ended wrote them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WrittenTitles {
    /// The parts with a title, in their order.
    pub(crate) parts: Vec<WrittenPart>,
    /// How many steps, from the first one on, the calls that gave a title were told of.
    pub(crate) told: usize,
    /// How many steps any call was told of.
    pub(crate) asked: usize,
    /// How many calls have failed since the last one that gave a title.
    pub(crate) failures: usize,
}

impl WrittenTitles {
    /// Whether so many calls have failed in a row that another one is not worth its cost.
    pub(crate) fn has_given_up(&self) -> bool {
        self.failures >= MOST_FAILURES
    }
}

/// A part that the model wrote a title for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct WrittenPart {
    /// Its places among the steps, as far as the model was told of them.
    pub(crate) steps: Range<usize>,
    pub(crate) title: String,
    /// What the model said of it so far.
    pub(crate) so_far: String,
}

impl From<WrittenPart> for TitledPart {
    fn from(part: WrittenPart) -> TitledPart {
        TitledPart {
            steps: part.steps,
            title: Some(part.title),
        }
    }
}

/// What the lines of `path` say of the titles of the parts that `steps` make.
pub(crate) fn written_titles(path: &[&Line], steps: &[Step]) -> WrittenTitles {
    let mut written = WrittenTitles::default();
    let Some(first) = steps.first() else {
        return written;
    };
    let after = path.partition_point(|line| line.seq < first.seq);
    for line in &path[after..] {
        let Entry::PartTitled {
            through_seq,
            new_part_from,
            title,
            so_far,
            failure,
            ..
        } = &line.entry
        else {
            continue;
        };
        let place = |seq: u64| steps.binary_search_by_key(&seq, |step| step.seq).ok();
        // One of another prompt can end during this one.
        let Some(through) = place(*through_seq) else {
            continue;
        };
        written.asked = through + 1;
        if failure.is_some() {
            written.failures += 1;
            continue;
        }
        written.failures = 0;
        let start = new_part_from.and_then(place);
        let start = start.filter(|start| (written.told..=through).contains(start));
        match (written.parts.last_mut(), start) {
            (Some(last), None) => {
                last.steps.end = through + 1;
                last.title.clone_from(title);
                last.so_far.clone_from(so_far);
            }
            (last, start) => {
                let start = start.filter(|_| last.is_some()).unwrap_or(0);
                if let Some(last) = last {
                    last.steps.end = start;
                }
                written.parts.push(WrittenPart {
                    steps: start..through + 1,
                    title: title.clone(),
                    so_far: so_far.clone(),
                });
            }
        }
        written.told = through + 1;
    }
    written
}
