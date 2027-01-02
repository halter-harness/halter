//! Finds, reads and copies made-up skills in a scratch folder.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

use std::fmt::Write as _;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::extensions::SkillPlace;
use halter_core::skills::{
    BROWSER_CHECK, FoundSkill, FoundSkills, MOST_SKILL_LIST_BYTES, MOST_SKILLS_LISTED, Skill,
    SkillError, copy_skills, find_skills, fitting_in_the_list, place_of, waiting_copy,
};
use nix::sys::stat::Mode;

const PDF: &str = "---\nname: pdf\ndescription: Fills in PDF forms.\n---\nRun scripts/fill.py.\n";

/// A scratch folder with a project and a home folder in it, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-skills-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("project")).unwrap();
        fs::create_dir_all(path.join("home")).unwrap();
        Scratch(path.canonicalize().unwrap())
    }

    fn path(&self, inside: &str) -> PathBuf {
        self.0.join(inside)
    }

    fn write(&self, inside: &str, text: &str) -> PathBuf {
        let path = self.path(inside);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn found(&self) -> FoundSkills {
        find_skills(&self.path("project"), Some(&self.path("home")))
    }

    /// Reads the project's skill in the folder `name`, whose `SKILL.md` is `text`.
    fn read(&self, name: &str, text: &str) -> Result<Skill, SkillError> {
        self.write(&format!("project/.agents/skills/{name}/SKILL.md"), text);
        self.read_project(name)
    }

    fn read_project(&self, name: &str) -> Result<Skill, SkillError> {
        Skill::read(&FoundSkill {
            name: name.to_owned(),
            folder: self.path("project/.agents/skills").join(name),
            from: SkillPlace::Workspace,
        })
    }

    /// Why the front part `front` of a skill in the folder `pdf` is refused.
    fn refusal(&self, front: &str) -> String {
        let text = format!("---\n{front}---\nText.\n");
        self.read("pdf", &text).unwrap_err().to_string()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder harms nothing.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names(skills: &[FoundSkill]) -> Vec<(&str, SkillPlace)> {
    skills
        .iter()
        .map(|skill| (skill.name.as_str(), skill.from))
        .collect()
}

#[test]
fn skills_of_both_places_are_found_by_name_and_the_projects_goes_first() {
    let scratch = Scratch::new();
    scratch.write("project/.agents/skills/pdf/SKILL.md", PDF);
    scratch.write("project/.agents/skills/changelog/SKILL.md", "");
    scratch.write("home/.agents/skills/pdf/SKILL.md", PDF);
    scratch.write("home/.agents/skills/deploy/SKILL.md", "");
    scratch.write("home/.agents/skills/README.md", "Not a skill.");
    scratch.write("home/.agents/skills/.git/config", "");

    let found = scratch.found();

    assert_eq!(
        names(&found.skills),
        [
            ("changelog", SkillPlace::Workspace),
            ("deploy", SkillPlace::Home),
            ("pdf", SkillPlace::Workspace),
            ("pdf", SkillPlace::Home)
        ]
    );
    assert!(found.unreadable.is_empty(), "{:?}", found.unreadable);
    let approval = scratch.path("project/.agents/skills/pdf");
    assert_eq!(
        found.skills[2].approval_name(),
        approval.to_str().unwrap(),
        "a yes is for the folder it was given for"
    );
}

#[test]
fn a_project_or_a_home_with_no_skills_has_none_and_no_error() {
    let scratch = Scratch::new();
    let nothing = scratch.found();
    assert!(nothing.skills.is_empty() && nothing.unreadable.is_empty());

    scratch.write("project/.agents/notes.md", "");
    let none = find_skills(&scratch.path("project"), None);
    assert!(none.skills.is_empty() && none.unreadable.is_empty());
}

#[test]
fn a_session_in_the_home_folder_finds_each_skill_once_as_the_users_own() {
    let scratch = Scratch::new();
    scratch.write("dotfiles/.agents/skills/pdf/SKILL.md", PDF);
    symlink(
        scratch.path("dotfiles/.agents"),
        scratch.path("home/.agents"),
    )
    .unwrap();
    symlink(scratch.path("home"), scratch.path("linked-home")).unwrap();
    let home = scratch.path("linked-home");

    // The home folder with its links followed, and a project whose folder the user's own leads to.
    for workspace in ["home", "dotfiles"] {
        let found = find_skills(&scratch.path(workspace), Some(&home));

        assert_eq!(names(&found.skills), [("pdf", SkillPlace::Home)]);
        assert!(found.unreadable.is_empty(), "{:?}", found.unreadable);
        assert_eq!(
            found.skills[0].approval_name(),
            home.join(".agents/skills/pdf").to_str().unwrap(),
            "a yes counts in every folder"
        );
    }
}

#[test]
fn a_link_on_the_way_to_the_projects_skills_is_not_followed() {
    for link in [".agents", ".agents/skills"] {
        let scratch = Scratch::new();
        scratch.write("outside/pdf/SKILL.md", PDF);
        scratch.write("outside/skills/pdf/SKILL.md", PDF);
        let at = scratch.path("project").join(link);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        symlink(scratch.path("outside"), &at).unwrap();

        let found = scratch.found();

        assert!(found.skills.is_empty(), "{link}: {:?}", found.skills);
        let [(folder, error)] = found.unreadable.as_slice() else {
            panic!("{link}: {:?}", found.unreadable);
        };
        assert_eq!(*folder, at);
        assert_eq!(error.to_string(), "it is a link, which could lead anywhere");
    }
}

#[test]
fn a_file_where_a_folder_of_skills_should_be_is_told_and_not_passed_over() {
    for file in [
        "project/.agents",
        "project/.agents/skills",
        "home/.agents/skills",
    ] {
        let scratch = Scratch::new();
        scratch.write(file, "not a folder");

        let found = scratch.found();

        assert!(found.skills.is_empty(), "{file}: {:?}", found.skills);
        let [(_, error)] = found.unreadable.as_slice() else {
            panic!("{file}: {:?}", found.unreadable);
        };
        assert_eq!(error.kind(), ErrorKind::NotADirectory, "{file}");
    }
}

#[test]
fn the_users_own_skills_folder_may_be_a_link() {
    let scratch = Scratch::new();
    scratch.write("dotfiles/skills/pdf/SKILL.md", PDF);
    symlink(scratch.path("dotfiles"), scratch.path("home/.agents")).unwrap();

    let found = scratch.found();

    assert_eq!(names(&found.skills), [("pdf", SkillPlace::Home)]);
    assert!(Skill::read(&found.skills[0]).is_ok());
}

#[test]
fn a_skill_that_is_a_link_or_holds_one_or_a_pipe_is_refused() {
    let scratch = Scratch::new();
    let key = scratch.write("home/.ssh/id_test", PDF);
    let skills = scratch.path("project/.agents/skills");
    fs::create_dir_all(skills.join("pdf")).unwrap();
    symlink(&key, skills.join("pdf/SKILL.md")).unwrap();
    symlink(scratch.path("home/.ssh"), skills.join("linked")).unwrap();
    fs::create_dir_all(skills.join("piped")).unwrap();
    nix::unistd::mkfifo(&skills.join("piped/SKILL.md"), Mode::S_IRWXU).unwrap();

    let found = scratch.found();

    let listed: Vec<&str> = found
        .skills
        .iter()
        .map(|skill| skill.name.as_str())
        .collect();
    assert_eq!(listed, ["linked", "pdf", "piped"]);
    for skill in &found.skills {
        let refused = Skill::read(skill);
        assert!(
            matches!(refused, Err(SkillError::Folder(_))),
            "{}: {refused:?}",
            skill.name
        );
    }
}

#[test]
fn the_front_part_is_read_as_yaml_and_the_description_becomes_one_line() {
    let scratch = Scratch::new();
    let text = "---\r\nname: pdf\r\ndescription: >\r\n  Fills in PDF forms.\r\n  Use it for \
                \"forms\": any.\r\nlicense: MIT\r\nallowed-tools: Bash(rm:*)\r\nmetadata:\r\n  \
                version: 2\r\n---\r\nText.\r\n---\r\n";

    let skill = scratch.read("pdf", text).unwrap();

    assert_eq!(skill.name, "pdf");
    assert_eq!(
        skill.description,
        "Fills in PDF forms. Use it for \"forms\": any."
    );
    let offered = skill.offered();
    assert_eq!(offered.from, SkillPlace::Workspace);
    assert_eq!(offered.pin_sha256, skill.pin().sha256());
}

#[test]
fn a_file_without_a_whole_front_part_is_refused() {
    let scratch = Scratch::new();
    for text in ["", "# PDF\n", "\n---\nname: pdf\n---\n", "---\nname: pdf\n"] {
        let refused = scratch.read("pdf", text);
        assert!(
            matches!(refused, Err(SkillError::NoFrontPart)),
            "{text:?}: {refused:?}"
        );
    }
    fs::remove_file(scratch.path("project/.agents/skills/pdf/SKILL.md")).unwrap();
    scratch.write("project/.agents/skills/pdf/skill.txt", PDF);
    let refused = scratch.read_project("pdf");
    assert!(
        matches!(refused, Err(SkillError::NoSkillFile)),
        "{refused:?}"
    );
    let file = scratch.path("project/.agents/skills/pdf/SKILL.md");
    fs::write(file, b"---\nname: pdf\xff\n---\n").unwrap();
    let refused = scratch.read_project("pdf");
    assert!(matches!(refused, Err(SkillError::NotText)), "{refused:?}");
}

#[test]
fn a_front_part_that_is_too_long_or_unfolds_is_refused() {
    let scratch = Scratch::new();
    let front = |comment: usize| {
        let lines = "name: pdf\ndescription: Forms.\n";
        format!("{lines}#{}\n", "a".repeat(comment - lines.len() - 2))
    };
    let whole = format!("---\n{}---\n", front(16 * 1024));
    assert!(scratch.read("pdf", &whole).is_ok());
    assert_eq!(
        scratch.refusal(&front(16 * 1024 + 1)),
        "the part between the --- lines of its SKILL.md is longer than 16 KiB"
    );

    let repeated = "name: pdf\ndescription: Forms.\nmetadata:\n  a: &a [1, 2]\n  b: [*a, *a]\n";
    let deep = format!(
        "name: pdf\ndescription: Forms.\nmetadata: {}\n",
        "[".repeat(40)
    );
    let second = "name: pdf\ndescription: Forms.\n...\nname: other\n";
    for front in [repeated, &deep, second] {
        let why = scratch.refusal(front);
        assert!(why.contains("SKILL.md can't be read: "), "{front}: {why}");
    }
}

#[test]
fn a_front_part_that_is_not_the_yaml_it_should_be_says_why() {
    let scratch = Scratch::new();
    for front in [
        "name: pdf\n",
        "description: Forms.\n",
        "name: [pdf]\ndescription: Forms.\n",
        "name: pdf\nname: pdf\ndescription: Forms.\n",
        "just words\n",
    ] {
        let why = scratch.refusal(front);
        assert!(why.contains("SKILL.md can't be read: "), "{front}: {why}");
    }
}

#[test]
fn a_name_the_format_does_not_allow_is_refused() {
    let scratch = Scratch::new();
    let longest = "a".repeat(64);
    for name in ["a", "pdf-2", &longest] {
        let text = format!("---\nname: {name}\ndescription: Forms.\n---\n");
        assert!(scratch.read(name, &text).is_ok(), "{name}");
    }
    let too_long = "a".repeat(65);
    for name in [
        "''", "PDF", "-pdf", "pdf-", "a--b", "a b", "../pdf", "é", &too_long,
    ] {
        let why = scratch.refusal(&format!("name: {name}\ndescription: Forms.\n"));
        assert_eq!(
            why,
            "its name may have 1 to 64 lowercase letters, digits and single hyphens between them",
            "{name}"
        );
    }
    assert_eq!(
        scratch.refusal("name: docx\ndescription: Forms.\n"),
        "it calls itself docx, and its folder has another name"
    );
}

#[test]
fn a_description_that_is_empty_too_long_or_hides_something_is_refused() {
    let scratch = Scratch::new();
    let refusal = |description: &str| {
        scratch.refusal(&format!("name: pdf\ndescription: \"{description}\"\n"))
    };
    let longest = format!(
        "---\nname: pdf\ndescription: \"{}\"\n---\n",
        "é".repeat(1024)
    );
    assert!(scratch.read("pdf", &longest).is_ok());
    assert_eq!(
        refusal(&"a".repeat(1025)),
        "its description has 1025 characters, and the most is 1024"
    );
    assert_eq!(refusal("  "), "its description is empty");
    for (escape, code) in [
        ("\\u202e", "202E"),
        ("\\e", "001B"),
        ("\\U000E0041", "E0041"),
    ] {
        assert_eq!(
            refusal(&format!("Forms.{escape}Any.")),
            format!(
                "its description holds the character U+{code}, which does not show on a screen"
            )
        );
    }
}

#[test]
fn the_first_file_that_is_hidden_is_named_by_its_path_in_the_skill() {
    let scratch = Scratch::new();
    let hidden = scratch.write("project/.agents/skills/pdf/keys/token", "made-up-token");
    let skill = scratch.read("pdf", PDF).unwrap();

    assert_eq!(
        skill.first_hidden(|path| path == hidden),
        Some("keys/token")
    );
    assert_eq!(skill.first_hidden(|_| false), None);
}

#[test]
fn a_change_to_any_file_changes_the_pin() {
    let scratch = Scratch::new();
    let script = scratch.write("project/.agents/skills/pdf/scripts/fill.py", "print(1)\n");
    let first = scratch.read("pdf", PDF).unwrap();
    let same = scratch.read("pdf", PDF).unwrap();
    assert_eq!(same.pin().changes_since(&first.pin()), []);

    fs::write(&script, "print(2)\n").unwrap();
    let after = scratch.read("pdf", PDF).unwrap();

    let changes = after.pin().changes_since(&first.pin());
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].name, "scripts/fill.py");
    assert_ne!(after.offered().pin_sha256, first.offered().pin_sha256);
}

