//! The files that can follow an `@`: finding them, and which of them fit what is typed.
//!
//! Git is not asked, since a project's own settings can have it run a program.

use std::fs;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

/// The most files looked at in a project or a folder.
const MOST_FILES: usize = 200_000;

/// The most rows the list has.
const ROWS: usize = 8;

/// A file or a folder that the list can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedFile {
    /// What stands after the `@`: a path from the project, or one from `~/`, `/` or `../`. That of a
    /// folder ends in a slash.
    pub(crate) name: String,
    /// Its size in bytes, or none for a folder.
    pub(crate) size: Option<u64>,
    /// Its name in lower case. A list of 100,000 names is matched on every key.
    lower: String,
}

impl ListedFile {
    /// The file `name` of `size` bytes, or the folder when it has none.
    pub(crate) fn new(name: String, size: Option<u64>) -> ListedFile {
        let lower = name.to_lowercase();
        ListedFile { name, size, lower }
    }
}

/// The files of the project in `workspace`, without those that its `.gitignore` leaves out, those
/// with a name that starts with a dot and those that are hidden from commands, as `hides` says.
///
/// A folder that can't be read is left out. This stops at 200,000 files.
pub(crate) fn project_files(workspace: &Path, hides: impl Fn(&Path) -> bool) -> Vec<ListedFile> {
    let is_in_a_repository = workspace
        .ancestors()
        .any(|folder| folder.join(".git").exists());
    WalkBuilder::new(workspace)
        // A project with no repository can still have the file, and then that of a folder above says
        // nothing about it. In one, the files up to its top folder count, as they do for git.
        .require_git(is_in_a_repository)
        .parents(is_in_a_repository)
        .build()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.path().strip_prefix(workspace).ok()?.to_str()?;
            listed(entry.path(), name.to_owned(), &hides).filter(|file| file.size.is_some())
        })
        .take(MOST_FILES)
        .collect()
}

/// The files and folders in `folder`, which is typed as `typed`. One that is hidden from commands, as
/// `hides` says, is left out. A folder that can't be read has none.
pub(crate) fn folder_files(
    folder: &Path,
    typed: &str,
    hides: impl Fn(&Path) -> bool,
) -> Vec<ListedFile> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = format!("{typed}{}", entry.file_name().to_str()?);
            listed(&entry.path(), name, &hides)
        })
        .take(MOST_FILES)
        .collect()
}

/// The file or folder at `path`, or none when it is neither, is hidden, or has a line break in its
/// name, which the writing area would break.
fn listed(path: &Path, name: String, hides: impl Fn(&Path) -> bool) -> Option<ListedFile> {
    let metadata = fs::metadata(path).ok()?;
    if name.is_empty() || name.contains(['\n', '\r']) || hides(path) {
        return None;
    }
    if metadata.is_dir() {
        return Some(ListedFile::new(name + "/", None));
    }
    metadata
        .is_file()
        .then(|| ListedFile::new(name, Some(metadata.len())))
}

/// The folder part of a name that leads out of the project, such as `~/Downloads/` of
/// `~/Downloads/con`. None for a name in the project, whose files are listed all at once.
pub(crate) fn outer_folder(typed: &str) -> Option<&str> {
    let leads_out = ["~/", "/", "../"]
        .iter()
        .any(|start| typed.starts_with(start));
    let end = typed.rfind('/')? + 1;
    leads_out.then_some(&typed[..end])
}

/// Where the file typed as `typed` is, when `~` stands for `home`. A relative path starts from
/// `workspace`.
pub(crate) fn path_of(typed: &str, workspace: &Path, home: Option<&Path>) -> PathBuf {
    match (typed.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        (Some(_) | None, _) => workspace.join(typed),
    }
}

