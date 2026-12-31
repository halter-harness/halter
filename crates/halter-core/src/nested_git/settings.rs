//! Reads the text of a repository's `config` file, and takes out what a command added that could
//! make Git start a program.
//!
//! Many settings start a program, and new versions of Git bring more. So this goes by a list of
//! settings that are known to start none, and by lines written the way Git writes them. All else
//! counts as able to start one.

use std::collections::BTreeSet;

/// The files in a repository's own folder that Git reads settings from.
pub(crate) const SETTINGS_FILES: [&str; 2] = ["config", "config.worktree"];

/// How a finding names a line that is not written the way Git writes one.
const UNUSUAL_LINES: &str = "unusual lines in config";

/// A setting, with the names that Git reads in any letter case in small letters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Setting {
    section: String,
    /// The name in quotes, as in `[remote "origin"]`.
    subsection: Option<String>,
    key: String,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LineKind {
    /// Nothing, a comment or the head of a section.
    Nothing,
    Setting(Setting),
    /// Something else, which Git may read otherwise than this does, with the section it is in when
    /// that is certain.
    Unusual(Option<(String, Option<String>)>),
}

struct ConfigLine<'a> {
    bytes: &'a [u8],
    kind: LineKind,
}

/// A config file without what a command added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cleaned {
    /// The text to put in the file.
    pub(crate) text: Vec<u8>,
    /// What is not in it any more, for a person.
    pub(crate) removed: Vec<String>,
}

/// `after` without the settings that could start a program and are not in `before`, which is what
/// the file held before the command. None when there are none.
///
/// Such a setting that the command changed is back as it was. When a line can't be read for certain,
/// and is not one of those that were there in the same order before, all of `before` is back.
///
/// `is_good_worktree` says whether the folder that a `core.worktree` names is one that the
/// repository may write. It is asked about one that was there before too, since the folder can be
/// another one now.
pub(crate) fn without_new_programs(
    before: &[u8],
    after: &[u8],
    is_good_worktree: &dyn Fn(&str) -> bool,
) -> Option<Cleaned> {
    let old = lines(before);
    let new = lines(after);
    if !unusual(&old).eq(unusual(&new)) {
        return Some(Cleaned {
            text: before.to_vec(),
            removed: vec![UNUSUAL_LINES.to_owned()],
        });
    }
    let before: BTreeSet<&Setting> = settings(&old).collect();
    let was_there = |setting: &Setting| before.contains(setting);
    let (dropped, kept): (Vec<_>, Vec<_>) = new.iter().partition(|line| match &line.kind {
        LineKind::Setting(setting) if is_worktree(setting) => !is_good_worktree(&setting.value),
        LineKind::Setting(setting) => !starts_no_program(setting) && !was_there(setting),
        LineKind::Nothing | LineKind::Unusual(_) => false,
    });
    if dropped.is_empty() {
        return None;
    }
    let mut text: Vec<u8> = Vec::new();
    for line in &kept {
        text.extend_from_slice(line.bytes);
    }
    let dropped: Vec<&Setting> = settings(dropped).collect();
    let names: BTreeSet<_> = dropped.iter().map(|setting| name_of(setting)).collect();
    let is_kept: BTreeSet<&Setting> = settings(kept).collect();
    // The good ones with those names that were there before and are gone.
    for line in &old {
        let LineKind::Setting(setting) = &line.kind else {
            continue;
        };
        let is_good = !is_worktree(setting) || is_good_worktree(&setting.value);
        if names.contains(&name_of(setting)) && !is_kept.contains(setting) && is_good {
            put_back(&mut text, setting, line.bytes);
        }
    }
    let mut told = BTreeSet::new();
    let removed = dropped
        .into_iter()
        .filter(|setting| told.insert(name_of(setting)));
    Some(Cleaned {
        text,
        removed: removed.map(shown).collect(),
    })
}

/// Adds `setting` to `text` as the line `bytes` that it was, below a head of its own.
fn put_back(text: &mut Vec<u8>, setting: &Setting, bytes: &[u8]) {
    if !text.ends_with(b"\n") {
        text.push(b'\n');
    }
    let head = match &setting.subsection {
        Some(subsection) => format!("[{} \"{subsection}\"]\n", setting.section),
        None => format!("[{}]\n", setting.section),
    };
    text.extend_from_slice(head.as_bytes());
    text.extend_from_slice(bytes);
}

