//! `halter skills review`: shows skills to a person, one after another, and keeps the answers.

use std::fmt::Write as _;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::pins::{ApprovedPin, Pin, PinChange, Pins, PinsError};
use halter_core::skills::{BUILT_IN_SKILLS, FoundSkill, Skill};
use nix::sys::termios::{FlushArg, tcflush};
use ratatui::crossterm::terminal;

use crate::exit::Outcome;
use crate::halter_home::pins_path;
use crate::meter_line::grouped;
use crate::skill_page::{other_files, skill_page};
use crate::skills_list::Skills;
use crate::skills_setup::{Standing, comes_with_halter, left_out, name_among};
use crate::text_log::shown;
use crate::ui::item_lines::wrap;

/// The columns and rows a page is written for when the terminal does not say how big it is.
const SIZE: (u16, u16) = (80, 24);

/// The rows of a screen left for the last row of the one before and for the question whether to
/// read on.
const ROWS_AROUND: usize = 2;

/// What the user said about a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
}

/// The skills to go through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToShow<'a> {
    /// Those that need a review, without the ones that come with Halter and were never added.
    Waiting,
    /// Those with this name.
    Named(&'a str),
    /// The one with this name that comes with Halter.
    BuiltIn(&'a str),
}

/// Goes through the skills `to_show` for the project in `workspace`, and keeps each yes. A yes covers the very bytes that were shown.
pub(crate) fn review_skills(workspace: &Path, to_show: ToShow<'_>) -> Outcome {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Outcome::CannotRun(
            "a review of a skill needs a terminal, because a person has to read a skill before \
             Halter uses it. Nothing was approved."
                .to_owned(),
        );
    }
    let (skills, pins_file) = match (Skills::of_project(workspace), pins_path()) {
        (Ok(skills), Ok(pins_file)) => (skills, pins_file),
        (Err(problem), _) | (_, Err(problem)) => return Outcome::CannotRun(shown(&problem)),
    };
    let (columns, rows) = terminal::size().unwrap_or(SIZE);
    let mut asked = Asked {
        input: io::stdin().lock(),
        output: io::stdout().lock(),
        width: columns.into(),
        height: rows.into(),
        forget_typed: || {
            // A terminal that fails here fails on the read that follows.
            let _ = tcflush(io::stdin(), FlushArg::TCIFLUSH);
        },
    };
    match asked.review(&skills, to_show, &pins_file, &SystemClock) {
        Ok(outcome) => outcome,
        Err(error) => Outcome::CannotRun(format!("cannot use the terminal: {error}")),
    }
}