/// The files that fit `typed`, the best first, at most as many as the list has rows.
///
/// A file fits when its path has the letters of `typed` in their order, whatever their case. One with
/// them in its own name comes before one with some of them in its folders, one with them side by side
/// before one with others between, and then a short path before a long one. A name that starts with a
/// dot fits only when `typed` starts with one too.
pub(crate) fn best<'a>(files: &'a [ListedFile], typed: &str) -> Vec<&'a ListedFile> {
    // The folder that is listed is the same for all of them, so it says nothing.
    let lower = typed.to_lowercase();
    let folder = outer_folder(&lower).map_or(0, str::len);
    let typed = lower[folder..].to_owned();
    let mut fitting: Vec<(u8, usize, &ListedFile)> = files
        .iter()
        .filter_map(|file| {
            let path = file.lower.get(folder..)?;
            // The many dotted names of a home folder would crowd out the rest.
            let is_left_out = path.starts_with('.') && !typed.starts_with('.');
            let fit = if is_left_out { None } else { fit(path, &typed) };
            Some((fit?, file.name.len(), file))
        })
        .collect();
    let order = |one: &(u8, usize, &ListedFile), other: &(u8, usize, &ListedFile)| {
        (one.0, one.1, &one.2.name).cmp(&(other.0, other.1, &other.2.name))
    };
    if fitting.len() > ROWS {
        fitting.select_nth_unstable_by(ROWS, order);
        fitting.truncate(ROWS);
    }
    fitting.sort_unstable_by(order);
    fitting.into_iter().map(|(_, _, file)| file).collect()
}

/// How well `path` fits `typed`, both in lower case: 0 is best. None when it doesn't.
fn fit(path: &str, typed: &str) -> Option<u8> {
    if !has_in_order(path, typed) {
        return None;
    }
    let own_name = path.trim_end_matches('/');
    let own_name = own_name.rsplit('/').next().unwrap_or(own_name);
    Some(if own_name.starts_with(typed) {
        0
    } else if own_name.contains(typed) {
        1
    } else if has_in_order(own_name, typed) {
        2
    } else if path.contains(typed) {
        3
    } else {
        4
    })
}

