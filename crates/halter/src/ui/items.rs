//! The conversation's items, with how many rows each one takes, so that a frame lays out only the
//! items that changed or came into sight, however long the session is.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, Range};

use halter_core::picture::SavedPicture;
use jiff::Timestamp;
use ratatui::text::Line;

use crate::ui::item_lines::{
    Copyable, ItemLook, ItemRows, ShownHeading, item_rows, unended, waiting_rows,
};
use crate::ui::item_shape::{Arranged, Turned};
use crate::ui::layout::{Detail, Heading, View};
use crate::ui::read_rows::ShownReads;
use crate::ui::run_parts::{ShownPart, ShownWork};
use crate::ui::state::{Activity, Item, opens};

/// The items of a conversation, oldest first. They read as a slice. Only the methods here change
/// them, so no change can leave the rows of an item as they were before it.
#[derive(Debug, Default)]
pub(crate) struct Items {
    all: Vec<Item>,
    /// The parts that they make, and what came of the work on each prompt.
    work: ShownWork,
    /// What the user opened or closed by itself.
    turned: Turned,
    /// What the rows below were laid out for, or none before the first frame.
    look: Option<ItemLook>,
    /// The place of each item that has been laid out, which is every one up to some item.
    places: Vec<Place>,
    /// The items that changed since they were laid out.
    stale: BTreeSet<usize>,
    /// The rows of the items that the last frame showed. A long session has too many to keep all.
    in_sight: BTreeMap<usize, ItemRows>,
    /// The newest item with a picture or a page among those that have a place.
    newest_that_opens: Option<usize>,
}

/// Where an item is among the conversation's rows.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    /// The first of its rows, the empty one above it included.
    top: usize,
    /// The empty rows above it.
    above: usize,
    /// All of its rows, with those above it.
    rows: usize,
    /// How many of those stand above the row that opens it, or none when it is no step in sight.
    step: Option<usize>,
    /// The same for the row that it shares with the commands after it.
    reads: Option<usize>,
}

/// The rows of a conversation that a window shows. Each row's number counts from the first of them.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct RowsInSight {
    pub(crate) lines: Vec<Line<'static>>,
    pub(crate) copies: Vec<Copyable>,
    pub(crate) pictures: Vec<(usize, SavedPicture)>,
    pub(crate) headings: Vec<ShownHeading>,
}

impl Deref for Items {
    type Target = [Item];

    fn deref(&self) -> &[Item] {
        &self.all
    }
}

impl Items {
    pub(crate) fn push(&mut self, item: Item) {
        self.all.push(item);
    }