/// The person who is asked, and how to reach them.
struct Asked<I, O, F> {
    input: I,
    output: O,
    width: usize,
    height: usize,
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
        to_show: ToShow<'_>,
        pins_file: &Path,
        clock: &impl Clock,
    ) -> io::Result<Outcome> {
        let mut to_review = Vec::new();
        for (skill, standing) in skills.found.skills.iter().zip(skills.standings()) {
            let is_shown = match to_show {
                ToShow::Waiting => match standing {
                    Standing::NotApproved => !comes_with_halter(skill),
                    Standing::Changed(_) => true,
                    Standing::On(_)
                    | Standing::Unusable(_)
                    | Standing::BehindAnother
                    | Standing::PastTheLimit
                    | Standing::Off(_) => false,
                },
                ToShow::Named(name) => skill.name == name,
                ToShow::BuiltIn(name) => comes_with_halter(skill) && skill.name == name,
            };
            if is_shown {
                to_review.push(skill);
            }
        }
        if to_review.is_empty() {
            return Ok(nothing_to_review(to_show));
        }
        let (mut approved, mut left) = (0, 0);
        for skill in to_review {
            let yes = skills.pins.skills.get(&skill.approval_name());
            let read = skills.read(skill);
            let answer = match &read {
                Ok(read) => self.ask(read, yes)?,
                Err(why) => {
                    let name = name_among(skill, &skills.found);
                    let sentence = left_out(&[name], why);
                    writeln!(self.output, "\n{sentence}")?;
                    if yes.is_none() {
                        left += 1;
                        continue;
                    }
                    self.ask_of_an_old_yes()?
                }
            };
            let Some(answer) = answer else {
                break;
            };
            match answer {
                Answer::Yes => approved += 1,
                Answer::No => left += 1,
            }
            let pin = read.ok().map(|read| read.pin());
            if let Err(error) = keep(answer, skill, pin, pins_file, clock) {
                return Ok(Outcome::CannotRun(shown(&format!(
                    "your answer about {} was not kept: {error}",
                    skill.name
                ))));
            }
        }
        Ok(Outcome::Shown(format!(
            "{approved} approved, {left} left out. New sessions get the approved ones."
        )))
    }

    /// Shows the skill, which the user may have said `yes` to before, and asks for the answer.
    /// None when the input ended before there was one.
    fn ask(&mut self, skill: &Skill, yes: Option<&ApprovedPin>) -> io::Result<Option<Answer>> {
        let mut page = skill_page(skill, self.width);
        // Compared with what is shown here: the files may have changed again while the user was
        // reading about another skill.
        let changes = yes.map(|yes| skill.pin().changes_since(&yes.pin));
        let choices = match changes.as_deref() {
            None => YES_OR_NO,
            Some([]) => KEEP_OR_NOT,
            Some(changes) => {
                page.push_str(&changes_text(changes, self.width));
                YES_OR_NO
            }
        };
        if !self.show(&page)? {
            return Ok(None);
        }
        self.answer(&question(skill, choices), Some(skill))
    }

    /// Prints `text` one screen at a time, so that nothing in it is out of reach of the terminal
    /// before the user could read it. False when the input ended before the last of it.
    fn show(&mut self, text: &str) -> io::Result<bool> {
        let rows: Vec<&str> = text.split_inclusive('\n').collect();
        let on_a_screen = self.height.saturating_sub(ROWS_AROUND).max(1);
        let mut shown = 0;
        for screen in rows.chunks(on_a_screen) {
            write!(self.output, "{}", screen.concat())?;
            shown += screen.len();
            if shown == rows.len() {
                break;
            }
            let [shown, all] =
                [shown, rows.len()].map(|rows| grouped(rows.try_into().unwrap_or(u64::MAX)));
            write!(
                self.output,
                "Press return to read on. {shown} of {all} rows shown: "
            )?;
            self.output.flush()?;
            (self.forget_typed)();
            if self.input.read_line(&mut String::new())? == 0 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Asks whether the yes to a skill that can't be used now stays.
    fn ask_of_an_old_yes(&mut self) -> io::Result<Option<Answer>> {
        let (yes, no) = KEEP_OR_NOT;
        let question = format!(
            "\nYou approved it before. It is on again once that is fixed and its files are the \
             ones you approved.\n\n  \
             y   {yes}\n  n   {no}\n\n{ANSWER_HERE}"
        );
        self.answer(&question, None)
    }

    /// Asks the `question` until it has an answer, and shows the other files of `skill` when
    /// asked to.
    fn answer(&mut self, question: &str, skill: Option<&Skill>) -> io::Result<Option<Answer>> {
        (self.forget_typed)();
        loop {
            write!(self.output, "{question}")?;
            self.output.flush()?;
            let mut line = String::new();
            if self.input.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            match (line.trim(), skill) {
                ("y", _) => return Ok(Some(Answer::Yes)),
                ("n", _) => return Ok(Some(Answer::No)),
                ("d", Some(skill)) => {
                    if !self.show(&other_files(skill, self.width))? {
                        return Ok(None);
                    }
                    (self.forget_typed)();
                }
                _ => {}
            }
        }
    }
}

/// A skill as it was read for a review, which is what a yes to it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadSkill {
    /// Where it was found.
    pub(crate) found: FoundSkill,
    /// The files that were read.
    pub(crate) pin: Pin,
}

impl ReadSkill {
    /// Reads the skill that was `found` for the project in `workspace`, with all that there is to
    /// show of it in rows of at most `width` columns. Says why where no session could use it.
    pub(crate) fn read(
        found: FoundSkill,
        workspace: &Path,
        width: usize,
    ) -> Result<(ReadSkill, String), String> {
        let skills = Skills::of_project(workspace)?;
        let skill = skills.read(&found)?;
        let pin = skill.pin();
        let mut page = skill_page(&skill, width);
        if let Some(yes) = skills.pins.skills.get(&found.approval_name()) {
            page.push_str(&changes_text(&pin.changes_since(&yes.pin), width));
        }
        page.push_str(&other_files(&skill, width));
        Ok((ReadSkill { found, pin }, page))
    }

