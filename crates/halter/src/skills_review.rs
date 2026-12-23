//! `halter skills review`: shows skills to a person, one after another, and keeps the answers.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::pins::{ApprovedPin, Pins, PinsError};
use halter_core::skills::{FoundSkill, Skill};
use nix::sys::termios::{FlushArg, tcflush};
use ratatui::crossterm::terminal;

use crate::exit::Outcome;
use crate::halter_home::pins_path;
use crate::skill_page::{other_files, skill_page};
use crate::skills_list::Skills;
use crate::skills_setup::{Standing, left_out, name_among};
use crate::text_log::shown;

/// The columns a page is written for when the terminal does not say how wide it is.
const WIDTH: usize = 80;

/// What the user said about a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
}

/// Goes through the skills for the project in `workspace` that need a review, or through those
/// named `name`, and keeps each yes. A yes covers the very bytes that were shown.
pub(crate) fn review_skills(workspace: &Path, name: Option<&str>) -> Outcome {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Outcome::CannotRun(
            "halter skills review needs a terminal, because a person has to read a skill before \
             Halter uses it. Nothing was approved."
                .to_owned(),
        );
    }
    let (skills, pins_file) = match (Skills::of_project(workspace), pins_path()) {
        (Ok(skills), Ok(pins_file)) => (skills, pins_file),
        (Err(problem), _) | (_, Err(problem)) => return Outcome::CannotRun(shown(&problem)),
    };
    let mut asked = Asked {
        input: io::stdin().lock(),
        output: io::stdout().lock(),
        width: terminal::size().map_or(WIDTH, |(columns, _)| columns.into()),
        forget_typed: || {
            // A terminal that fails here fails on the read that follows.
            let _ = tcflush(io::stdin(), FlushArg::TCIFLUSH);
        },
    };
    match asked.review(&skills, name, &pins_file, &SystemClock) {
        Ok(outcome) => outcome,
        Err(error) => Outcome::CannotRun(format!("cannot use the terminal: {error}")),
    }
}

/// The person who is asked, and how to reach them.
struct Asked<I, O, F> {
    input: I,
    output: O,
    width: usize,
    /// Drops what was typed before a question was there to read, so that no key pressed twice
    /// approves a skill nobody looked at.
    forget_typed: F,
}

impl<I: BufRead, O: Write, F: Fn()> Asked<I, O, F> {
    /// Asks about each skill and keeps the answers in `pins_file`. Ends early when the input
    /// ends, with the answers up to then kept.
    fn review(
        &mut self,
        skills: &Skills,
        name: Option<&str>,
        pins_file: &Path,
        clock: &impl Clock,
    ) -> io::Result<Outcome> {
        let mut to_review = Vec::new();
        for (skill, standing) in skills.found.skills.iter().zip(skills.standings()) {
            let needs_review = matches!(standing, Standing::NotApproved | Standing::Changed(_));
            if name.map_or(needs_review, |name| skill.name == name) {
                to_review.push((skill, standing));
            }
        }
        if to_review.is_empty() {
            return Ok(nothing_to_review(name));
        }
        let (mut approved, mut left) = (0, 0);
        for (skill, standing) in &to_review {
            let read = match Skill::read(skill) {
                Ok(read) => read,
                Err(error) => {
                    let name = name_among(skill, &skills.found);
                    writeln!(self.output, "\n{}", left_out(&[name], &error.to_string()))?;
                    left += 1;
                    continue;
                }
            };
            let Some(answer) = self.ask(&read, standing)? else {
                break;
            };
            match answer {
                Answer::Yes => approved += 1,
                Answer::No => left += 1,
            }
            if let Err(error) = keep(answer, skill, &read, pins_file, clock) {
                return Ok(Outcome::CannotRun(shown(&format!(
                    "your answer about {} was not kept: {error}",
                    read.name
                ))));
            }
        }
        Ok(Outcome::Shown(format!(
            "{approved} approved, {left} left out. New sessions get the approved ones."
        )))
    }

    /// Shows the skill and asks for the answer. None when the input ended before there was one.
    fn ask(&mut self, skill: &Skill, standing: &Standing) -> io::Result<Option<Answer>> {
        write!(self.output, "{}", skill_page(skill, self.width))?;
        self.say_what_changed(standing)?;
        (self.forget_typed)();
        loop {
            write!(self.output, "{}", question(skill, standing))?;
            self.output.flush()?;
            let mut line = String::new();
            if self.input.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            match line.trim() {
                "y" => return Ok(Some(Answer::Yes)),
                "n" => return Ok(Some(Answer::No)),
                "d" => write!(self.output, "{}", other_files(skill, self.width))?,
                _ => {}
            }
        }
    }

    fn say_what_changed(&mut self, standing: &Standing) -> io::Result<()> {
        let Standing::Changed(changes) = standing else {
            return Ok(());
        };
        writeln!(self.output, "\nWhat changed since you approved it:\n")?;
        for change in changes {
            writeln!(self.output, "  {change}")?;
        }
        Ok(())
    }
}

