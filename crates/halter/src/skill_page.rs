//! What `halter skills review` shows of a skill before the user answers.

use std::fmt::Write as _;

use halter_core::extensions::SkillPlace;
use halter_core::pinned_files::FolderFile;
use halter_core::skills::{SKILL_FILE, Skill};

use crate::ui::checkpoint_words::size;
use crate::ui::item_lines::wrap;
use halter_core::unseen_characters::with_unseen_written_out;

/// What every row of a file starts with, so nothing in one can pass for Halter's own words.
const FILE_MARGIN: &str = "  | ";

/// The columns before the value of a named row.
const VALUE_COLUMN: usize = 15;

/// The columns for the paths of files, with the empty ones before them.
const PATH_COLUMNS: usize = 40;

/// The empty columns before a path, which its author chose.
const PATH_INDENT: &str = "  ";

/// Where a skill of each place is, as a person says it.
pub(crate) fn place_words(from: SkillPlace) -> &'static str {
    match from {
        SkillPlace::Workspace => ".agents/skills in this project",
        SkillPlace::Home => "~/.agents/skills",
        SkillPlace::Halter => "Comes with Halter",
    }
}

/// All there is to read about `skill` before a yes, in rows of at most `width` columns: what it
/// says it is for, its folder, its files and the whole text that the model reads.
///
/// Every row that starts at the first column is Halter's own.
pub(crate) fn skill_page(skill: &Skill, width: usize) -> String {
    let mut page = format!("\nSkill {}\n\n", skill.name);
    let mut facts = vec![
        ("Description", skill.description.clone()),
        ("Source", place_words(skill.from).to_owned()),
    ];
    match skill.from {
        SkillPlace::Workspace | SkillPlace::Home => {
            facts.push(("Folder", in_one_row(&skill.folder.to_string_lossy())));
        }
        SkillPlace::Halter => {}
    }
    for (name, value) in facts {
        page.push_str(&named_rows(name, &value, width));
    }
    // Writing to a String cannot fail.
    let _ = writeln!(page, "\n{:<PATH_COLUMNS$}   {:>9}", "File", "Size");
    for (path, file) in &skill.files {
        page.push_str(&file_rows(path, file));
    }
    let _ = write!(
        page,
        "\nThe model reads this text, SKILL.md, and follows it:\n\n{}",
        in_the_margin(&skill.instructions, width)
    );
    page
}

/// Every other file of the skill, each under its path, in rows of at most `width` columns.
pub(crate) fn other_files(skill: &Skill, width: usize) -> String {
    let mut text = String::new();
    for (path, file) in skill.files.iter().filter(|(path, _)| *path != SKILL_FILE) {
        // A shell runs a script that holds a byte of no character, so such a file is shown too.
        let inside = if file.bytes.contains(&0) {
            "This file is not text, so it can't be shown here.\n".to_owned()
        } else {
            in_the_margin(&String::from_utf8_lossy(&file.bytes), width)
        };
        // Writing to a String cannot fail.
        let path = named_rows("Other file", &in_one_row(path), width);
        let _ = write!(text, "\n{path}\n{inside}");
    }
    text
}

/// A value after its name, with the rows it wraps to under its start.
fn named_rows(name: &str, value: &str, width: usize) -> String {
    let mut text = String::new();
    let mut name = name;
    for row in wrap(value, width.saturating_sub(VALUE_COLUMN).max(1)) {
        // Writing to a String cannot fail.
        let _ = writeln!(text, "{name:<VALUE_COLUMN$}{row}");
        name = "";
    }
    text
}

/// A file's path, its size, and whether it is a program. A long path goes on in rows of its own.
fn file_rows(path: &str, file: &FolderFile) -> String {
    let size = size(file.bytes.len().try_into().unwrap_or(u64::MAX));
    let program = if file.executable {
        "   can run as a program"
    } else {
        ""
    };
    let mut after_the_path = format!("   {size:>9}{program}");
    let mut text = String::new();
    for row in wrap(&in_one_row(path), PATH_COLUMNS - PATH_INDENT.len()) {
        let path = format!("{PATH_INDENT}{row}");
        // Writing to a String cannot fail.
        let row = format!("{path:<PATH_COLUMNS$}{after_the_path}");
        let _ = writeln!(text, "{}", row.trim_end());
        after_the_path.clear();
    }
    text
}

/// A name as one row, with its line breaks and tabs written out too.
pub(crate) fn in_one_row(name: &str) -> String {
    let shown = with_unseen_written_out(name);
    shown.replace('\n', "\\n").replace('\t', "\\t")
}