    /// Takes the newest item away.
    pub(crate) fn pop(&mut self) {
        self.all.pop();
        let left = self.all.len();
        self.places.truncate(left);
        self.stale.remove(&left);
        self.turned.forget(left);
        self.in_sight.remove(&left);
        if self.newest_that_opens == Some(left) {
            self.newest_that_opens = newest_that_opens(&self.all);
            // It says how to open the newest picture or page now.
            self.stale.extend(self.newest_that_opens);
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Items::default();
    }

    /// The item at `index`, to be changed.
    pub(crate) fn change(&mut self, index: usize) -> &mut Item {
        self.stale.insert(index);
        &mut self.all[index]
    }

    /// Takes this as what the items make.
    pub(crate) fn set_work(&mut self, work: ShownWork) {
        let same = self.work.parts.iter().zip(&work.parts);
        let same = same.take_while(|(before, after)| before == after).count();
        let changed = [self.work.parts.get(same), work.parts.get(same)];
        let first = changed.iter().flatten().map(|part| part.items.start).min();
        let ends = self.work.results.keys().chain(work.results.keys());
        let has_changed = |at: &usize| self.work.results.get(at) != work.results.get(at);
        let ends = ends.copied().filter(has_changed);
        let steps = self.work.changed.keys().chain(work.changed.keys());
        let is_read = |at: &usize| self.work.changed.get(at) != work.changed.get(at);
        let reread = ends.chain(steps.copied().filter(is_read));
        self.stale
            .extend(reread.filter(|at| *at < self.places.len()));
        let before = std::mem::replace(&mut self.work, work);
        if let Some(first) = first {
            let turned = self.turned.clone();
            self.open_new_reads(&before.parts[same..], same);
            self.mark_reshaped(first, &before, &turned);
        }
    }

    /// Opens each row that commands share now and did not in the parts `before`, where the user has one
    /// of them open, so that what is being read stays. `first` is the first part that is another one.
    fn open_new_reads(&mut self, before: &[ShownPart], first: usize) {
        let Some(view) = self.look.as_ref().map(|look| look.layout.view) else {
            return;
        };
        let was_there = |new: &ShownReads| {
            let mut before = before.iter().flat_map(|part| &part.reads);
            before.any(|reads| reads.items.start == new.items.start)
        };
        for reads in self.work.parts[first..].iter().flat_map(|part| &part.reads) {
            let detail = |heading| self.turned.detail_of(heading, view);
            let row = Heading::Reads(reads.items.start);
            let has_an_open_one = || {
                let mut commands = reads.items.clone();
                commands.any(|item| detail(Heading::Step(item)) == Detail::Open)
            };
            if detail(row) == Detail::Closed && !was_there(reads) && has_an_open_one() {
                self.turned.turn(row);
            }
        }
    }

    /// Opens or closes what `heading` stands over, and returns how it stands now.
    pub(crate) fn turn(&mut self, heading: Heading, view: View) -> Detail {
        let before = self.turned.clone();
        self.turned.turn(heading);
        let work = self.work.clone();
        self.mark_reshaped(heading.item(), &work, &before);
        self.turned.detail_of(heading, view)
    }

    /// Whether what `heading` stands over is open in this `view`.
    pub(crate) fn detail_of(&self, heading: Heading, view: View) -> Detail {
        self.turned.detail_of(heading, view)
    }

    /// Whether the item at `index` is in sight in this `view`, and not closed away.
    pub(crate) fn shows(&self, index: usize, view: View) -> bool {
        self.arranged().hidden_under(index, view).is_none()
    }

    /// Whether the item at `index` has one of its own `rows`, as it was laid out last.
    pub(crate) fn has_a_row_in(&self, index: usize, rows: &Range<usize>, view: View) -> bool {
        self.items_in(rows).contains(&index) && self.shows(index, view)
    }

    /// Opens what the item at `index` is closed away in, if it is.
    pub(crate) fn open_around(&mut self, index: usize, view: View) {
        while let Some(heading) = self.arranged().hidden_under(index, view) {
            self.turn(heading, view);
        }
    }

    /// Puts back what the user opened or closed by itself, as when the whole view changes.
    pub(crate) fn reset_turns(&mut self) {
        let before = std::mem::take(&mut self.turned);
        let work = self.work.clone();
        self.mark_reshaped(0, &work, &before);
    }

    /// Marks each item from `first` on that is drawn in another shape than it was with this `work`
    /// and with this `turned`.
    fn mark_reshaped(&mut self, first: usize, work: &ShownWork, turned: &Turned) {
        let Some(look) = &self.look else {
            return;
        };
        let before = Arranged {
            items: &self.all,
            work,
            turned,
        };
        let after = Arranged {
            items: &self.all,
            work: &self.work,
            turned: &self.turned,
        };
        let reshaped = (first..self.places.len())
            .filter(|&index| before.shape(index, look) != after.shape(index, look));
        self.stale.extend(reshaped);
    }

    fn arranged(&self) -> Arranged<'_> {
        Arranged {
            items: &self.all,
            work: &self.work,
            turned: &self.turned,
        }
    }