/// The question under a skill, with a row for each key.
fn question(skill: &Skill, standing: &Standing) -> String {
    let (yes, no) = match standing {
        Standing::On(_) | Standing::PastTheLimit => {
            ("keep your approval", "take back your approval")
        }
        Standing::NotApproved
        | Standing::Changed(_)
        | Standing::Unusable(_)
        | Standing::BehindTheProjects => ("approve this skill as shown", "leave it out"),
    };
    let others = match skill.files.len() - 1 {
        0 => String::new(),
        1 => "  d   show its other file\n".to_owned(),
        more => format!("  d   show its {more} other files\n"),
    };
    format!(
        "\nThe model will follow this text and can run the skill's files as commands in Halter's \
         sandbox.\nApprove it only if you trust all of it.\n\n  y   {yes}\n{others}  n   {no}\n\n\
         Type a letter and press return: "
    )
}

/// Keeps the `answer` about the skill that was `found` and `read`. The approvals are read again
/// first, since another Halter may have changed them while the user was reading.
fn keep(
    answer: Answer,
    found: &FoundSkill,
    read: &Skill,
    pins_file: &Path,
    clock: &impl Clock,
) -> Result<(), PinsError> {
    let mut pins = Pins::read(pins_file)?;
    let name = found.approval_name();
    match answer {
        Answer::Yes => {
            let approved_at = clock.now();
            let pin = read.pin();
            pins.skills.insert(name, ApprovedPin { approved_at, pin });
        }
        Answer::No => {
            if pins.skills.remove(&name).is_none() {
                return Ok(());
            }
        }
    }
    pins.write(pins_file)
}

