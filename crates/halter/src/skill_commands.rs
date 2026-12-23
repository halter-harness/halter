//! The skills that the user can call by typing a slash and their names.

use std::path::Path;

use halter_acp::CallableSkill;
use halter_core::called_skill::with_skill;
use halter_core::extensions::{Extensions, OfferedSkill};
use halter_core::grant::GrantedValues;
use halter_core::skills::Skill;

use crate::ui::slash_command::is_built_in;

/// The most bytes a skill that is called may put into a prompt. The format asks for under 5,000
/// tokens, and a text that is longer than the model's window would fail every call after it.
const MOST_CALLED_BYTES: usize = 128 * 1024;

/// A skill that the user can call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkillCommand {
    /// What the user types, such as `/pdf`.
    pub(crate) label: String,
    /// What the skill's author says it is for.
    pub(crate) description: String,
    name: String,
    instructions: String,
}

impl SkillCommand {
    /// The command for the skill `name`, whose `SKILL.md` is `instructions`.
    pub(crate) fn new(name: &str, description: &str, instructions: &str) -> SkillCommand {
        SkillCommand {
            label: label(name),
            description: description.to_owned(),
            name: name.to_owned(),
            instructions: instructions.to_owned(),
        }
    }

    /// Whether it calls the skill `name`.
    pub(crate) fn is_for(&self, name: &str) -> bool {
        self.name == name
    }

    /// The skill as an editor lists it.
    pub(crate) fn for_an_editor(self) -> CallableSkill {
        CallableSkill {
            name: self.name,
            description: self.description,
            instructions: self.instructions,
        }
    }

    /// The message for the `words` with which the user called the skill.
    pub(crate) fn message(&self, words: &str) -> String {
        with_skill(words, &self.name, &self.instructions)
    }
}

/// The skills a session offers the model, from what its line 0 says of its `extensions`.
pub(crate) fn offered_skills(extensions: Option<&Extensions>) -> Vec<OfferedSkill> {
    extensions.map_or_else(Vec::new, |extensions| extensions.skills.clone())
}

/// The commands for the skills that a session `offered`, read from its `copy` of them, and a
/// sentence for each skill that can't be called. The session was `granted` some credentials.
pub(crate) fn skill_commands(
    offered: &[OfferedSkill],
    copy: &Path,
    granted: &GrantedValues,
) -> (Vec<SkillCommand>, Vec<String>) {
    let mut commands = Vec::new();
    let mut notices = Vec::new();
    for offered in offered {
        match skill_command(offered, copy, granted) {
            Ok(command) => commands.push(command),
            Err(why) => notices.push(format!(
                "You can't call the skill {0} with /{0}, because {why}.",
                offered.name
            )),
        }
    }
    (commands, notices)
}

/// The command for one skill, or why there is none.
fn skill_command(
    offered: &OfferedSkill,
    copy: &Path,
    granted: &GrantedValues,
) -> Result<SkillCommand, String> {
    if is_built_in(&label(&offered.name)) {
        return Err("that is a command of Halter's. The model can still use the skill".to_owned());
    }
    let skill = Skill::read_from_copy(offered, copy).map_err(|error| error.to_string())?;
    if skill.instructions.len() > MOST_CALLED_BYTES {
        return Err(format!(
            "its SKILL.md is longer than {} KB. The model can still read it in parts",
            MOST_CALLED_BYTES / 1024
        ));
    }
    if granted.are_in(&skill.instructions) {
        // What a command prints is masked, and what the user sends is not.
        return Err("its SKILL.md holds a credential this session was granted".to_owned());
    }
    Ok(SkillCommand::new(
        &skill.name,
        &skill.description,
        &skill.instructions,
    ))
}

/// What the user types to call the skill `name`.
fn label(name: &str) -> String {
    format!("/{name}")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use halter_core::extensions::SkillPlace;
    use halter_core::skills::{FoundSkill, copy_skills};

    use super::*;

    #[test]
    fn a_skill_that_cannot_be_called_says_why_and_the_others_can() {
        let scratch = std::env::temp_dir().join(format!("halter-callable-{}", std::process::id()));
        let folder = |name: &str| scratch.join("project").join(name);
        let read = |name: &str, text: &str| {
            fs::create_dir_all(folder(name)).unwrap();
            let front = format!("---\nname: {name}\ndescription: Any {name}.\n---\n");
            fs::write(folder(name).join("SKILL.md"), format!("{front}{text}")).unwrap();
            let found = FoundSkill {
                name: name.to_owned(),
                folder: folder(name),
                from: SkillPlace::Workspace,
            };
            Skill::read(&found).unwrap()
        };
        let skills = [
            read("big", &"a".repeat(MOST_CALLED_BYTES)),
            read("notes", "Any."),
            read("pdf", "Run fill.py."),
            read("swapped", "Any."),
            read("token", "Log in with made-up-token-01."),
        ];
        let copy: PathBuf = scratch.join("copy");
        copy_skills(&skills, &copy).unwrap();
        fs::write(copy.join("swapped/run.py"), "print(1)").unwrap();
        let offered: Vec<OfferedSkill> = skills.iter().map(Skill::offered).collect();
        let current = [("SHOP_TOKEN".into(), "made-up-token-01".into())];
        let granted = GrantedValues::new(&["SHOP_TOKEN".to_owned()], &current);

        let (commands, notices) = skill_commands(&offered, &copy, &granted);
        fs::remove_dir_all(&scratch).unwrap();

        let labels: Vec<&str> = commands.iter().map(|one| one.label.as_str()).collect();
        assert_eq!(labels, ["/pdf"]);
        assert_eq!(commands[0].description, "Any pdf.");
        assert!(
            commands[0]
                .message("/pdf go")
                .contains("\n---\nRun fill.py.\n")
        );
        assert_eq!(
            notices,
            [
                "You can't call the skill big with /big, because its SKILL.md is longer than 128 \
                 KB. The model can still read it in parts.",
                "You can't call the skill notes with /notes, because that is a command of \
                 Halter's. The model can still use the skill.",
                "You can't call the skill swapped with /swapped, because the session's copy of it \
                 is not what the session started with.",
                "You can't call the skill token with /token, because its SKILL.md holds a \
                 credential this session was granted.",
            ]
        );
    }
}