    /// All the conversation's lines, with what the user opened or closed by itself.
    pub(crate) fn printed_lines(
        &self,
        activity: Activity,
        now: Timestamp,
        look: &ItemLook,
    ) -> Vec<Line<'static>> {
        all_lines(self.arranged(), activity, now, look)
    }

    /// All the conversation's lines as the view has them, whatever the user opened or closed.
    pub(crate) fn whole_lines(
        &self,
        activity: Activity,
        now: Timestamp,
        look: &ItemLook,
    ) -> Vec<Line<'static>> {
        let as_the_view_has_it = Arranged {
            turned: &Turned::default(),
            ..self.arranged()
        };
        all_lines(as_the_view_has_it, activity, now, look)
    }

    /// Lays out what changed since the last frame, or everything when `look` did, and returns how
    /// many rows the conversation has. A step with no end runs at `now` while the
    /// session does `activity`.
    pub(crate) fn lay_out(&mut self, activity: Activity, now: Timestamp, look: &ItemLook) -> usize {
        if self.look.as_ref() != Some(look) {
            self.look = Some(*look);
            self.places.clear();
            self.in_sight.clear();
        }
        let laid_out = self.places.len();
        let mut changed = std::mem::take(&mut self.stale);
        changed.extend(laid_out..self.all.len());
        let opens = |index: &usize| opens(&self.all[*index]);
        let newest = changed.iter().copied().rfind(opens);
        if newest > self.newest_that_opens {
            // The words on how to open the newest one move on from the one before.
            changed.extend(self.newest_that_opens);
            self.newest_that_opens = newest;
        }
        self.places.resize(self.all.len(), Place::default());
        let mut moved = None;
        for &index in &changed {
            let rows = self.rows_of(index, activity, now, look);
            self.places[index].above = rows.above;
            let row_of = |opens| {
                let mut headings = rows.headings.iter();
                let heading = headings.find(|heading| heading.opens == opens);
                heading.map(|heading| heading.row)
            };
            self.places[index].reads = row_of(Heading::Reads(index));
            self.places[index].step = row_of(Heading::Step(index));
            if index >= laid_out || self.places[index].rows != rows.lines.len() {
                moved = moved.or(Some(index));
            }
            self.places[index].rows = rows.lines.len();
            self.keep(index, rows);
        }
        if let Some(first) = moved {
            let before = first.checked_sub(1).map(|index| self.places[index]);
            let mut top = before.map_or(0, |place| place.top + place.rows);
            for place in &mut self.places[first..] {
                place.top = top;
                top += place.rows;
            }
        }
        self.rows_of_items() + self.waiting_rows(activity, now, look).len()
    }

    /// The rows from number `top` on that a window of `rows` rows shows, as the last `lay_out` placed
    /// them. The arguments are to be the same as for that.
    pub(crate) fn rows_in_sight(
        &mut self,
        top: usize,
        rows: usize,
        activity: Activity,
        now: Timestamp,
        look: &ItemLook,
    ) -> RowsInSight {
        let window = top..top.saturating_add(rows);
        let shown = self.items_in(&window);
        self.in_sight.retain(|index, _| shown.contains(index));
        let mut sight = RowsInSight::default();
        for index in shown {
            if self.places[index].rows == 0 {
                continue;
            }
            let place = self.places[index].top;
            let kept = self.in_sight.remove(&index);
            let item = kept.unwrap_or_else(|| self.rows_of(index, activity, now, look));
            let row = |row: usize| {
                let row = place + row;
                window.contains(&row).then(|| row - top)
            };
            let first = top.saturating_sub(place);
            let last = item.lines.len().min(window.end - place);
            sight.lines.extend_from_slice(&item.lines[first..last]);
            let copies = item.copies.iter().filter_map(|copy| {
                let row = row(copy.row)?;
                Some(Copyable {
                    row,
                    ..copy.clone()
                })
            });
            sight.copies.extend(copies);
            let pictures = item.pictures.iter();
            let pictures =
                pictures.filter_map(|(line, picture)| Some((row(*line)?, picture.clone())));
            sight.pictures.extend(pictures);
            let headings = item.headings.iter().filter_map(|heading| {
                let row = row(heading.row)?;
                Some(ShownHeading { row, ..*heading })
            });
            sight.headings.extend(headings);
            self.keep(index, item);
        }
        let below = top.saturating_sub(self.rows_of_items());
        let waiting = self.waiting_rows(activity, now, look);
        let waiting = waiting.into_iter().skip(below);
        let room = rows - sight.lines.len();
        sight.lines.extend(waiting.take(room));
        sight
    }

    /// The number of the first row of the item at `index`, without the empty one above it, or none
    /// when it has not been laid out. It is the title when a part starts with the item or the item is
    /// closed away in one.
    pub(crate) fn first_row(&self, index: usize) -> Option<usize> {
        let place = self.place_in_sight(index)?;
        Some(place.top + place.above)
    }

    /// The place of the item at `index`, or of the one under whose title it is closed away.
    fn place_in_sight(&self, index: usize) -> Option<&Place> {
        let view = self.look.as_ref()?.layout.view;
        let title = self.arranged().hidden_under(index, view);
        self.places.get(title.map_or(index, Heading::item))
    }

    /// The number of the row that `heading` is, or none when it has not been laid out or is closed
    /// away.
    pub(crate) fn row_of(&self, heading: Heading) -> Option<usize> {
        let place = self.places.get(heading.item())?;
        let below = match heading {
            Heading::Part(_) => Some(place.above),
            Heading::Reads(_) => place.reads,
            Heading::Step(_) => place.step,
        };
        Some(place.top + below?)
    }

    /// The rows that open something, from the top down, as far as the conversation is laid out.
    pub(crate) fn headings(&self) -> impl DoubleEndedIterator<Item = Heading> {
        self.places.iter().enumerate().flat_map(|(index, place)| {
            let title = self.starts_a_part(index).then_some(Heading::Part(index));
            let reads = place.reads.map(|_| Heading::Reads(index));
            let step = place.step.map(|_| Heading::Step(index));
            title.into_iter().chain(reads).chain(step)
        })
    }

    fn starts_a_part(&self, index: usize) -> bool {
        let parts = &self.work.parts;
        let found = parts.binary_search_by_key(&index, |part| part.items.start);
        found.is_ok()
    }

    /// `heading` where it still is in sight, else the title it is closed away under, else the last row
    /// above it that opens something, or the first one. None when nothing opens.
    pub(crate) fn heading_in_place_of(&self, heading: Heading) -> Option<Heading> {
        let is_there = match heading {
            Heading::Part(index) => self.starts_a_part(index),
            Heading::Reads(index) => self.places.get(index)?.reads.is_some(),
            Heading::Step(index) => self.places.get(index)?.step.is_some(),
        };
        if is_there {
            return Some(heading);
        }
        let mut headings = self.headings();
        let above = headings.rfind(|above| above.item() <= heading.item());
        above.or_else(|| self.headings().next())
    }

    /// The items that `heading` stands over: those of the whole part under a title, and the commands that
    /// share a row.
    pub(crate) fn under(&self, heading: Heading) -> Range<usize> {
        let index = heading.item();
        let mut parts = self.work.parts.iter();
        let found = match heading {
            Heading::Part(_) => {
                let part = parts.find(|part| part.items.start == index);
                part.map(|part| part.items.clone())
            }
            Heading::Reads(_) => {
                let mut reads = parts.flat_map(|part| &part.reads);
                let reads = reads.find(|reads| reads.items.start == index);
                reads.map(|reads| reads.items.clone())
            }
            Heading::Step(_) => None,
        };
        found.unwrap_or(index..index + 1)
    }

    /// The last row of the item at `index`, or none before layout. For one that is closed away it is
    /// that of the title.
    pub(crate) fn last_row(&self, index: usize) -> Option<usize> {
        let place = self.place_in_sight(index)?;
        Some(place.top + place.rows.saturating_sub(1))
    }

    /// The item that row number `row` belongs to, where the empty row above an item is the last one
    /// of the item before.
    pub(crate) fn item_at(&self, row: usize) -> usize {
        self.places
            .partition_point(|place| place.top + place.above <= row)
            .saturating_sub(1)
    }

    /// The item containing `row`, counting divider rows with the item immediately below them.
    pub(crate) fn containing_row(&self, row: usize) -> usize {
        self.places
            .partition_point(|place| place.top <= row)
            .saturating_sub(1)
    }

    /// The rows of all items.
    fn rows_of_items(&self) -> usize {
        self.places.last().map_or(0, |place| place.top + place.rows)
    }

    /// The items that have a row in `window`.
    fn items_in(&self, window: &Range<usize>) -> Range<usize> {
        let first = self
            .places
            .partition_point(|place| place.top + place.rows <= window.start);
        let end = self.places.partition_point(|place| place.top < window.end);
        first..end.max(first)
    }

    fn rows_of(
        &self,
        index: usize,
        activity: Activity,
        now: Timestamp,
        look: &ItemLook,
    ) -> ItemRows {
        let is_newest_to_open = self.newest_that_opens == Some(index);
        let unended = unended(activity, now);
        let shape = self.arranged().shape(index, look);
        let item = &self.all[index];
        item_rows(item, index, &shape, is_newest_to_open, unended, look)
    }

    /// The rows that show below the last item while the model has sent nothing back yet.
    fn waiting_rows(
        &self,
        activity: Activity,
        now: Timestamp,
        look: &ItemLook,
    ) -> Vec<Line<'static>> {
        waiting_rows(activity, now, self.arranged().gap_above_waiting(look), look)
    }

    /// Keeps the rows of an item for the next frame. Those of one that runs change with the time, and
    /// how many they are does not.
    fn keep(&mut self, index: usize, rows: ItemRows) {
        if !self.all[index].runs() {
            self.in_sight.insert(index, rows);
        }
    }
}