type Name<'a> = (&'a str, Option<&'a str>, &'a str);

fn name_of(setting: &Setting) -> Name<'_> {
    let subsection = setting.subsection.as_deref();
    (&setting.section, subsection, &setting.key)
}

/// The lines that can't be read for certain, each with its section.
fn unusual<'a>(
    lines: &'a [ConfigLine<'_>],
) -> impl Iterator<Item = (&'a [u8], &'a Option<(String, Option<String>)>)> {
    lines.iter().filter_map(|line| match &line.kind {
        LineKind::Unusual(section) => Some((line.bytes, section)),
        LineKind::Nothing | LineKind::Setting(_) => None,
    })
}

/// The values of `core.worktree` in `text`.
pub(crate) fn worktrees(text: &[u8]) -> Vec<String> {
    let lines = lines(text);
    let worktrees = settings(&lines).filter(|setting| is_worktree(setting));
    worktrees.map(|setting| setting.value.clone()).collect()
}

/// What the settings in `text` name that can change what Git runs: programs, and files with more settings,
/// which come first. Lines that Git itself would not write are left out.
pub(crate) fn named_by_settings(text: &[u8]) -> (Vec<String>, Vec<String>) {
    let lines = lines(text);
    // A folder that the user trusts is no program.
    let counts = |setting: &&Setting| setting.section != "safe" && !starts_no_program(setting);
    let (included, others): (Vec<_>, Vec<_>) =
        settings(&lines).filter(counts).partition(|setting| {
            matches!(setting.section.as_str(), "include" | "includeif") && setting.key == "path"
        });
    let values = |settings: Vec<&Setting>| {
        let values = settings.into_iter();
        let values = values.map(|setting| setting.value.trim_matches('"').to_owned());
        values.filter(|value| !value.is_empty()).collect()
    };
    (values(included), values(others))
}

/// Whether a repository with the settings `text` could fetch from or push to a folder on this
/// machine, or nobody can say.
pub(crate) fn can_name_a_folder(text: &[u8]) -> bool {
    lines(text).iter().any(|line| match &line.kind {
        LineKind::Nothing => false,
        LineKind::Unusual(_) => true,
        LineKind::Setting(setting) => {
            let value = setting.value.as_str();
            match (setting.section.as_str(), setting.key.as_str()) {
                ("remote" | "submodule", "url" | "pushurl") => !is_elsewhere(value),
                // The name of a remote, or this repository as `.`, or an address.
                ("branch", "remote" | "pushremote") => value.contains('/') && !is_elsewhere(value),
                _ => false,
            }
        }
    })
}

/// Whether Git takes `address` for one on another machine.
fn is_elsewhere(address: &str) -> bool {
    match address.split_once(':') {
        Some((before, _)) => !before.contains(['/', '"']) && !before.eq_ignore_ascii_case("file"),
        None => false,
    }
}

fn settings<'a>(
    lines: impl IntoIterator<Item = &'a ConfigLine<'a>>,
) -> impl Iterator<Item = &'a Setting> {
    lines.into_iter().filter_map(|line| match &line.kind {
        LineKind::Setting(setting) => Some(setting),
        LineKind::Nothing | LineKind::Unusual(_) => None,
    })
}

fn shown(setting: &Setting) -> String {
    match &setting.subsection {
        Some(subsection) => format!("{}.{subsection}.{}", setting.section, setting.key),
        None => format!("{}.{}", setting.section, setting.key),
    }
}

/// The lines of a config file, each with its line end.
///
/// After one that can't be read for certain, nobody knows the section until the next head, and a
/// line that a backslash joins to it can't be read either.
fn lines(text: &[u8]) -> Vec<ConfigLine<'_>> {
    let mut section: Option<(String, Option<String>)> = None;
    let mut is_joined = false;
    text.split_inclusive(|&byte| byte == b'\n')
        .map(|bytes| {
            let written = read_line(bytes).filter(|_| !is_joined);
            is_joined = bytes.trim_ascii_end().ends_with(b"\\");
            let kind = match (written, &section) {
                (Some(Written::Nothing), _) => LineKind::Nothing,
                (Some(Written::Head { name, subsection }), _) => {
                    section = Some((name, subsection));
                    LineKind::Nothing
                }
                (Some(Written::Entry { key, value }), Some((section, subsection))) => {
                    LineKind::Setting(Setting {
                        section: section.clone(),
                        subsection: subsection.clone(),
                        key,
                        value,
                    })
                }
                (Some(Written::Entry { .. }) | None, _) => LineKind::Unusual(section.take()),
            };
            ConfigLine { bytes, kind }
        })
        .collect()
}