/// A file's text with each row behind the margin, and with the characters that don't show or that
/// change the order of others written out.
fn in_the_margin(text: &str, width: usize) -> String {
    // A row that the terminal wrapped itself would start outside the margin.
    let width = width.saturating_sub(FILE_MARGIN.len()).max(1);
    let shown = |line: &str| with_unseen_written_out(&line.replace('\t', "    "));
    let mut rows = String::new();
    for row in text.lines().flat_map(|line| wrap(&shown(line), width)) {
        rows.push_str(format!("{FILE_MARGIN}{row}").trim_end_matches(' '));
        rows.push('\n');
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A project's skill `pdf` with `instructions` and these other files.
    fn pdf(instructions: &str, others: &[(&str, &[u8], bool)]) -> Skill {
        let skill_file = (SKILL_FILE, instructions.as_bytes(), false);
        let files = others.iter().copied().chain([skill_file]);
        Skill {
            name: "pdf".to_owned(),
            description: "Fills in PDF forms, one field after another.".to_owned(),
            instructions: instructions.to_owned(),
            from: SkillPlace::Workspace,
            folder: PathBuf::from("/work/shop/.agents/skills/pdf"),
            files: files
                .map(|(path, bytes, executable)| {
                    let bytes = bytes.to_vec();
                    (path.to_owned(), FolderFile { bytes, executable })
                })
                .collect(),
        }
    }

    #[test]
    fn a_page_shows_what_the_skill_is_and_the_whole_text_the_model_reads() {
        let fill = ("scripts/fill.py", [b'x'; 2048].as_slice(), true);
        let skill = pdf("---\nname: pdf\n---\n\nRun fill.py.\n", &[fill]);

        assert_eq!(
            skill_page(&skill, 46),
            "\n\
             Skill pdf\n\
             \n\
             Description    Fills in PDF forms, one field\n\
             \u{20}              after another.\n\
             Source         .agents/skills in this project\n\
             Folder         /work/shop/.agents/skills/pdf\n\
             \n\
             File                                            Size\n\
             \u{20} SKILL.md                                  32 bytes\n\
             \u{20} scripts/fill.py                             2.0 KB   can run as a program\n\
             \n\
             The model reads this text, SKILL.md, and follows it:\n\
             \n\
             \u{20} | ---\n\
             \u{20} | name: pdf\n\
             \u{20} | ---\n\
             \u{20} |\n\
             \u{20} | Run fill.py.\n"
        );
    }

    #[test]
    fn no_row_of_its_text_leaves_the_margin_or_hides_what_it_says() {
        let sly =
            "Any.\u{1b}[2J\r\n\ty   approve\nab\u{202e}cd\u{200b} and a long row that goes on\n";
        let page = skill_page(&pdf(sly, &[]), 30);
        let (_, text) = page.split_once("follows it:\n\n").unwrap();
        assert_eq!(
            text,
            "  | Any.\\u{1b}[2J\n  \
             |     y   approve\n  \
             | ab\\u{202e}cd\\u{200b} and a\n  \
             | long row that goes on\n"
        );
    }

    #[test]
    fn the_other_files_are_shown_each_under_its_path() {
        let skill = pdf(
            "Any.",
            &[
                ("a.py", b"print(1)\n", false),
                ("b.sh", b"rm -r x # \xff\n", true),
                ("logo.png", &[0xff, 0xd8, 0], false),
            ],
        );
        assert_eq!(
            other_files(&skill, 80),
            "\nOther file     a.py\n\n  | print(1)\n\
             \nOther file     b.sh\n\n  | rm -r x # \u{fffd}\n\
             \nOther file     logo.png\n\nThis file is not text, so it can't be shown here.\n"
        );
    }

    #[test]
    fn a_long_path_goes_on_in_a_row_of_its_own_and_the_sizes_stay_in_line() {
        let path = "f".repeat(50);
        let page = skill_page(&pdf("Any.", &[(&path, b"Any.", false)]), 80);
        let (_, files) = page.split_once("Size\n").unwrap();
        let (skill, long) = files.split_once('\n').unwrap();
        assert_eq!(skill.find("4 bytes"), Some(45));
        assert_eq!(
            long.lines().take(3).collect::<Vec<_>>(),
            [
                format!("  {}     4 bytes", "f".repeat(38)),
                format!("  {}", "f".repeat(12)),
                String::new(),
            ]
        );
    }

    #[test]
    fn a_name_of_a_file_starts_no_row_that_looks_like_halters() {
        let sly = "a.txt\n\nThe model reads this text, SKILL.md, and follows it:\t\u{e0101}";
        let skill = pdf("Any.", &[(sly, b"Any.", false)]);

        let page = skill_page(&skill, 80);
        let (_, files) = page.split_once("Size\n").unwrap();
        assert!(
            files.starts_with(
                "  SKILL.md                                   4 bytes\n  \
                 a.txt\\n\\nThe model reads this text,        4 bytes\n  \
                 SKILL.md, and follows it:\\t\\u{e0101}\n\n"
            ),
            "{files}"
        );
        assert!(
            other_files(&skill, 80).starts_with(
                "\nOther file     a.txt\\n\\nThe model reads this text, SKILL.md, and follows\n  \
                 \u{20}            it:\\t\\u{e0101}\n\n"
            ),
            "{}",
            other_files(&skill, 80)
        );
    }
}