/// The newest of `items` that has a picture or a page, or none.
fn newest_that_opens(items: &[Item]) -> Option<usize> {
    items.iter().rposition(opens)
}

/// The lines of a whole conversation.
pub(crate) fn all_lines(
    arranged: Arranged<'_>,
    activity: Activity,
    now: Timestamp,
    look: &ItemLook,
) -> Vec<Line<'static>> {
    let newest = newest_that_opens(arranged.items);
    let unended = unended(activity, now);
    let items = arranged.items.iter().enumerate();
    let mut lines: Vec<_> = items
        .flat_map(|(index, item)| {
            let shape = arranged.shape(index, look);
            item_rows(item, index, &shape, newest == Some(index), unended, look).lines
        })
        .collect();
    let gap = arranged.gap_above_waiting(look);
    lines.extend(waiting_rows(activity, now, gap, look));
    lines
}

/// Two conversations are the same when their items are, wherever they were drawn.
#[cfg(test)]
impl PartialEq for Items {
    fn eq(&self, other: &Items) -> bool {
        self.all == other.all
    }
}

#[cfg(test)]
impl<const COUNT: usize> PartialEq<[Item; COUNT]> for Items {
    fn eq(&self, other: &[Item; COUNT]) -> bool {
        self.all == other
    }
}