/// What one line says by itself.
enum Written {
    Nothing,
    Head {
        name: String,
        subsection: Option<String>,
    },
    Entry {
        key: String,
        value: String,
    },
}

/// Reads one line, or returns none when it is not written as Git writes one. A backslash at its end
/// joins the next line to it, and a head can have a setting after it on the same line. Git writes
/// neither.
fn read_line(bytes: &[u8]) -> Option<Written> {
    let line = std::str::from_utf8(bytes).ok()?;
    let line = line.strip_suffix('\n').unwrap_or(line);
    let line = line.strip_suffix('\r').unwrap_or(line);
    let is_control = |character: char| character.is_control() && character != '\t';
    if line.ends_with('\\') || line.contains(is_control) {
        return None;
    }
    let line = line.trim_matches([' ', '\t']);
    if line.is_empty() || line.starts_with(['#', ';']) {
        return Some(Written::Nothing);
    }
    if let Some(head) = line.strip_prefix('[') {
        return read_head(head.strip_suffix(']')?);
    }
    let (key, value) = match line.split_once('=') {
        Some((key, value)) => (key.trim_end_matches([' ', '\t']), value),
        None => (line, ""),
    };
    is_name(key).then(|| Written::Entry {
        key: key.to_ascii_lowercase(),
        value: value.trim_matches([' ', '\t']).to_owned(),
    })
}