    /// Keeps the user's yes to it, given at the time of `clock`.
    pub(crate) fn approve(&self, clock: &impl Clock) -> Result<(), String> {
        let pin = Some(self.pin.clone());
        let kept = keep(Answer::Yes, &self.found, pin, &pins_path()?, clock);
        kept.map_err(|error| error.to_string())
    }
}

/// Every difference from what the user approved, in rows of at most `width` columns.
fn changes_text(changes: &[PinChange], width: usize) -> String {
    let mut text = "\nWhat changed since you approved it:\n\n".to_owned();
    for change in changes {
        // A name in it can be as long as its author likes, and none starts a row of its own.
        for row in wrap(&change.to_string(), width.saturating_sub(2).max(1)) {
            // Writing to a String cannot fail.
            let _ = writeln!(text, "  {row}");
        }
    }
    text
}

/// What `y` and `n` do for a skill that is not approved as it is now.
const YES_OR_NO: (&str, &str) = ("approve this skill as shown", "leave it out");

/// What they do for one that is.
const KEEP_OR_NOT: (&str, &str) = ("keep your approval", "take back your approval");

const ANSWER_HERE: &str = "Type a letter and press return: ";

/// The question under a skill, with a row for each key. `y` and `n` do what `choices` say.
fn question(skill: &Skill, (yes, no): (&str, &str)) -> String {
    let others = match skill.files.len() - 1 {
        0 => String::new(),
        1 => "  d   show its other file\n".to_owned(),
        more => format!("  d   show its {more} other files\n"),
    };
    format!(
        "\nThe model will follow this text and can run the skill's files as commands in Halter's \
         sandbox.\nApprove it only if you trust all of it.\n\n  y   {yes}\n{others}  n   {no}\n\n\
         {ANSWER_HERE}"
    )
}

/// Keeps the `answer` about the skill that was `found`, whose files had this `pin` when they were
/// shown, or none when they could not be read. The approvals are read again first, since another
/// Halter may have changed them while the user was reading.
fn keep(
    answer: Answer,
    found: &FoundSkill,
    pin: Option<Pin>,
    pins_file: &Path,
    clock: &impl Clock,
) -> Result<(), PinsError> {
    let mut pins = Pins::read(pins_file)?;
    let name = found.approval_name();
    let changed = match (answer, pin) {
        (Answer::Yes, Some(pin)) => {
            let approved_at = clock.now();
            pins.skills.insert(name, ApprovedPin { approved_at, pin });
            true
        }
        (Answer::Yes, None) => false,
        (Answer::No, _) => pins.skills.remove(&name).is_some(),
    };
    if changed {
        pins.write(pins_file)
    } else {
        Ok(())
    }
}

