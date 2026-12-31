//! `halter skills`: prints the skills a project has, and which ones its sessions get.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use halter_core::pins::Pins;
use halter_core::policy::{Policy, read_policy};
use halter_core::sandbox::file_rules::{FileRules, WorkspaceAccess};
use halter_core::skills::{FoundSkill, FoundSkills, Skill, find_skills};

use crate::exit::Outcome;
use crate::halter_home::{home_folder, pins_path, policy_path};
use crate::skill_page::{in_one_row, place_words};
use crate::skills_setup::{
    Standing, behind_another, changed, comes_with_halter, holds_a_hidden_file, left_out,
    name_among, past_the_limit, standings, unreadable_places,
};
use crate::text_log::shown;

/// The skills of a project and of the user, with what the user approved and hides from commands.
pub(crate) struct Skills {
    /// The skills there are.
    pub(crate) found: FoundSkills,
    /// What the user approved.
    pub(crate) pins: Pins,
    /// The project's folder, with no links in its path.
    pub(crate) workspace: PathBuf,
    /// The user's policy for the project.
    pub(crate) policy: Policy,
}

impl Skills {
    /// Finds the skills for the project in `workspace`, or says why nothing can be said of them.
    pub(crate) fn of_project(workspace: &Path) -> Result<Skills, String> {
        let workspace = workspace.canonicalize().map_err(|error| {
            let workspace = workspace.display();
            format!("cannot use the project folder {workspace}: {error}")
        })?;
        let home = home_folder();
        let policy = read_policy(policy_path().as_deref(), &workspace, home.as_deref());
        Ok(Skills {
            found: find_skills(&workspace, home.as_deref()).with_built_in(),
            pins: Pins::read(&pins_path()?).map_err(|error| error.to_string())?,
            workspace,
            policy: policy.map_err(|error| error.to_string())?,
        })
    }

    /// Reads a skill as a session would, or says why none can use it.
    pub(crate) fn read(&self, skill: &FoundSkill) -> Result<Skill, String> {
        let read = Skill::read(skill).map_err(|error| error.to_string())?;
        let refusal = hidden_by_the_policy(&self.policy, &self.workspace);
        refusal(&read).map_or(Ok(read), Err)
    }

    /// What becomes of each skill in a session, in the order they were found. One that nobody
    /// approved is read, so that one no yes could switch on is told apart.
    pub(crate) fn standings(&self) -> Vec<Standing> {
        let mut standings = standings(
            &self.found,
            &self.pins,
            &self.policy.extensions.skills_off,
            hidden_by_the_policy(&self.policy, &self.workspace),
        );
        for (skill, standing) in self.found.skills.iter().zip(&mut standings) {
            if let Standing::NotApproved = standing
                && let Err(why) = self.read(skill)
            {
                *standing = Standing::Unusable(why);
            }
        }
        standings
    }
}

/// Why a session in `workspace` that goes by `policy` leaves out a skill whose files can be read, as
/// far as that is known before one starts.
pub(crate) fn hidden_by_the_policy(
    policy: &Policy,
    workspace: &Path,
) -> impl Fn(&Skill) -> Option<String> {
    let followed = |path: &PathBuf| path.canonicalize().unwrap_or_else(|_| path.clone());
    let rules = FileRules {
        workspace: workspace.to_owned(),
        workspace_access: WorkspaceAccess::Writable,
        temp: workspace.to_owned(),
        writable: policy.writable.iter().map(followed).collect(),
        apple_folders: Vec::new(),
        readable: Vec::new(),
        protected: Vec::new(),
        hidden: policy.hidden.iter().map(followed).collect(),
    };
    move |skill| holds_a_hidden_file(skill, |path| rules.hides(path))
}

/// Prints the skills for the project in `workspace` to standard output.
pub(crate) fn list_skills(workspace: &Path) -> Outcome {
    let skills = match Skills::of_project(workspace) {
        Ok(skills) => skills,
        Err(problem) => return Outcome::CannotRun(shown(&problem)),
    };
    let standings = skills.standings();
    let text = table(&skills.found, &standings);
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Outcome::Shown(summary(&skills.found, &standings)),
        Err(error) => Outcome::CannotRun(format!("cannot write to standard output: {error}")),
    }
}

/// A row for each skill, and under them a sentence for each that is not on for a reason the row
/// can't hold.
fn table(found: &FoundSkills, standings: &[Standing]) -> String {
    let mut table = String::new();
    let mut sentences = unreadable_places(found);
    let name_columns = found
        .skills
        .iter()
        .map(|skill| in_one_row(&skill.name).chars().count());
    let name_columns = name_columns.max().unwrap_or_default().max("Skill".len());
    let mut row = |name: &str, status: &str, source: &str| {
        // Writing to a String cannot fail.
        let _ = writeln!(table, "{name:<name_columns$}   {status:<14}   {source}");
    };
    if !found.skills.is_empty() {
        row("Skill", "Status", "Source");
    }
    for (skill, standing) in found.skills.iter().zip(standings) {
        let status = match standing {
            Standing::On(_) => "On",
            Standing::NotApproved if comes_with_halter(skill) => "Not added",
            Standing::NotApproved | Standing::Changed(_) => "Needs review",
            Standing::Unusable(_) => "Can't be used",
            Standing::BehindAnother | Standing::PastTheLimit => "Left out",
            Standing::Off(_) => "Off",
        };
        row(&in_one_row(&skill.name), status, place_words(skill.from));
        let name = [name_among(skill, found)];
        match standing {
            Standing::On(_) | Standing::NotApproved | Standing::Off(_) => {}
            Standing::Changed(changes) => {
                let why = format!("it changed since you approved it: {}", changed(changes));
                sentences.push(left_out(&name, &why));
            }
            Standing::Unusable(why) => sentences.push(left_out(&name, why)),
            Standing::BehindAnother => sentences.push(behind_another(skill)),
            Standing::PastTheLimit => sentences.push(left_out(&name, &past_the_limit())),
        }
    }
    for sentence in sentences {
        let _ = writeln!(table, "\n{sentence}");
    }
    table
}

/// How many skills are on and what the user can do next.
fn summary(found: &FoundSkills, standings: &[Standing]) -> String {
    let skills = found.skills.iter().zip(standings);
    let (not_added, standings): (Vec<_>, Vec<_>) = skills.partition(|(skill, standing)| {
        comes_with_halter(skill) && matches!(standing, Standing::NotApproved)
    });
    let to_add = not_added.first().map_or_else(String::new, |(skill, _)| {
        format!(
            " To read and add {0}, run halter skills add {0}.",
            skill.name
        )
    });
    format!("{}{to_add}", what_to_do(&standings))
}

/// What there is to say of the skills that someone put there or added.
fn what_to_do(standings: &[(&FoundSkill, &Standing)]) -> String {
    let count = |is: fn(&Standing) -> bool| standings.iter().filter(|(_, one)| is(one)).count();
    let on = count(|one| matches!(one, Standing::On(_)));
    let waiting = count(|one| matches!(one, Standing::NotApproved | Standing::Changed(_)));
    match (standings.len(), waiting) {
        (0, _) => "there are no skills yet. Put one in .agents/skills in the project, or in \
             ~/.agents/skills for all your projects."
            .to_owned(),
        (_, 0) => format!("{on} on. To call one in a session, type / and its name."),
        (_, 1) => {
            format!("{on} on, 1 needs review. To read and approve it, run halter skills review.")
        }
        (_, more) => format!(
            "{on} on, {more} need review. To read and approve them, run halter skills review."
        ),
    }
}
