//! The conversation's items, with how many rows each one takes, so that a frame lays out only the
//! items that changed or came into sight, however long the session is.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, Range};

use halter_core::picture::SavedPicture;
use jiff::Timestamp;
use ratatui::text::Line;

use crate::ui::item_lines::{
    Copyable, ItemLook, ItemRows, conversation_with, item_rows, newest_with_a_picture, unended,
    waiting_rows,
};
use crate::ui::layout::View;
use crate::ui::state::{Activity, Item, newest_picture};

/// The items of a conversation, oldest first. They read as a slice. Only the methods here change
/// them, so no change can leave the rows of an item as they were before it.
#[derive(Debug, Default)]
pub(crate) struct Items {
    all: Vec<Item>,
    /// Which steps are shown differently from the global view.
    turned: BTreeSet<usize>,
    /// What the rows below were laid out for, or none before the first frame.
    look: Option<ItemLook>,
    /// The place of each item that has been laid out, which is every one up to some item.
    places: Vec<Place>,
    /// The items that changed since they were laid out.
    stale: BTreeSet<usize>,
    /// The rows of the items that the last frame showed. A long session has too many to keep all.
    in_sight: BTreeMap<usize, ItemRows>,
    /// The newest item with a picture among those that have a place.
    newest_picture: Option<usize>,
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
}

