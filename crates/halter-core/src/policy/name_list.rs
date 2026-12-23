//! Adds a name to a list in a TOML file and takes one out, with each comment kept beside the name
//! it is about.
//!
//! The parser keeps what stands between two values with the later one, so the comment at the end
//! of a line sits in front of the next line's value. It is moved by hand here.

use toml_edit::{Array, RawString, Value};

/// Adds `name` at the end of `list`, on a line of its own where the others have one.
pub(super) fn add(list: &mut Array, name: &str) {
    let after = take_end(list);
    let before_last = list.iter().last().map(prefix);
    let (before, after) = match (after.split_once('\n'), &before_last) {
        // The line's end holds a comment about the last name, and what is left stands before the
        // closing bracket.
        (Some((line_end, rest)), Some(before_last)) => (
            format!("{line_end}\n{}", indent(before_last)),
            format!("\n{rest}"),
        ),
        (Some(_), None) => {
            let above = after.trim_end_matches([' ', '\t']);
            let above = above.strip_suffix('\n').unwrap_or(above);
            (format!("{above}\n  "), "\n".to_owned())
        }
        (None, Some(before_last)) if before_last.contains('\n') => {
            (format!("\n{}", indent(before_last)), after)
        }
        (None, Some(_)) => (" ".to_owned(), after),
        (None, None) => (after.clone(), after),
    };
    let mut value = Value::from(name);
    value.decor_mut().set_prefix(before);
    value.decor_mut().set_suffix("");
    list.push_formatted(value);
    list.set_trailing(after);
}

/// Takes each `name` out of `list`. The comment behind it goes too when `name` has the line to
/// itself, and every other comment stays, since it may be about more names than this one.
pub(super) fn remove(list: &mut Array, name: &str) {
    let position = |list: &Array| list.iter().position(|value| value.as_str() == Some(name));
    while let Some(index) = position(list) {
        let is_last = index + 1 == list.len();
        let end = if is_last {
            take_end(list)
        } else {
            String::new()
        };
        let removed = list.remove(index);
        let before = prefix(&removed);
        let after = match list.get(index) {
            Some(next) => suffix(&removed) + &prefix(next),
            None => end,
        };
        let joined = match (before.rsplit_once('\n'), after.split_once('\n')) {
            (Some((above, _)), Some((_, below))) => format!("{above}\n{below}"),
            // A comment would hide the closing bracket.
            (Some((above, _)), None) if is_last && above.contains('#') => {
                format!("{above}\n{after}")
            }
            (_, None) if !is_last => before,
            (None, Some(_)) | (_, None) => after,
        };
        match list.get_mut(index) {
            Some(next) => next.decor_mut().set_prefix(joined),
            None => list.set_trailing(joined),
        }
        if list.is_empty() {
            list.set_trailing_comma(false);
        }
    }
}

/// Everything between the last value and the closing bracket but a comma, taken off the value.
fn take_end(list: &mut Array) -> String {
    let after_comma = text(Some(list.trailing())).to_owned();
    let Some(value) = list.iter_mut().last() else {
        return after_comma;
    };
    let before_comma = suffix(value);
    value.decor_mut().set_suffix("");
    before_comma + &after_comma
}

fn prefix(value: &Value) -> String {
    text(value.decor().prefix()).to_owned()
}

fn suffix(value: &Value) -> String {
    text(value.decor().suffix()).to_owned()
}

fn text(raw: Option<&RawString>) -> &str {
    raw.and_then(RawString::as_str).unwrap_or_default()
}

/// The space at the start of the line that ends `before`, or two spaces when there is no line.
fn indent(before: &str) -> &str {
    before.rsplit_once('\n').map_or("  ", |(_, indent)| indent)
}