/// Whether `name` has the letters of `typed` in their order.
fn has_in_order(name: &str, typed: &str) -> bool {
    let mut rest = name;
    typed.chars().all(|wanted| {
        let Some(at) = rest.find(wanted) else {
            return false;
        };
        rest = &rest[at + wanted.len_utf8()..];
        true
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A folder of its own for a test, removed with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let name = format!("halter-file-list-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            fs::create_dir_all(&folder).expect("the folder can be made");
            Folder(folder)
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            let folder = path.parent().expect("a file is in a folder");
            fs::create_dir_all(folder).expect("the folder can be made");
            fs::write(path, text).expect("the file can be written");
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            // The test is over, and what is left does no harm.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sorted(mut files: Vec<ListedFile>) -> Vec<(String, Option<u64>)> {
        files.sort_by(|one, other| one.name.cmp(&other.name));
        files
            .into_iter()
            .map(|file| (file.name, file.size))
            .collect()
    }

    fn named(names: &[&str]) -> Vec<ListedFile> {
        names
            .iter()
            .map(|name| ListedFile::new((*name).to_owned(), Some(1)))
            .collect()
    }

    fn best_names<'a>(files: &'a [ListedFile], typed: &str) -> Vec<&'a str> {
        best(files, typed)
            .into_iter()
            .map(|file| file.name.as_str())
            .collect()
    }

    #[test]
    fn a_projects_list_leaves_out_what_is_ignored_dotted_or_hidden() {
        let project = Folder::new("project");
        project.write(".gitignore", "build/\n*.log\n");
        project.write("src/main.rs", "fn main() {}");
        project.write("shots/a bar.png", "12345");
        project.write("build/out.png", "");
        project.write("run.log", "");
        project.write(".env", "KEY=made-up");
        project.write("keys/server.pem", "made up");
        project.write("two\nlines.png", "");
        let keys = project.0.join("keys/server.pem");

        let files = project_files(&project.0, |path| path == keys);

        assert_eq!(
            sorted(files),
            [
                ("shots/a bar.png".to_owned(), Some(5)),
                ("src/main.rs".to_owned(), Some(12)),
            ]
        );
    }

    #[test]
    fn a_folder_above_the_repository_leaves_nothing_out() {
        let above = Folder::new("above");
        above.write(".gitignore", "*\n");
        above.write("dates/src/main.rs", "");
        above.write("dates/.gitignore", "build/\n");
        above.write("dates/build/out.png", "");
        let project = above.0.join("dates");
        let names = || {
            let files = sorted(project_files(&project, |_| false));
            files.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
        };

        assert_eq!(names(), ["src/main.rs"], "with no repository");
        fs::create_dir(project.join(".git")).expect("the folder can be made");
        assert_eq!(names(), ["src/main.rs"], "in one");

        let inside = project_files(&project.join("src"), |_| false);
        assert_eq!(sorted(inside), [("main.rs".to_owned(), Some(0))]);
    }

    #[test]
    fn dotted_names_of_a_folder_wait_for_a_dot() {
        let files = named(&["~/.npm/", "~/Downloads/", "~/.zshrc"]);

        assert_eq!(best_names(&files, "~/"), ["~/Downloads/"]);
        assert_eq!(best_names(&files, "~/z"), [] as [&str; 0]);
        assert_eq!(best_names(&files, "~/."), ["~/.npm/", "~/.zshrc"]);
    }

    #[test]
    fn a_folders_list_names_its_files_as_typed_and_its_folders_with_a_slash() {
        let folder = Folder::new("folder");
        folder.write("Downloads/bill.pdf", "123");
        folder.write("Downloads/old/bill.pdf", "123");
        folder.write("Downloads/secret.txt", "made up");
        symlink("bill.pdf", folder.0.join("Downloads/link.pdf")).expect("a link can be made");
        symlink("gone.pdf", folder.0.join("Downloads/broken.pdf")).expect("a link can be made");
        let downloads = folder.0.join("Downloads");
        let secret = downloads.join("secret.txt");

        let files = folder_files(&downloads, "~/Downloads/", |path| path == secret);

        assert_eq!(
            sorted(files),
            [
                ("~/Downloads/bill.pdf".to_owned(), Some(3)),
                ("~/Downloads/link.pdf".to_owned(), Some(3)),
                ("~/Downloads/old/".to_owned(), None),
            ]
        );
        assert_eq!(
            folder_files(&folder.0.join("none"), "/none/", |_| false),
            []
        );
    }

    #[test]
    fn a_name_that_fits_better_comes_first() {
        let files = named(&[
            "about/cat/rust.md",
            "xbarx/one.md",
            "docs/b-a-r.md",
            "docs/the-bar.md",
            "docs/Bar.md",
            "docs/much-longer/bar.md",
            "docs/other.md",
        ]);

        assert_eq!(
            best_names(&files, "bar"),
            [
                "docs/Bar.md",
                "docs/much-longer/bar.md",
                "docs/the-bar.md",
                "docs/b-a-r.md",
                "xbarx/one.md",
                "about/cat/rust.md",
            ]
        );
        assert_eq!(best_names(&files, "BAR")[0], "docs/Bar.md");
        assert_eq!(
            best_names(&files, "docs/o"),
            ["docs/other.md", "docs/much-longer/bar.md"]
        );
        assert_eq!(best_names(&files, "barz"), [] as [&str; 0]);
        // Each letter counts once.
        assert_eq!(best_names(&named(&["bar"]), "bb"), [] as [&str; 0]);
    }

    #[test]
    fn the_list_has_eight_rows_of_the_shortest_paths_first() {
        let names: Vec<String> = (1..=12).rev().map(|n| "a".repeat(n)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();

        let files = named(&names);

        let wanted: Vec<String> = (1..=8).map(|n| "a".repeat(n)).collect();
        assert_eq!(best_names(&files, ""), wanted);
        // The last eight are as many as there are rows.
        assert_eq!(best_names(&files[4..], ""), wanted);
    }

    #[test]
    fn the_folder_that_is_listed_does_not_count_as_fitting() {
        let files = named(&["~/Downloads/a.png", "~/Downloads/window.png"]);

        assert_eq!(
            best_names(&files, "~/Downloads/wind"),
            ["~/Downloads/window.png"]
        );
        assert_eq!(best_names(&files, "~/Downloads/load"), [] as [&str; 0]);
    }

    #[test]
    fn only_a_name_that_leads_out_of_the_project_has_a_folder_of_its_own() {
        for (typed, folder) in [
            ("~/Downloads/con", Some("~/Downloads/")),
            ("~/", Some("~/")),
            ("/tmp/a.png", Some("/tmp/")),
            ("../other/a.png", Some("../other/")),
            ("~", None),
            ("src/main.rs", None),
            ("..", None),
        ] {
            assert_eq!(outer_folder(typed), folder, "{typed}");
        }
    }

    #[test]
    fn a_tilde_is_the_home_folder_and_a_relative_path_starts_in_the_project() {
        let project = Path::new("/work/dates");
        let home = Some(Path::new("/home/dev"));

        for (typed, path) in [
            ("~/a.png", "/home/dev/a.png"),
            ("/tmp/a.png", "/tmp/a.png"),
            ("shots/a.png", "/work/dates/shots/a.png"),
        ] {
            assert_eq!(path_of(typed, project, home), Path::new(path));
        }
        assert_eq!(
            path_of("~/a.png", project, None),
            Path::new("/work/dates/~/a.png")
        );
    }
}