#[cfg(test)]
mod tests {
    use halter_core::session::Event;
    use serde_json::json;

    use super::*;
    use crate::ui::layout::{Layout, PictureHint, Spacing};
    use crate::ui::sample::{
        call_finished, command_started, delta, line, own_call_started, reply_with_calls,
        session_of, turn_started,
    };
    use crate::ui::state::State;
    use crate::ui::theme::{DARK, LIGHT};

    const ROWS: usize = 12;

    fn now() -> Timestamp {
        "2027-01-10T09:59:00Z".parse().unwrap()
    }

    fn look(width: usize, view: View) -> ItemLook {
        ItemLook {
            width,
            layout: Layout {
                view,
                spacing: Spacing::Roomy,
                picture_hint: Some(PictureHint {
                    key: "ctrl+s",
                    clicks: true,
                }),
                page_key: Some("ctrl+s"),
            },
            theme: DARK,
        }
    }

    /// Checks that `items`, which earlier frames laid out, show what they would if none had.
    fn assert_as_if_new(items: &mut Items, activity: Activity, look: &ItemLook, case: &str) {
        let rows = items.lay_out(activity, now(), look);
        let mut new = Items {
            all: items.to_vec(),
            work: items.work.clone(),
            turned: items.turned.clone(),
            ..Items::default()
        };
        assert_eq!(new.lay_out(activity, now(), look), rows, "{case}");
        let whole = items.printed_lines(activity, now(), look);
        assert_eq!(whole.len(), rows, "{case}");
        for height in [ROWS, 1] {
            let newest = rows.saturating_sub(height);
            for top in [newest, newest.saturating_sub(3), newest / 2, 0] {
                let case = format!("{case}, {height} rows from row {top}");
                let shown = items.rows_in_sight(top, height, activity, now(), look);
                let end = rows.min(top + height);
                assert_eq!(shown.lines, whole[top..end], "{case}");
                let from_new = new.rows_in_sight(top, height, activity, now(), look);
                assert_eq!(shown, from_new, "{case}");
            }
        }
        for index in 0..items.len() {
            let first = items.first_row(index).unwrap();
            assert_eq!(new.first_row(index), Some(first), "{case}");
            let hidden_under = items.arranged().hidden_under(index, look.layout.view);
            let shown = hidden_under.map_or(index, Heading::item);
            assert_eq!(items.item_at(first), shown, "{case}");
            if shown > 0 {
                assert!(items.item_at(first - 1) < shown, "{case}");
            }
        }
    }