/// The rows of a conversation that a window shows. Each row's number counts from the first of them.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct RowsInSight {
    pub(crate) lines: Vec<Line<'static>>,
    pub(crate) copies: Vec<Copyable>,
    pub(crate) pictures: Vec<(usize, SavedPicture)>,
    /// The visible heading rows, with their item indexes and views.
    pub(crate) disclosures: Vec<(usize, usize, View)>,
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
        self.turned.remove(&left);
        self.in_sight.remove(&left);
        if self.newest_picture == Some(left) {
            self.newest_picture = newest_with_a_picture(&self.all);
            // It has the hint on how to open the newest picture now.
            self.stale.extend(self.newest_picture);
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

    /// Opens or closes just this item, and returns its new view.
    pub(crate) fn turn(&mut self, index: usize, view: View) -> View {
        self.stale.insert(index);
        if !self.turned.remove(&index) {
            self.turned.insert(index);
        }
        self.view_of(index, view)
    }

    /// Clears the per-step choices when the user switches the whole view.
    pub(crate) fn reset_turns(&mut self) {
        self.stale.append(&mut self.turned);
    }

    fn view_of(&self, index: usize, view: View) -> View {
        if self.turned.contains(&index) {
            match view {
                View::Folded | View::Outline => View::Full,
                View::Full => View::Folded,
            }
        } else {
            view
        }
    }

    /// The print of all items, including the ones the reader opened individually.
    pub(crate) fn printed_lines(
        &self,
        activity: Activity,
        now: Timestamp,
        look: &ItemLook,
    ) -> Vec<Line<'static>> {
        conversation_with(&self.all, activity, now, look, |index| {
            self.view_of(index, look.layout.view)
        })
    }

    /// Lays out what changed since the last frame, or everything when `look` did, and returns how
    /// many rows the conversation has. `activity` and `now` are as for `conversation_lines`.
    pub(crate) fn lay_out(&mut self, activity: Activity, now: Timestamp, look: &ItemLook) -> usize {
        if self.look.as_ref() != Some(look) {
            self.look = Some(*look);
            self.places.clear();
            self.in_sight.clear();
        }
        let laid_out = self.places.len();
        let mut changed = std::mem::take(&mut self.stale);
        changed.extend(laid_out..self.all.len());
        let pictured = |index: &usize| newest_picture(&self.all[*index]).is_some();
        let newest = changed.iter().copied().rfind(pictured);
        if newest > self.newest_picture {
            // The hint on how to open the newest picture moves on from the one before.
            changed.extend(self.newest_picture);
            self.newest_picture = newest;
        }
        self.places.resize(self.all.len(), Place::default());
        let mut moved = None;
        for &index in &changed {
            let rows = self.rows_of(index, activity, now, look);
            self.places[index].above = rows.above;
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
        self.rows_of_items() + waiting_rows(activity, now, look).len()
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
            if let Some(line) = item.disclosure.and_then(row) {
                sight
                    .disclosures
                    .push((line, index, self.view_of(index, look.layout.view)));
            }
            self.keep(index, item);
        }
        let below = top.saturating_sub(self.rows_of_items());
        let waiting = waiting_rows(activity, now, look).into_iter().skip(below);
        let room = rows - sight.lines.len();
        sight.lines.extend(waiting.take(room));
        sight
    }

    /// The number of the first row of the item at `index`, without the empty one above it, or none
    /// when it has not been laid out.
    pub(crate) fn first_row(&self, index: usize) -> Option<usize> {
        let place = self.places.get(index)?;
        Some(place.top + place.above)
    }

    /// The last row of the item at `index`, or none before layout.
    pub(crate) fn last_row(&self, index: usize) -> Option<usize> {
        let place = self.places.get(index)?;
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
        let has_newest_picture = self.newest_picture == Some(index);
        let unended = unended(activity, now);
        let look = look.with_view(self.view_of(index, look.layout.view));
        item_rows(&self.all[index], index, has_newest_picture, unended, &look)
    }

    /// Keeps the rows of an item for the next frame. Those of one that runs change with the time, and
    /// how many they are does not.
    fn keep(&mut self, index: usize, rows: ItemRows) {
        if !self.all[index].runs() {
            self.in_sight.insert(index, rows);
        }
    }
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
    use crate::ui::item_lines::conversation_lines;
    use crate::ui::layout::{Layout, PictureHint, Spacing, View};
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
            },
            theme: DARK,
        }
    }

    /// Checks that `items`, which earlier frames laid out, show what they would if none had.
    fn assert_as_if_new(items: &mut Items, activity: Activity, look: &ItemLook, case: &str) {
        let rows = items.lay_out(activity, now(), look);
        let mut new = Items {
            all: items.to_vec(),
            ..Items::default()
        };
        assert_eq!(new.lay_out(activity, now(), look), rows, "{case}");
        let whole =
            conversation_lines(items, activity, now(), look.width, look.layout, &look.theme);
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
            assert_eq!(items.item_at(first), index, "{case}");
            if index > 0 {
                assert_eq!(items.item_at(first - 1), index - 1, "{case}");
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
        let folded = look(80, View::Folded);
        for (step, event) in events.into_iter().enumerate() {
            state.take_event(event);
            let activity = state.activity;
            assert_as_if_new(
                &mut state.items,
                activity,
                &folded,
                &format!("event {step}"),
            );
        }
        assert!(state.items.newest_picture.is_some(), "a picture was shown");

        let mut light = look(61, View::Folded);
        light.theme = LIGHT;
        for (case, look) in [
            ("full", look(80, View::Full)),
            ("outline", look(80, View::Outline)),
            ("narrower", look(61, View::Folded)),
            ("light", light),
        ] {
            assert_as_if_new(&mut state.items, state.activity, &look, case);
        }

        state.items.pop();
        assert_as_if_new(&mut state.items, Activity::Idle, &folded, "popped");
        while state.items.newest_picture.is_some() {
            state.items.pop();
            assert_as_if_new(&mut state.items, Activity::Idle, &folded, "popped on");
        }
        state.items.clear();
        assert_as_if_new(&mut state.items, Activity::Idle, &folded, "cleared");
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

    #[test]
    fn a_step_that_runs_counts_on_from_frame_to_frame() {
        let mut state = State::new();
        for event in session_of(1) {
            state.take_event(event);
        }
        state.take_event(command_started(6, "58:00.000", "next", "make"));
        let look = look(80, View::Folded);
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
