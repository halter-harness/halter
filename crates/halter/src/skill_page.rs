//! What `halter skills review` shows of a skill before the user answers.

use std::fmt::Write as _;

use halter_core::extensions::SkillPlace;
use halter_core::pinned_files::FolderFile;
use halter_core::skills::{SKILL_FILE, Skill};

use crate::ui::checkpoint_words::size;
use crate::ui::gate_question::shown_in_order;
use crate::ui::item_lines::wrap;

/// What every row of a file starts with, so nothing in one can pass for Halter's own words.
const FILE_MARGIN: &str = "  | ";

/// The columns before the value of a named row.
const VALUE_COLUMN: usize = 15;

/// The columns the longest path may take before its size moves right.
const PATH_COLUMNS: usize = 32;

/// Where a skill of each place is, as a person says it.
pub(crate) fn place_words(from: SkillPlace) -> &'static str {
    match from {
        SkillPlace::Workspace => ".agents/skills in this project",
        SkillPlace::Home => "~/.agents/skills",
    }
}

/// All there is to read about `skill` before a yes, in rows of at most `width` columns: what it
/// says it is for, its folder, its files and the whole text that the model reads.
pub(crate) fn skill_page(skill: &Skill, width: usize) -> String {
    let mut page = format!("\nSkill {}\n\n", skill.name);
    let folder = shown_in_order(&skill.folder.to_string_lossy());
    for (name, value) in [
        ("Description", skill.description.as_str()),
        ("Source", place_words(skill.from)),
        ("Folder", &folder),
    ] {
        page.push_str(&named_rows(name, value, width));
    }
    // Writing to a String cannot fail.
    let _ = writeln!(page, "\n{:<PATH_COLUMNS$}   {:>9}", "File", "Size");
    for (path, file) in &skill.files {
        let _ = writeln!(page, "{}", file_row(path, file));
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
        let inside = std::str::from_utf8(&file.bytes).map_or_else(
            |_| "This file is not text, so it can't be shown here.\n".to_owned(),
            |inside| in_the_margin(inside, width),
        );
        // Writing to a String cannot fail.
        let _ = write!(text, "\nThe file {}:\n\n{inside}", shown_in_order(path));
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

/// A file's path, its size, and whether it is a program.
fn file_row(path: &str, file: &FolderFile) -> String {
    let path = shown_in_order(path);
    let size = size(file.bytes.len().try_into().unwrap_or(u64::MAX));
    let program = if file.executable {
        "   can run as a program"
    } else {
        ""
    };
    format!("{path:<PATH_COLUMNS$}   {size:>9}{program}")
}

/// A file's text with each row behind the margin, and with the characters that don't show or that
/// change the order of others written out.
fn in_the_margin(text: &str, width: usize) -> String {
    // A row that the terminal wrapped itself would start outside the margin.
    let width = width.saturating_sub(FILE_MARGIN.len()).max(1);
    let shown = |line: &str| shown_in_order(&line.replace('\t', "    "));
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
             File                                    Size\n\
             SKILL.md                            32 bytes\n\
             scripts/fill.py                       2.0 KB   can run as a program\n\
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
    fn no_row_of_a_skill_leaves_the_margin_or_hides_what_it_says() {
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
                ("logo.png", &[0xff, 0xd8], false),
            ],
        );
        assert_eq!(
            other_files(&skill, 80),
            "\nThe file a.py:\n\n  | print(1)\n\
             \nThe file logo.png:\n\nThis file is not text, so it can't be shown here.\n"
        );
    }
}
