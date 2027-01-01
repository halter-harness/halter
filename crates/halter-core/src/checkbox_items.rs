//! Finds the Markdown files that a message names and the items with a checkbox in such a file.

use std::collections::HashMap;

use crate::workspace_path::WorkspacePath;

/// An item of a list with a box in front of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckboxItem {
    pub(crate) text: String,
    pub(crate) is_ticked: bool,
    /// How many items with the same text stand above it.
    pub(crate) same_above: usize,
}

/// The items with a checkbox in `markdown`, in their order. What stands in a code block is none.
pub(crate) fn checkbox_items(markdown: &str) -> Vec<CheckboxItem> {
    let mut items = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut block: Option<Fence> = None;
    for line in markdown.lines() {
        let line = line.trim();
        if let Some(open) = &block {
            if open.ends_at(line) {
                block = None;
            }
            continue;
        }
        block = Fence::that_opens(line);
        let Some((is_ticked, text)) = item_in(line) else {
            continue;
        };
        let same = seen.entry(text).or_default();
        items.push(CheckboxItem {
            text: text.to_owned(),
            is_ticked,
            same_above: *same,
        });
        *same += 1;
    }
    items
}

/// The row of characters that a code block starts with.
struct Fence {
    character: char,
    count: usize,
}

impl Fence {
    /// The one that `line` opens a code block with, which can stand in an item of a list.
    fn that_opens(line: &str) -> Option<Fence> {
        let in_item = item_in(line).map(|(_, text)| text);
        let line = in_item.or_else(|| after_marker(line)).unwrap_or(line);
        let character = line.chars().next().filter(|first| "`~".contains(*first))?;
        let after = line.trim_start_matches(character);
        let count = line.len() - after.len();
        // Code in a sentence can start with as many backticks, and then it ends in the same line.
        let is_fence = count >= 3 && !(character == '`' && after.contains('`'));
        is_fence.then_some(Fence { character, count })
    }

    fn ends_at(&self, line: &str) -> bool {
        line.len() >= self.count && line.chars().all(|character| character == self.character)
    }
}

/// Whether the item that `line` is has a tick, and its text. None when it has no box or no text.
fn item_in(line: &str) -> Option<(bool, &str)> {
    let inside = after_marker(line)?.strip_prefix('[')?;
    let (is_ticked, after) = match inside.strip_prefix(' ') {
        Some(after) => (false, after),
        None => (true, inside.strip_prefix(['x', 'X'])?),
    };
    let text = after.strip_prefix(']')?.strip_prefix([' ', '\t'])?.trim();
    (!text.is_empty()).then_some((is_ticked, text))
}

/// What stands after the marker of a list that `line` starts with, or none when it starts with none.
fn after_marker(line: &str) -> Option<&str> {
    let after = line.strip_prefix(['-', '*', '+']).or_else(|| {
        let number = line.trim_start_matches(|digit: char| digit.is_ascii_digit());
        let has_number = number.len() < line.len();
        number.strip_prefix(['.', ')']).filter(|_| has_number)
    })?;
    Some(after.strip_prefix([' ', '\t'])?.trim_start())
}

/// The Markdown files in `workspace` that `message` names, each once and in their order. They need not
/// be there. What stands between quotes can be one name with spaces or hold several, so it gives both.
pub(crate) fn named_markdown(message: &str, workspace: &str) -> Vec<WorkspacePath> {
    let message = without_the_workspace(message, workspace);
    let mut named = Vec::new();
    for name in possible_names(&message) {
        let name = name
            .trim_start_matches('@')
            .trim_end_matches(['.', '!', '?']);
        let lower = name.to_ascii_lowercase();
        if ![".md", ".markdown"].iter().any(|end| lower.ends_with(end)) {
            continue;
        }
        let path = WorkspacePath::new(name.strip_prefix("./").unwrap_or(name));
        named.extend(path.filter(|path| !named.contains(path)));
    }
    named
}

const QUOTES: [char; 3] = ['"', '\'', '`'];

fn stands_between_names(character: char) -> bool {
    character.is_whitespace() || "\"'`()[]<>|,;:*".contains(character)
}

/// `message` with each whole path in `workspace` cut to the path below it, since the folder can have a
/// name with spaces.
fn without_the_workspace(message: &str, workspace: &str) -> String {
    let folder = format!("{workspace}/");
    let mut short = String::new();
    let mut rest = message;
    while let Some(at) = rest.find(&folder).filter(|_| !workspace.is_empty()) {
        let (before, from) = rest.split_at(at);
        short.push_str(before);
        let last = short.chars().next_back();
        let starts_a_name = last.is_none_or(|last| last == '@' || stands_between_names(last));
        short.push_str(if starts_a_name { "./" } else { &folder });
        rest = &from[folder.len()..];
    }
    short + rest
}

