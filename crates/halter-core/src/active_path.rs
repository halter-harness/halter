//! The active path: the lines of the conversation a session is in now.

use crate::event::Line;

/// The lines from line 0 to the last line, found by following each line's parent back from the
/// last one.
///
/// A record is a tree: a rewind's line names its target as its parent, and the lines between
/// the two stay in the record on a branch the session left. This returns the branch it is on,
/// in the record's order.
///
/// - What describes the conversation reads this: the next request, what a resume does next,
///   the words the user said, the hosts the user allowed.
/// - What happened on the disk, on the network and to the bill is every line of the record, so
///   the totals and what the user refused must not read this.
///
/// `lines` is a whole record, each line at the index its `seq` names. A line whose parent is
/// not an earlier line of `lines` ends the walk, so the path then starts at that line instead
/// of line 0. A record that `Record::open` returned holds no such line.
pub fn active_path(lines: &[Line]) -> Vec<&Line> {
    let mut path = Vec::new();
    let mut next = lines.last();
    while let Some(line) = next {
        path.push(line);
        next = line
            .parent
            .filter(|&parent| parent < line.seq)
            .and_then(|parent| lines.get(usize::try_from(parent).ok()?))
            .filter(|found| Some(found.seq) == line.parent);
    }
    path.reverse();
    path
}