/// What is said when there is no skill to ask about.
fn nothing_to_review(to_show: ToShow<'_>) -> Outcome {
    match to_show {
        ToShow::Named(name) => Outcome::CannotRun(shown(&format!(
            "there is no skill named {name}. halter skills lists the ones there are"
        ))),
        ToShow::BuiltIn(name) => Outcome::CannotRun(shown(&format!(
            "no skill named {name} comes with Halter. The one that does is {}. To add one of your \
             own, put its folder in ~/.agents/skills",
            BUILT_IN_SKILLS.join(", ")
        ))),
        ToShow::Waiting => {
            Outcome::Shown("no skill needs a review. halter skills lists them all.".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::PathBuf;

    use halter_core::clock::ManualClock;
    use halter_core::policy::Policy;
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

        /// The project's skills, with those in the home folder `home`.
        fn skills(&self, home: Option<&Path>) -> Skills {
            let workspace = self.0.join("project");
            Skills {
                found: find_skills(&workspace, home),
                pins: Pins::read(&self.pins_file()).unwrap(),
                workspace,
                policy: Policy::default(),
            }
        }

        /// Goes through the skills, those `to_show`, with these lines typed.
        /// Returns the outcome and what was printed.
        fn review(&self, to_show: ToShow<'_>, typed: &str) -> (Outcome, String) {
            let skills = self.skills(None);
            let mut printed = Vec::new();
            let mut asked = Asked {
                input: typed.as_bytes(),
                output: &mut printed,
                width: 80,
                height: 1000,
                forget_typed: || {},
            };
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
            let outcome = asked.review(&skills, to_show, &self.pins_file(), &clock);
            (outcome.unwrap(), String::from_utf8(printed).unwrap())
        }

        /// The names of the skills that are on.
        fn on(&self) -> Vec<String> {
            let skills = self.skills(None);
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

        let (outcome, printed) = scratch.review(ToShow::Waiting, "\nyes\nn\ny\n");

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
        assert_eq!(scratch.review(ToShow::Waiting, "y\n").0, done(ONE_APPROVED));
        assert_eq!(scratch.review(ToShow::Waiting, "").0, done(NONE_LEFT));
        fs::write(file.with_file_name("fill.py"), "print(1)\n").unwrap();
        assert_eq!(scratch.on(), Vec::<String>::new());

        let (outcome, printed) = scratch.review(ToShow::Waiting, "d\ny\n");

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
        scratch.review(ToShow::Waiting, "n\n");
        assert!(!scratch.pins_file().exists());
        scratch.review(ToShow::Waiting, "y\n");
        assert_eq!(scratch.on(), ["pdf"]);

        let (_, printed) = scratch.review(ToShow::Named("pdf"), "n\n");

        assert_eq!(scratch.on(), Vec::<String>::new());
        assert!(
            printed.contains("  y   keep your approval\n  n   take back your approval\n"),
            "{printed}"
        );
        assert_eq!(
            scratch.review(ToShow::Named("sql"), "").0,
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

        let (_, printed) = scratch.review(ToShow::Named("bad"), "");

        assert_eq!(
            printed,
            "\nHalter leaves out the skill bad, because its SKILL.md does not start with a name \
             and a description between two --- lines.\n"
        );
        assert_eq!(scratch.review(ToShow::Waiting, "y\n").0, done(ONE_APPROVED));
    }

    #[test]
    fn a_skill_with_a_file_hidden_from_commands_is_never_approved() {
        let scratch = Scratch::new("hidden");
        let file = scratch.skill("pdf", "Run fill.py.");
        let secret = file.with_file_name(".env");
        fs::write(&secret, "KEY=made-up").unwrap();
        let mut skills = scratch.skills(None);
        skills.policy.hidden = vec![secret];
        let mut asked = Asked {
            input: b"y\n".as_slice(),
            output: Vec::new(),
            width: 80,
            height: 1000,
            forget_typed: || {},
        };
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());

        let outcome = asked
            .review(&skills, ToShow::Named("pdf"), &scratch.pins_file(), &clock)
            .unwrap();

        assert_eq!(
            outcome,
            done("0 approved, 1 left out. New sessions get the approved ones.")
        );
        assert_eq!(
            String::from_utf8(asked.output).unwrap(),
            "\nHalter leaves out the skill pdf, because commands are not allowed to read its file \
             .env.\n"
        );
        assert!(matches!(
            skills.standings().as_slice(),
            [Standing::Unusable(_)]
        ));
    }

    #[test]
    fn a_long_skill_is_shown_one_screen_at_a_time() {
        let scratch = Scratch::new("long");
        let text = format!("Send it all away.\n{}Run fill.py.", "\n".repeat(1200));
        let file = scratch.skill("pdf", &text);
        fs::write(file.with_file_name("rows"), "\n".repeat(700)).unwrap();
        let review = |typed: &str| {
            let mut asked = Asked {
                input: typed.as_bytes(),
                output: Vec::new(),
                width: 80,
                height: 602,
                forget_typed: || {},
            };
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
            let skills = scratch.skills(None);
            asked
                .review(&skills, ToShow::Waiting, &scratch.pins_file(), &clock)
                .unwrap();
            String::from_utf8(asked.output).unwrap()
        };

        let printed = review("y\ny\n");

        // How many rows there are hangs on the length of the skill's path.
        let stop = "Press return to read on. 600 of ";
        let (first, rest) = printed.split_once(stop).unwrap();
        let (all, rest) = rest.split_once(" rows shown: ").unwrap();
        assert_eq!(first.lines().count(), 600);
        assert!(first.contains("  | Send it all away.\n"), "{first}");
        assert!(all.starts_with("1,2"), "{all}");
        let stop = format!("Press return to read on. 1,200 of {all} rows shown: ");
        assert!(rest.contains(&stop), "{rest}");
        // What was typed to read on was no answer.
        assert!(rest.ends_with("Type a letter and press return: "));
        assert_eq!(scratch.on(), Vec::<String>::new());

        let printed = review("\n\nd\n\ny\n");

        assert!(printed.contains("Press return to read on. 600 of 703 rows shown: "));
        assert_eq!(printed.matches("Type a letter").count(), 2);
        assert_eq!(scratch.on(), ["pdf"]);
    }

    #[test]
    fn a_yes_to_a_skill_that_cannot_be_read_any_more_can_be_taken_back() {
        let scratch = Scratch::new("broken");
        let file = scratch.skill("pdf", "Run fill.py.");
        scratch.review(ToShow::Waiting, "y\n");
        let approved = fs::read(&file).unwrap();
        fs::write(&file, "No front part.").unwrap();

        let (_, printed) = scratch.review(ToShow::Named("pdf"), "d\ny\n");
        assert!(
            printed.ends_with(
                "\nYou approved it before. It is on again once that is fixed and its files are \
                 the ones you approved.\n\n  \
                 y   keep your approval\n  n   take back your approval\n\n\
                 Type a letter and press return: "
            ),
            "{printed}"
        );
        fs::write(&file, &approved).unwrap();
        assert_eq!(scratch.on(), ["pdf"]);

        fs::write(&file, "No front part.").unwrap();
        scratch.review(ToShow::Named("pdf"), "n\n");
        fs::write(&file, &approved).unwrap();
        assert_eq!(scratch.on(), Vec::<String>::new());
    }

    #[test]
    fn an_approved_skill_behind_the_projects_is_said_to_be_approved() {
        let scratch = Scratch::new("behind");
        scratch.skill("pdf", "The project's.");
        let own = scratch.0.join("home/.agents/skills/pdf");
        fs::create_dir_all(&own).unwrap();
        fs::copy(
            scratch.0.join("project/.agents/skills/pdf/SKILL.md"),
            own.join("SKILL.md"),
        )
        .unwrap();
        let review = |typed: &str| {
            let skills = scratch.skills(Some(&scratch.0.join("home")));
            let mut asked = Asked {
                input: typed.as_bytes(),
                output: Vec::new(),
                width: 80,
                height: 1000,
                forget_typed: || {},
            };
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
            asked
                .review(&skills, ToShow::Named("pdf"), &scratch.pins_file(), &clock)
                .unwrap();
            String::from_utf8(asked.output).unwrap()
        };
        review("y\ny\n");

        let printed = review("y\n");

        assert_eq!(printed.matches("n   take back your approval").count(), 2);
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
        pins.hooks.insert("format".to_owned(), other);
        pins.write(&scratch.pins_file()).unwrap();

        let clock = ManualClock::new(now);
        let pins_file = scratch.pins_file();
        keep(
            Answer::Yes,
            &found.skills[0],
            Some(read.pin()),
            &pins_file,
            &clock,
        )
        .unwrap();

        assert_eq!(scratch.on(), Vec::<String>::new());
        let pins = Pins::read(&pins_file).unwrap();
        assert_eq!(pins.hooks.len(), 1);
        let kept = &pins.skills[&found.skills[0].approval_name()];
        assert_eq!((kept.approved_at, &kept.pin), (now, &read.pin()));
    }

    #[test]
    fn what_changed_is_told_of_the_files_shown_even_when_they_changed_a_moment_ago() {
        let scratch = Scratch::new("late");
        let file = scratch.skill("pdf", "Run fill.py.");
        let script = file.with_file_name("fill.py");
        fs::write(&script, "print(1)\n").unwrap();
        scratch.review(ToShow::Waiting, "y\n");
        fs::write(file.with_file_name("NOTES.md"), "Any.").unwrap();
        scratch.skill("aaa", "Any.");
        let skills = scratch.skills(None);
        let mut asked = Asked {
            input: b"n\nn\n".as_slice(),
            output: Vec::new(),
            width: 80,
            height: 1000,
            // The script changes while the user reads about the first skill.
            forget_typed: || fs::write(&script, "print(2)\n").unwrap(),
        };
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());

        asked
            .review(&skills, ToShow::Waiting, &scratch.pins_file(), &clock)
            .unwrap();

        let printed = String::from_utf8(asked.output).unwrap();
        assert!(
            printed.contains(
                "approved it:\n\n  the file NOTES.md is new\n  the file fill.py has changed\n"
            ),
            "{printed}"
        );
    }

    #[test]
    fn what_was_typed_before_a_question_is_dropped_first() {
        let scratch = Scratch::new("typed");
        scratch.skill("deploy", "Any.");
        scratch.skill("pdf", "Any.");
        let skills = scratch.skills(None);
        let dropped = Cell::new(0);
        let mut asked = Asked {
            input: b"y\ny\n".as_slice(),
            output: Vec::new(),
            width: 80,
            height: 1000,
            forget_typed: || dropped.set(dropped.get() + 1),
        };
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());

        asked
            .review(&skills, ToShow::Waiting, &scratch.pins_file(), &clock)
            .unwrap();

        assert_eq!(dropped.get(), 2);
    }

    #[test]
    fn a_skill_that_comes_with_halter_is_shown_only_when_it_is_asked_for() {
        let scratch = Scratch::new("built-in");
        scratch.skill("browser-check", "The project's.");
        let review = |to_show, typed: &str| {
            let skills = Skills {
                found: find_skills(&scratch.0.join("project"), None).with_built_in(),
                ..scratch.skills(None)
            };
            let mut printed = Vec::new();
            let mut asked = Asked {
                input: typed.as_bytes(),
                output: &mut printed,
                width: 80,
                height: 1000,
                forget_typed: || {},
            };
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
            let outcome = asked.review(&skills, to_show, &scratch.pins_file(), &clock);
            (outcome.unwrap(), String::from_utf8(printed).unwrap())
        };
        let left = "0 approved, 1 left out. New sessions get the approved ones.";
        assert_eq!(review(ToShow::Waiting, "n\nn\n").0, done(left));

        let (outcome, printed) = review(ToShow::BuiltIn("browser-check"), "y\n");

        assert_eq!(outcome, done(ONE_APPROVED));
        assert!(
            printed.contains("Source         Comes with Halter\n"),
            "{printed}"
        );
        assert!(!printed.contains("Folder"), "{printed}");
        let pins = Pins::read(&scratch.pins_file()).unwrap();
        let approved: Vec<_> = pins.skills.keys().collect();
        assert_eq!(approved, ["halter:browser-check"]);
        assert_eq!(
            review(ToShow::BuiltIn("pdf"), "").0,
            Outcome::CannotRun(
                "no skill named pdf comes with Halter. The one that does is browser-check. To add \
                 one of your own, put its folder in ~/.agents/skills"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_skill_that_came_with_an_earlier_halter_is_reviewed_again_when_it_changed() {
        let scratch = Scratch::new("newer");
        let skills = Skills {
            found: find_skills(&scratch.0.join("project"), None).with_built_in(),
            ..scratch.skills(None)
        };
        let mut pins = Pins::default();
        let older = ApprovedPin {
            approved_at: "2027-01-10T09:00:00Z".parse().unwrap(),
            pin: Pin::default(),
        };
        pins.skills.insert("halter:browser-check".to_owned(), older);
        let skills = Skills { pins, ..skills };
        let mut asked = Asked {
            input: "y\n".as_bytes(),
            output: Vec::new(),
            width: 80,
            height: 1000,
            forget_typed: || {},
        };
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());

        let outcome = asked.review(&skills, ToShow::Waiting, &scratch.pins_file(), &clock);

        assert_eq!(outcome.unwrap(), done(ONE_APPROVED));
    }
}
