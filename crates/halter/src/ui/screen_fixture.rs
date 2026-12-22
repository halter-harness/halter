//! Compares what the UI's tests draw with the fixtures in `tests/fixtures/screen`.

use std::path::PathBuf;

use ratatui::buffer::Buffer;

use crate::ui::theme::DARK;

/// The screen's text, one row a line, with the spaces at each row's end dropped.
pub(crate) fn text(buffer: &Buffer) -> String {
    let area = buffer.area;
    let mut rows = Vec::new();
    for y in 0..area.height {
        let row: String = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
        rows.push(row.trim_end().to_owned());
    }
    rows.join("\n") + "\n"
}

/// Where the screen has fills, one character a cell: `b` for the prompt's band, `w` for the
/// writing area, `h` for a list's chosen row, `r` and `a` for removed and added lines, `c`
/// for the cursor and a space for none.
pub(crate) fn fills(buffer: &Buffer) -> String {
    let area = buffer.area;
    let mut rows = Vec::new();
    for y in 0..area.height {
        let row: String = (0..area.width)
            .map(|x| match buffer[(x, y)].bg {
                fill if fill == DARK.band_fill => 'b',
                fill if fill == DARK.writing_fill => 'w',
                fill if fill == DARK.chosen_fill => 'h',
                fill if fill == DARK.removed_fill => 'r',
                fill if fill == DARK.added_fill => 'a',
                fill if fill == DARK.text => 'c',
                fill if fill == DARK.background => ' ',
                _ => '?',
            })
            .collect();
        rows.push(row.trim_end().to_owned());
    }
    rows.join("\n") + "\n"
}

/// Compares the screen's text with a fixture, or rewrites the fixture when `HALTER_BLESS` is
/// set.
pub(crate) fn assert_fixture(name: &str, buffer: &Buffer) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/screen")
        .join(format!("{name}.txt"));
    let got = format!("{}--- fills\n{}", text(buffer), fills(buffer));
    if std::env::var_os("HALTER_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().expect("the path has a folder"))
            .expect("the fixtures folder is writable");
        std::fs::write(&path, &got).expect("the fixture is writable");
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{} is missing; HALTER_BLESS=1 writes it", path.display()));
    assert_eq!(got, want, "the screen differs from {}", path.display());
}