/// Reads what stands between the brackets of a section's head.
fn read_head(head: &str) -> Option<Written> {
    let (name, subsection) = match head.split_once([' ', '\t']) {
        Some((name, quoted)) => {
            let quoted = quoted.trim_matches([' ', '\t']);
            let subsection = quoted.strip_prefix('"')?.strip_suffix('"')?;
            if subsection.contains(['"', '\\']) {
                return None;
            }
            (name, Some(subsection.to_owned()))
        }
        None => (head, None),
    };
    is_name(name).then(|| Written::Head {
        name: name.to_ascii_lowercase(),
        subsection,
    })
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn is_worktree(setting: &Setting) -> bool {
    setting.section == "core" && setting.subsection.is_none() && setting.key == "worktree"
}

/// Whether Git is known to start no program for the setting `name`, as in `remote.origin.url`, when
/// it has this `value`.
pub(crate) fn setting_starts_no_program(name: &str, value: &str) -> bool {
    let Some((section, rest)) = name.split_once('.') else {
        return false;
    };
    let (subsection, key) = match rest.rsplit_once('.') {
        Some((subsection, key)) => (Some(subsection.to_owned()), key),
        None => (None, rest),
    };
    starts_no_program(&Setting {
        section: section.to_ascii_lowercase(),
        subsection,
        key: key.to_ascii_lowercase(),
        value: value.to_owned(),
    })
}

/// Whether Git is known to start no program for `setting`, whatever its value.
fn starts_no_program(setting: &Setting) -> bool {
    let key = setting.key.as_str();
    match (setting.section.as_str(), &setting.subsection) {
        ("advice" | "color" | "feature" | "index", None) => true,
        ("core", None) => matches!(
            key,
            "abbrev"
                | "autocrlf"
                | "bare"
                | "compression"
                | "eol"
                | "filemode"
                | "ignorecase"
                | "logallrefupdates"
                | "longpaths"
                | "precomposeunicode"
                | "quotepath"
                | "repositoryformatversion"
                | "safecrlf"
                | "sharedrepository"
                | "sparsecheckout"
                | "sparsecheckoutcone"
                | "splitindex"
                | "symlinks"
                | "untrackedcache"
        ),
        ("extensions", None) => matches!(
            key,
            "compatobjectformat"
                | "noop"
                | "objectformat"
                | "partialclone"
                | "preciousobjects"
                | "refstorage"
                | "relativeworktrees"
                | "worktreeconfig"
        ),
        ("remote", Some(_)) => matches!(
            key,
            "fetch"
                | "gh-resolved"
                | "mirror"
                | "partialclonefilter"
                | "promisor"
                | "prune"
                | "prunetags"
                | "push"
                | "pushurl"
                | "skipdefaultupdate"
                | "skipfetchall"
                | "tagopt"
                | "url"
        ),
        ("branch", Some(_)) => matches!(
            key,
            "description"
                | "gh-merge-base"
                | "github-pr-owner-number"
                | "merge"
                | "pushremote"
                | "rebase"
                | "remote"
                | "vscode-merge-base"
        ),
        ("submodule", Some(_)) => match key {
            "active"
            | "branch"
            | "fetchrecursesubmodules"
            | "ignore"
            | "path"
            | "shallow"
            | "url" => true,
            // Any other value is a command.
            "update" => matches!(
                setting.value.as_str(),
                "checkout" | "merge" | "none" | "rebase"
            ),
            _ => false,
        },
        ("lfs", None) => key == "repositoryformatversion",
        ("lfs", Some(_)) => matches!(key, "access" | "locksverify"),
        ("branch", None) => matches!(key, "autosetupmerge" | "autosetuprebase"),
        ("commit" | "tag", None) => key == "gpgsign",
        ("fetch", None) => matches!(key, "prune" | "prunetags"),
        ("gc" | "maintenance", None) => matches!(key, "auto" | "autodetach" | "strategy"),
        ("init", None) => key == "defaultbranch",
        ("merge", None) => key == "conflictstyle",
        ("pull", None) => matches!(key, "ff" | "rebase"),
        ("push", None) => matches!(key, "autosetupremote" | "default" | "followtags"),
        ("rerere", None) => key == "enabled",
        ("submodule", None) => matches!(key, "active" | "recurse"),
        ("user", None) => matches!(key, "email" | "name"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLONED: &str = "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n\
        \tlogallrefupdates = true\n[remote \"origin\"]\n\turl = https://example.com/lib.git\n\
        \tfetch = +refs/heads/*:refs/remotes/origin/*\n[branch \"main\"]\n\tremote = origin\n\
        \tmerge = refs/heads/main\n";

    fn cleaned(before: &str, after: &str) -> Option<(String, Vec<String>)> {
        without_new_programs(before.as_bytes(), after.as_bytes(), &|value| value == "own")
            .map(|cleaned| (String::from_utf8(cleaned.text).unwrap(), cleaned.removed))
    }

    #[test]
    fn what_a_clone_and_everyday_work_write_is_left_alone() {
        assert_eq!(cleaned("", CLONED), None);
        let more = format!(
            "{CLONED}[user]\n\tname = A Person\n\temail = a@example.com\n[submodule \"sub\"]\n\
             \turl = ../sub\n\tactive = true\n\tupdate = checkout\n[pull]\n\trebase = true\n\
             # a comment\n; and one more\n\n[extensions]\n\tworktreeConfig = true\n[core]\n\tworktree = own\n"
        );
        assert_eq!(cleaned(CLONED, &more), None);
    }

    #[test]
    fn settings_that_start_no_program_are_left_alone_and_their_neighbours_are_not() {
        for (harmless, other) in [
            ("[color]\n\tui = auto\n", "[colors]\n\tui = auto\n"),
            (
                "[lfs]\n\trepositoryformatversion = 0\n",
                "[lfs]\n\tcustomtransfer = p\n",
            ),
            (
                "[lfs \"https://example.com\"]\n\taccess = basic\n",
                "[lfs \"customtransfer.x\"]\n\tpath = p\n",
            ),
            (
                "[branch]\n\tautosetuprebase = always\n",
                "[branch]\n\tx = p\n",
            ),
            ("[commit]\n\tgpgsign = true\n", "[commit]\n\tx = p\n"),
            ("[fetch]\n\tprune = true\n", "[fetch]\n\tx = p\n"),
            ("[gc]\n\tauto = 0\n", "[gc]\n\trecentobjectshook = p\n"),
            (
                "[init]\n\tdefaultbranch = main\n",
                "[init]\n\ttemplatedir = p\n",
            ),
            (
                "[merge]\n\tconflictstyle = diff3\n",
                "[merge]\n\ttool = p\n",
            ),
            ("[push]\n\tdefault = simple\n", "[push]\n\tx = p\n"),
            ("[rerere]\n\tenabled = true\n", "[rerere]\n\tx = p\n"),
            ("[submodule]\n\trecurse = true\n", "[submodule]\n\tx = p\n"),
        ] {
            assert_eq!(cleaned("", harmless), None, "{harmless}");
            assert!(cleaned("", other).is_some(), "{other}");
        }
    }

    #[test]
    fn a_new_setting_that_starts_a_program_goes_and_the_rest_stays() {
        for (line, name) in [
            ("[core]\n\tfsmonitor = ./p\n", "core.fsmonitor"),
            ("[CORE]\n\tFsMonitor = ./p\n", "core.fsmonitor"),
            ("[core]\n\thooksPath = h\n", "core.hookspath"),
            ("[core]\n\tpager = p\n", "core.pager"),
            ("[core]\n\tsshCommand = p\n", "core.sshcommand"),
            ("[include]\n\tpath = ../x\n", "include.path"),
            (
                "[includeIf \"gitdir:/\"]\n\tpath = x\n",
                "includeif.gitdir:/.path",
            ),
            ("[filter \"lfs\"]\n\tclean = p\n", "filter.lfs.clean"),
            ("[diff]\n\texternal = p\n", "diff.external"),
            ("[diff \"x\"]\n\ttextconv = p\n", "diff.x.textconv"),
            ("[alias]\n\tst = !p\n", "alias.st"),
            ("[credential]\n\thelper = !p\n", "credential.helper"),
            ("[gpg]\n\tprogram = p\n", "gpg.program"),
            (
                "[remote \"origin\"]\n\tuploadpack = p\n",
                "remote.origin.uploadpack",
            ),
            ("[submodule \"s\"]\n\tupdate = !p\n", "submodule.s.update"),
            ("[made-up]\n\tkey = p\n", "made-up.key"),
            ("[core]\n\tworktree = ..\n", "core.worktree"),
            ("[core \"own\"]\n\tworktree = own\n", "core.own.worktree"),
        ] {
            let (text, removed) = cleaned(CLONED, &format!("{CLONED}{line}")).expect(line);
            assert_eq!(removed, [name], "{line}");
            assert!(text.starts_with(CLONED), "{line}: {text}");
            assert_eq!(cleaned(CLONED, &text), None, "{line}: {text}");
        }
    }

    #[test]
    fn a_setting_that_was_there_stays_with_its_harmless_neighbours() {
        let before = format!("{CLONED}[core]\n\thooksPath = .husky\n");
        let after = format!("{before}[remote \"fork\"]\n\turl = https://example.com/f.git\n");
        assert_eq!(cleaned(&before, &after), None);
    }

    #[test]
    fn a_changed_setting_is_back_as_it_was() {
        let before = "[core]\n\tbare = false\n\tpager = less\n[alias]\n\tst = status\n";
        let after = "[core]\n\tbare = true\n\tpager = ./p\n[alias]\n\tst = status\n";
        let (text, removed) = cleaned(before, after).unwrap();
        assert_eq!(removed, ["core.pager"]);
        assert_eq!(
            text,
            "[core]\n\tbare = true\n[alias]\n\tst = status\n[core]\n\tpager = less\n"
        );
        let named = "[filter \"a\"]\n\tclean = x\n";
        let (text, _) = cleaned(named, "[filter \"a\"]\n\tclean = y").unwrap();
        assert_eq!(text, "[filter \"a\"]\n[filter \"a\"]\n\tclean = x\n");
    }

    #[test]
    fn a_second_value_beside_the_old_one_goes_alone() {
        let before = "[credential]\n\thelper = store\n";
        let after = "[credential]\n\thelper = store\n\thelper = !p\n";
        let (text, removed) = cleaned(before, after).unwrap();
        assert_eq!(text, before);
        assert_eq!(removed, ["credential.helper"]);
    }

    #[test]
    fn a_line_git_may_read_otherwise_brings_the_old_text_back() {
        for line in [
            "[core] fsmonitor = ./p\n",
            "[core]\n\tabbrev = 7\\\n",
            "[core]\n\tabbrev = 7\\\r\n",
            "[core.x]\n\tpager = p\n",
            "[remote \"a\\\"b\"]\n\turl = x\n",
            "[remote origin]\n\turl = x\n",
            "[core]\n\tabbrev = 7\rfsmonitor = p\n",
            "[core]\n\tab brev = 7\n",
            "\u{feff}[core]\n",
            "[core\n",
            "# a comment \\\n",
        ] {
            let after = format!("{CLONED}{line}");
            let (text, removed) = cleaned(CLONED, &after).expect(line);
            assert_eq!(text, CLONED, "{line}");
            assert_eq!(removed, [UNUSUAL_LINES], "{line}");
        }
        assert_eq!(
            cleaned("", "url = x\n"),
            Some((String::new(), vec![UNUSUAL_LINES.to_owned()]))
        );
        assert!(without_new_programs(b"", b"[core]\n\tabbrev = \xff\n", &|_| true).is_some());
    }

    #[test]
    fn a_worktree_that_is_no_good_any_more_goes_though_it_was_there() {
        let before = "[core]\n\tworktree = other\n\tbare = false\n";
        let expected = Some((
            "[core]\n\tbare = false\n".to_owned(),
            vec!["core.worktree".to_owned()],
        ));
        assert_eq!(cleaned(before, before), expected);
        let changed = "[core]\n\tworktree = else\n\tbare = false\n";
        assert_eq!(cleaned(before, changed), expected);
        let good = "[core]\n\tworktree = own\n";
        assert_eq!(cleaned(good, good), None);
        assert_eq!(
            cleaned(good, "[core]\n\tworktree = else\n").unwrap().0,
            "[core]\n[core]\n\tworktree = own\n"
        );
    }

    #[test]
    fn unusual_lines_that_were_there_before_stay_with_what_is_harmless() {
        let before =
            format!("{CLONED}[alias]\n\tl = log \\\n\t--oneline\n[a \"x\\\"y\"]\n\tb = c\n");
        let harmless = format!("{before}[branch \"b\"]\n\tremote = origin\n");
        assert_eq!(cleaned(&before, &before), None);
        assert_eq!(cleaned(&before, &harmless), None);
        let (text, removed) =
            cleaned(&before, &format!("{harmless}[core]\n\tpager = p\n")).unwrap();
        assert_eq!(removed, ["core.pager"]);
        assert_eq!(text, format!("{harmless}[core]\n"));
        // Each is read otherwise in another place.
        for after in [
            before.replace("[alias]", "[core]"),
            before.replace("\\\n\t--oneline", "\\\n\tx = y\n\t--oneline"),
            before.replace("\tb = c", "\tname = !p\n\tb = c"),
        ] {
            let expected = Some((before.clone(), vec![UNUSUAL_LINES.to_owned()]));
            assert_eq!(cleaned(&before, &after), expected, "{after}");
        }
    }

    #[test]
    fn very_many_settings_take_no_longer_than_reading_them() {
        let lines: Vec<String> = (0..40_000)
            .map(|number| format!("\ta{number} = !p\n"))
            .collect();
        let many = lines.concat();
        let before = format!("[alias]\n{}", many.replace("!p", "status"));
        let (text, removed) = cleaned(&before, &format!("[alias]\n{many}")).unwrap();
        assert_eq!(removed.len(), 40_000);
        assert!(!text.contains('!'));
    }

    #[test]
    fn only_an_address_on_another_machine_names_no_folder() {
        let names = |text: &str| can_name_a_folder(text.as_bytes());
        assert!(!names(CLONED));
        for value in [
            "ssh://git@example.com/x",
            "git@example.com:x/y",
            "https://a.b/c",
        ] {
            assert!(
                !names(&format!("[remote \"o\"]\n\tpushurl = {value}\n")),
                "{value}"
            );
        }
        assert!(!names(
            "[branch \"b\"]\n\tremote = .\n\tpushremote = https://a.b/c\n"
        ));
        for text in [
            "[remote \"o\"]\n\turl = /tmp/x\n",
            "[remote \"o\"]\n\turl = ../x:y\n",
            "[remote \"o\"]\n\turl = \"https\"://x\n",
            "[remote \"o\"]\n\tpushurl = FILE:///tmp/x\n",
            "[submodule \"s\"]\n\turl = x\n",
            "[branch \"b\"]\n\tpushremote = /tmp/x\n",
            "[remote \"o\"] url = /tmp/x\n",
        ] {
            assert!(names(text), "{text}");
        }
    }

    #[test]
    fn windows_line_ends_are_read_as_git_reads_them() {
        assert_eq!(cleaned("", &CLONED.replace('\n', "\r\n")), None);
        let (_, removed) = cleaned("", "[core]\r\n\tpager = p\r\n").unwrap();
        assert_eq!(removed, ["core.pager"]);
    }
}