    /// The events of a model call that looks at a picture, from line `seq` on.
    fn a_look_at_a_picture(seq: u64, id: &str) -> Vec<Event> {
        let at = "58:00.000";
        let input = json!({"path": "shot.png"});
        let ended = line(
            seq + 3,
            at,
            "tool_call_finished",
            json!({
                "call_id": id,
                "status": "completed",
                "output": "shot.png: a PNG picture.",
                "bytes_left_out": 0,
                "pictures": [{
                    "file": format!("outputs/{id}.png"),
                    "sha256": "0".repeat(64),
                    "bytes": 900,
                    "format": "png",
                    "size": {"width": 640, "height": 480},
                    "source_sha256": "0".repeat(64),
                }],
            }),
        );
        vec![
            turn_started(seq, at),
            reply_with_calls(seq + 1, at, "I look.", &[(id, "view", input.clone())]),
            own_call_started(seq + 2, at, id, ("view", &input)),
            ended,
        ]
    }

    #[test]
    fn rows_kept_from_earlier_frames_are_those_of_a_new_layout() {
        let mut state = State::new();
        let mut events = session_of(27);
        for id in ["look-1", "look-2"] {
            events.extend(a_look_at_a_picture(events.len() as u64, id));
        }
        let seq = events.len() as u64;
        let calls = [("last", "shell", json!({"command": "make"}))];
        events.extend([
            turn_started(seq, "58:01.000"),
            delta("Some **bold"),
            delta("** words\n\n```rust\nfn main() {}\n"),
            delta("```\nand more"),
            reply_with_calls(seq + 1, "58:02.000", "The whole reply.", &calls),
            command_started(seq + 2, "58:03.000", "last", "make"),
            Event::ToolOutput {
                call_seq: seq + 2,
                text: "one\ntwo\n".to_owned(),
                bytes_skipped: 0,
            },
            call_finished(
                seq + 3,
                "58:04.000",
                "last",
                "completed",
                "exit code 1\nno",
                Some(1),
                None,
            ),
        ]);
        let summary = look(80, View::Summary);
        for (step, event) in events.into_iter().enumerate() {
            state.take_event(event);
            let activity = state.activity;
            assert_as_if_new(
                &mut state.items,
                activity,
                &summary,
                &format!("event {step}"),
            );
            // Parts and steps all over the conversation are opened and closed again.
            let turned = state
                .items
                .work
                .parts
                .get(step % 7)
                .filter(|_| step % 3 == 0);
            if let Some(start) = turned.map(|part| part.items.start) {
                state.items.turn(Heading::Part(start), View::Summary);
                state.items.turn(Heading::Step(start + 1), View::Summary);
                let case = format!("part {start} turned after event {step}");
                assert_as_if_new(&mut state.items, activity, &summary, &case);
            }
        }
        let newest = state.items.newest_that_opens;
        let newest = newest.expect("a picture was shown");
        assert!(
            crate::ui::state::newest_picture(&state.items[newest]).is_some(),
            "no step after the picture opens"
        );

        let mut light = look(61, View::Summary);
        light.theme = LIGHT;
        for (case, look) in [
            ("full", look(80, View::Full)),
            ("steps", look(80, View::Steps)),
            ("narrower", look(61, View::Summary)),
            ("light", light),
        ] {
            assert_as_if_new(&mut state.items, state.activity, &look, case);
        }

        state.items.pop();
        assert_as_if_new(&mut state.items, Activity::Idle, &summary, "popped");
        while state.items.newest_that_opens.is_some() {
            state.items.pop();
            assert_as_if_new(&mut state.items, Activity::Idle, &summary, "popped on");
        }
        state.items.clear();
        assert_as_if_new(&mut state.items, Activity::Idle, &summary, "cleared");
    }

    #[test]
    fn the_row_of_a_title_is_the_one_with_its_words_and_not_the_empty_one_above() {
        let mut state = State::new();
        for event in session_of(27) {
            state.take_event(event);
        }
        for view in [View::Summary, View::Steps] {
            let look = look(80, view);
            let shown = state.items.printed_lines(state.activity, now(), &look);
            state.items.lay_out(state.activity, now(), &look);
            let titles = state.items.headings();
            let titles = titles.filter(|heading| matches!(heading, Heading::Part(_)));
            let titles: Vec<Heading> = titles.collect();
            assert!(titles.len() > 1, "{titles:?}");
            for title in titles {
                let row = state.items.row_of(title).unwrap();
                let words = shown[row].to_string();
                assert!(words.contains(char::is_alphabetic), "{title:?}: {words}");
            }
        }
    }