/// What is said when there is no skill to ask about.
fn nothing_to_review(name: Option<&str>) -> Outcome {
    match name {
        Some(name) => Outcome::CannotRun(shown(&format!(
            "there is no skill named {name}. halter skills lists the ones there are"
        ))),
        None => Outcome::Shown("no skill needs a review. halter skills lists them all.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::PathBuf;

    use halter_core::clock::ManualClock;
    use halter_core::skills::find_skills;

    use super::*;

    /// A scratch folder with a project in it, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let name = format!("halter-skills-review-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            // Left over only if an earlier run was killed; a missing folder is fine.
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("project")).unwrap();
            Scratch(path.canonicalize().unwrap())
        }

        /// Writes `text` after the front part of the project's skill `name`.
        fn skill(&self, name: &str, text: &str) -> PathBuf {
            let folder = self.0.join("project/.agents/skills").join(name);
            fs::create_dir_all(&folder).unwrap();
            let file = folder.join("SKILL.md");
            let front = format!("---\nname: {name}\ndescription: Any.\n---\n");
            fs::write(&file, format!("{front}{text}\n")).unwrap();
            file
        }

        fn pins_file(&self) -> PathBuf {
            self.0.join("home/pins.json")
        }

        /// Goes through the skills, of one name when it is given, with these lines typed.
        /// Returns the outcome and what was printed.
        fn review(&self, name: Option<&str>, typed: &str) -> (Outcome, String) {
            let skills = Skills {
                found: find_skills(&self.0.join("project"), None),
                pins: Pins::read(&self.pins_file()).unwrap(),
            };
            let mut printed = Vec::new();
            let mut asked = Asked {
                input: typed.as_bytes(),
                output: &mut printed,
                width: 80,
                forget_typed: || {},
            };
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
            let outcome = asked.review(&skills, name, &self.pins_file(), &clock);
            (outcome.unwrap(), String::from_utf8(printed).unwrap())
        }

        /// The names of the skills that are on.
        fn on(&self) -> Vec<String> {
            let skills = Skills {
                found: find_skills(&self.0.join("project"), None),
                pins: Pins::read(&self.pins_file()).unwrap(),
            };
            let on = skills.standings().into_iter().filter_map(|standing| {
                if let Standing::On(skill) = standing {
                    Some(skill.name)
                } else {
                    None
                }
            });
            on.collect()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A drop cannot report an error, and a folder left there harms nothing.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn done(summary: &str) -> Outcome {
        Outcome::Shown(summary.to_owned())
    }

    #[test]
    fn each_skill_is_shown_and_only_a_yes_switches_it_on() {
        let scratch = Scratch::new("each");
        scratch.skill("deploy", "Run deploy.sh.");
        scratch.skill("pdf", "Run fill.py.");
        scratch.skill("sql", "Read schema.sql.");

        let (outcome, printed) = scratch.review(None, "\nyes\nn\ny\n");

        assert_eq!(
            outcome,
            done("1 approved, 1 left out. New sessions get the approved ones.")
        );
        assert_eq!(scratch.on(), ["pdf"]);
        assert!(printed.contains("  | Run deploy.sh.\n"), "{printed}");
        // An answer that is none of the letters is asked for again.
        assert_eq!(printed.matches("Type a letter").count(), 5, "{printed}");
        let page = printed.split("Skill sql").nth(1).unwrap();
        assert!(
            page.ends_with(
                "\nThe model will follow this text and can run the skill's files as commands in \
                 Halter's sandbox.\nApprove it only if you trust all of it.\n\n  \
                 y   approve this skill as shown\n  n   leave it out\n\n\
                 Type a letter and press return: "
            ),
            "{page}"
        );
    }

    #[test]
    fn a_changed_skill_says_what_changed_and_shows_its_other_files_when_asked() {
        let scratch = Scratch::new("changed");
        let file = scratch.skill("pdf", "Run fill.py.");
        assert_eq!(scratch.review(None, "y\n").0, done(ONE_APPROVED));
        assert_eq!(scratch.review(None, "").0, done(NONE_LEFT));
        fs::write(file.with_file_name("fill.py"), "print(1)\n").unwrap();
        assert_eq!(scratch.on(), Vec::<String>::new());

        let (outcome, printed) = scratch.review(None, "d\ny\n");

        assert_eq!(outcome, done(ONE_APPROVED));
        assert_eq!(scratch.on(), ["pdf"]);
        assert!(
            printed.contains("What changed since you approved it:\n\n  the file fill.py is new\n"),
            "{printed}"
        );
        assert!(printed.contains("  d   show its other file\n"), "{printed}");
        assert!(printed.contains("  | print(1)\n"), "{printed}");
    }

    const ONE_APPROVED: &str = "1 approved, 0 left out. New sessions get the approved ones.";
    const NONE_LEFT: &str = "no skill needs a review. halter skills lists them all.";

    #[test]
    fn a_yes_can_be_taken_back_and_a_no_to_a_new_skill_writes_nothing() {
        let scratch = Scratch::new("back");
        scratch.skill("pdf", "Run fill.py.");
        scratch.review(None, "n\n");
        assert!(!scratch.pins_file().exists());
        scratch.review(None, "y\n");
        assert_eq!(scratch.on(), ["pdf"]);

        let (_, printed) = scratch.review(Some("pdf"), "n\n");

        assert_eq!(scratch.on(), Vec::<String>::new());
        assert!(
            printed.contains("  y   keep your approval\n  n   take back your approval\n"),
            "{printed}"
        );
        assert_eq!(
            scratch.review(Some("sql"), "").0,
            Outcome::CannotRun(
                "there is no skill named sql. halter skills lists the ones there are".to_owned()
            )
        );
    }

    #[test]
    fn a_skill_that_cannot_be_used_is_named_and_the_next_one_is_asked_about() {
        let scratch = Scratch::new("unusable");
        fs::write(scratch.skill("bad", "Any."), "No front part.").unwrap();
        scratch.skill("pdf", "Run fill.py.");

        let (_, printed) = scratch.review(Some("bad"), "");

        assert_eq!(
            printed,
            "\nHalter leaves out the skill bad, because its SKILL.md does not start with a name \
             and a description between two --- lines.\n"
        );
        assert_eq!(scratch.review(None, "y\n").0, done(ONE_APPROVED));
    }

    #[test]
    fn a_yes_covers_what_was_shown_and_other_approvals_stay() {
        let scratch = Scratch::new("shown");
        let file = scratch.skill("pdf", "Run fill.py.");
        let found = find_skills(&scratch.0.join("project"), None);
        let read = Skill::read(&found.skills[0]).unwrap();
        fs::write(&file, "Swapped while the user was reading.").unwrap();
        let now = "2027-01-10T09:00:00Z".parse().unwrap();
        let mut pins = Pins::default();
        let other = ApprovedPin {
            approved_at: now,
            pin: read.pin(),
        };
        pins.servers.insert("github".to_owned(), other);
        pins.write(&scratch.pins_file()).unwrap();

        let clock = ManualClock::new(now);
        let pins_file = scratch.pins_file();
        keep(Answer::Yes, &found.skills[0], &read, &pins_file, &clock).unwrap();

        assert_eq!(scratch.on(), Vec::<String>::new());
        let pins = Pins::read(&pins_file).unwrap();
        assert_eq!(pins.servers.len(), 1);
        let kept = &pins.skills[&found.skills[0].approval_name()];
        assert_eq!((kept.approved_at, &kept.pin), (now, &read.pin()));
    }

    #[test]
    fn what_was_typed_before_a_question_is_dropped_first() {
        let scratch = Scratch::new("typed");
        scratch.skill("deploy", "Any.");
        scratch.skill("pdf", "Any.");
        let skills = Skills {
            found: find_skills(&scratch.0.join("project"), None),
            pins: Pins::default(),
        };
        let dropped = Cell::new(0);
        let mut asked = Asked {
            input: b"y\ny\n".as_slice(),
            output: Vec::new(),
            width: 80,
            forget_typed: || dropped.set(dropped.get() + 1),
        };
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());

        asked
            .review(&skills, None, &scratch.pins_file(), &clock)
            .unwrap();

        assert_eq!(dropped.get(), 2);
    }
}