/// The words of `message`, and before the words between two quotes in one line all of them together.
fn possible_names(message: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = message;
    while let Some(first) = rest.chars().next() {
        if QUOTES.contains(&first) {
            let inside = &rest[1..];
            let end = inside.find([first, '\n']);
            names.extend(
                end.filter(|end| inside[*end..].starts_with(first))
                    .map(|end| &inside[..end]),
            );
        }
        if stands_between_names(first) {
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let end = rest.find(stands_between_names).unwrap_or(rest.len());
        names.push(&rest[..end]);
        rest = &rest[end..];
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_has_a_marker_a_box_and_words() {
        let markdown = "# Release\n\n- [ ] Write it\n* [x] Test it \n+ [X] Ship it\n  1. [ ] Tell the team\n12) [x] Rest\n";
        let items = checkbox_items(markdown);
        let items: Vec<_> = items
            .iter()
            .map(|item| (item.text.as_str(), item.is_ticked))
            .collect();
        assert_eq!(
            items,
            [
                ("Write it", false),
                ("Test it", true),
                ("Ship it", true),
                ("Tell the team", false),
                ("Rest", true),
            ]
        );
        for line in [
            "- Write it",
            "-[ ] Write it",
            "[ ] Write it",
            ". [ ] Write it",
            "1 [ ] Write it",
            "- [] Write it",
            "- [-] Write it",
            "- [x]",
            "- [x] ",
            "- [x](https://example.com)",
            "- [ ]Write it",
        ] {
            assert_eq!(checkbox_items(line), [], "{line}");
        }
    }

    #[test]
    fn a_box_in_a_code_block_is_no_item() {
        for fence in ["```", "~~~"] {
            let other = if fence == "```" { "~~~" } else { "```" };
            let markdown =
                format!("{fence}md\n- [ ] Example\n{other}\n- [ ] More\n{fence}\n- [ ] Write it\n");
            let items = checkbox_items(&markdown);
            assert_eq!(items.len(), 1, "{markdown}");
            assert_eq!(items[0].text, "Write it");
        }
    }

    #[test]
    fn a_code_block_ends_only_at_a_row_as_long_as_the_one_it_began_with() {
        for (markdown, found) in [
            (
                "````md\n```\n- [ ] Example\n```\n- [ ] More\n````\n- [ ] Write\n",
                vec!["Write"],
            ),
            ("```md\n- [ ] Example\n````\n- [ ] Write\n", vec!["Write"]),
            (
                "```\n``` sh\n- [ ] Example\n```\n- [ ] Write\n",
                vec!["Write"],
            ),
            // A block in an item.
            (
                "1. ```sh\n   npm install\n   ```\n- [ ] Write\n",
                vec!["Write"],
            ),
            (
                "- [ ] ~~~\n  - [ ] Example\n  ~~~\n- [ ] Write\n",
                vec!["~~~", "Write"],
            ),
            // Code in a sentence.
            ("```x``` is code\n- [ ] Write\n", vec!["Write"]),
            ("``\n- [ ] Write\n", vec!["Write"]),
        ] {
            let items = checkbox_items(markdown);
            let items: Vec<_> = items.iter().map(|item| item.text.as_str()).collect();
            assert_eq!(items, found, "{markdown}");
        }
    }

    #[test]
    fn items_with_the_same_words_are_told_apart() {
        let items = checkbox_items("- [ ] Test\n- [ ] Ship\n- [x] Test\n- [ ] Test\n");
        let above: Vec<_> = items.iter().map(|item| item.same_above).collect();
        assert_eq!(above, [0, 0, 1, 2]);
    }

    #[test]
    fn a_message_names_the_markdown_files_of_the_project() {
        for (message, names) in [
            ("work through todo.md", vec!["todo.md"]),
            ("Work through TODO.MD.", vec!["TODO.MD"]),
            (
                "do @docs/plan.md, then `notes.markdown`!",
                vec!["docs/plan.md", "notes.markdown"],
            ),
            (
                "see [the plan](./plan.md) and plan.md:12 (\"a.md\")",
                vec!["plan.md", "a.md"],
            ),
            ("**todo.md** is at /home/mia/dates/todo.md", vec!["todo.md"]),
            ("/home/mia/dates/docs/b.md", vec!["docs/b.md"]),
            (
                "/home/mia/dates-old/b.md ../b.md /etc/b.md https://example.com/b.md",
                vec![],
            ),
            ("fix the md files and .mdx pages, todo.mdx", vec![]),
            // A quote can hold one name or a sentence.
            (
                "work through `release notes.md`",
                vec!["release notes.md", "notes.md"],
            ),
            (
                "it's in \"todo.md\", he's sure. 'do a.md\nor b.md'",
                vec!["todo.md", "a.md", "b.md"],
            ),
        ] {
            let named = named_markdown(message, "/home/mia/dates");
            let named: Vec<_> = named.iter().map(ToString::to_string).collect();
            assert_eq!(named, names, "{message}");
        }
        let message = "do /home/mia/My Dates/todo.md and '/home/mia/My Dates/the plan.md', \
                       not /old/home/mia/My Dates/b.md";
        let named = named_markdown(message, "/home/mia/My Dates");
        let named: Vec<_> = named.iter().map(ToString::to_string).collect();
        assert_eq!(named, ["todo.md", "the plan.md", "plan.md", "Dates/b.md"]);
    }
}