    #[test]
    fn only_the_rows_in_sight_are_kept() {
        let mut state = State::new();
        for event in session_of(200) {
            state.take_event(event);
        }
        let look = look(80, View::Full);
        let rows = state.items.lay_out(Activity::Idle, now(), &look);
        // The first of these windows begin and end at every place in an item and between two.
        for top in (0..150).chain([rows / 2, rows - ROWS]) {
            state
                .items
                .rows_in_sight(top, ROWS, Activity::Idle, now(), &look);
            let window = top..top + ROWS;
            let has_a_row = |index: &usize| {
                let place = state.items.places[*index];
                (place.top..place.top + place.rows).any(|row| window.contains(&row))
            };
            let in_window: Vec<usize> = (0..state.items.len()).filter(has_a_row).collect();
            let kept: Vec<usize> = state.items.in_sight.keys().copied().collect();
            assert_eq!(kept, in_window, "from row {top}");
        }
    }

    fn printed(rows: &[Line<'_>]) -> String {
        rows.iter()
            .map(Line::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn what_a_running_command_printed_shows_only_in_a_part_that_is_open() {
        let mut state = State::new();
        for event in session_of(1) {
            state.take_event(event);
        }
        state.take_event(command_started(6, "58:00.000", "next", "make"));
        state.take_event(Event::ToolOutput {
            call_seq: 6,
            text: "halfway there\n".to_owned(),
            bytes_skipped: 0,
        });
        for (view, is_there) in [(View::Summary, false), (View::Steps, true)] {
            let rows = state
                .items
                .printed_lines(state.activity, now(), &look(80, view));
            assert_eq!(printed(&rows).contains("halfway there"), is_there);
        }
    }

    #[test]
    fn all_the_rows_come_as_the_view_has_them_and_not_as_the_user_left_them() {
        let mut state = State::new();
        for event in session_of(1) {
            state.take_event(event);
        }
        let look = look(80, View::Summary);
        let closed = state.items.printed_lines(Activity::Idle, now(), &look);
        let start = state.items.work.parts[0].items.start;
        state.items.turn(Heading::Part(start), View::Summary);

        let opened = state.items.printed_lines(Activity::Idle, now(), &look);
        assert!(opened.len() > closed.len(), "{}", printed(&opened));
        let whole = state.items.whole_lines(Activity::Idle, now(), &look);
        assert_eq!(printed(&whole), printed(&closed));
    }

    #[test]
    fn an_item_that_takes_the_place_of_one_that_is_gone_is_closed() {
        let heading = Heading::Step(0);
        let mut items = Items::default();
        items.push(Item::Reply { text: "a".into() });
        assert_eq!(items.turn(heading, View::Summary), Detail::Open);
        items.pop();
        items.push(Item::Reply { text: "b".into() });
        assert_eq!(
            items.turned.detail_of(heading, View::Summary),
            Detail::Closed
        );
    }

    #[test]
    fn a_step_that_runs_counts_on_from_frame_to_frame() {
        let mut state = State::new();
        for event in session_of(1) {
            state.take_event(event);
        }
        state.take_event(command_started(6, "58:00.000", "next", "make"));
        let look = look(80, View::Summary);
        let mut last_row = |activity, now: &str| {
            let now = now.parse().unwrap();
            let rows = state.items.lay_out(activity, now, &look);
            let sight = state.items.rows_in_sight(rows - 1, 1, activity, now, &look);
            sight.lines[0].to_string().trim().to_owned()
        };

        let row = last_row(Activity::Working, "2027-01-10T09:58:01Z");
        assert!(row.ends_with("running for 1s"), "{row}");
        let row = last_row(Activity::Working, "2027-01-10T09:58:02Z");
        assert!(row.ends_with("running for 2s"), "{row}");
        let row = last_row(Activity::CutOff, "2027-01-10T09:58:02Z");
        assert!(row.ends_with("cut off"), "{row}");
    }
}