/// A skill in memory, whose line in the list is `bytes` long.
fn skill_with_line(scratch: &Scratch, name: &str, bytes: usize) -> Skill {
    let mut skill = scratch
        .read(
            name,
            &format!("---\nname: {name}\ndescription: Forms.\n---\n"),
        )
        .unwrap();
    let around = format!("- {name}:  ($HALTER_SKILLS/{name}/SKILL.md)\n").len();
    skill.description = "a".repeat(bytes - around);
    skill
}

/// What the list has of a skill.
fn in_the_list(skill: &Skill) -> (&str, &str) {
    (&skill.name, &skill.description)
}

#[test]
fn the_list_ends_at_twenty_skills_or_eight_kibibytes() {
    let scratch = Scratch::new();
    let many: Vec<Skill> = (10..32)
        .map(|number| skill_with_line(&scratch, &format!("skill-{number}"), 100))
        .collect();

    assert_eq!(
        fitting_in_the_list(many.iter().map(in_the_list)),
        MOST_SKILLS_LISTED
    );

    let half = MOST_SKILL_LIST_BYTES / 2;
    let two = |second: usize| {
        let skills = [
            skill_with_line(&scratch, "first", half),
            skill_with_line(&scratch, "second", second),
        ];
        fitting_in_the_list(skills.iter().map(in_the_list))
    };
    assert_eq!(two(half), 2);
    assert_eq!(two(half + 1), 1);
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_copy_holds_the_bytes_that_were_read_and_only_the_user_can_open_it() {
    let scratch = Scratch::new();
    let script = scratch.write("project/.agents/skills/pdf/scripts/fill.py", "print(1)\n");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let skill = scratch.read("pdf", PDF).unwrap();
    fs::write(&script, "print('swapped')\n").unwrap();
    let copy = waiting_copy(&scratch.path("sessions"), "example-session");

    copy_skills(&[skill], &copy).unwrap();

    assert_eq!(copy, scratch.path("sessions/example-session.skills"));
    let file = copy.join("pdf/SKILL.md");
    let script = copy.join("pdf/scripts/fill.py");
    assert_eq!(fs::read_to_string(&file).unwrap(), PDF);
    assert_eq!(fs::read_to_string(&script).unwrap(), "print(1)\n");
    let mut modes = String::new();
    for path in [
        scratch.path("sessions"),
        copy.clone(),
        copy.join("pdf"),
        copy.join("pdf/scripts"),
        file,
        script,
    ] {
        write!(modes, "{:o} ", mode(&path)).unwrap();
    }
    assert_eq!(modes, "700 700 700 700 600 700 ");
}

#[test]
fn a_copy_that_fails_part_way_leaves_nothing() {
    let scratch = Scratch::new();
    let skill = scratch.read("pdf", PDF).unwrap();
    let copy = scratch.path("sessions/example-session.skills");

    // The same skill twice stands in for a disk that refuses the second one's file.
    let twice = copy_skills(&[skill.clone(), skill], &copy);

    assert!(twice.is_err());
    assert!(!copy.exists());
}

#[test]
fn halters_own_skill_is_found_last_and_read_from_the_binary() {
    let scratch = Scratch::new();
    scratch.write("home/.agents/skills/browser-check/SKILL.md", "Any.");
    scratch.write("project/.agents/skills/work/SKILL.md", "Any.");
    let found = scratch.found().with_built_in();
    assert_eq!(
        names(&found.skills),
        [
            (BROWSER_CHECK, SkillPlace::Home),
            ("work", SkillPlace::Workspace),
            (BROWSER_CHECK, SkillPlace::Halter),
        ]
    );
    let of_halter = &found.skills[2];
    assert_eq!(of_halter.approval_name(), "halter:browser-check");

    let skill = Skill::read(of_halter).unwrap();

    assert_eq!(skill.name, BROWSER_CHECK);
    let place = place_of(&skill.offered(), &scratch.path("project"), None);
    assert_eq!(place.as_ref(), Some(of_halter));
    // A session reads the copy it was given, also with a later Halter.
    let copy = scratch.path("copy");
    copy_skills(std::slice::from_ref(&skill), &copy).unwrap();
    assert_eq!(
        Skill::read_from_copy(&skill.offered(), &copy)
            .unwrap()
            .files,
        skill.files
    );
    fs::write(copy.join("browser-check/SKILL.md"), "Swapped.").unwrap();
    assert!(Skill::read_from_copy(&skill.offered(), &copy).is_err());
}

#[test]
fn the_browser_skill_asks_everywhere_for_the_same_playwright() {
    let found = Scratch::new().found().with_built_in();
    let skill = Skill::read(found.skills.last().unwrap()).unwrap();
    let text = String::from_utf8(skill.files["SKILL.md"].bytes.clone()).unwrap();
    let guide = include_str!("../../../docs/browser-check.md");
    let after = |text: &str, before: &str| {
        let (_, rest) = text.split_once(before).unwrap();
        let end = rest.find(|next: char| !next.is_ascii_digit() && next != '.');
        rest[..end.unwrap()].to_owned()
    };

    let installed = after(&text, "playwright@");

    assert_eq!(after(guide, "playwright@"), installed);
    // The script calls any version before this one old.
    assert_eq!(after(&text, "localeCompare(\""), installed);
}
