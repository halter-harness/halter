//! The page on which `halter hooks` shows a hook before the user approves it, as text of a given
//! width.

use halter_core::extensions::HookTime;
use halter_core::policy::HookSettings;

use crate::install_facts::InstallFacts;
use crate::meter_line::grouped;
use crate::page_lines::{Lines, or_none, quoted};
use crate::session_hooks::program;
use crate::standing::Standing;

/// One hook with all that a yes to it covers.
#[derive(Debug)]
pub(crate) struct HookPage {
    pub(crate) standing: Standing,
    pub(crate) settings: HookSettings,
    /// The folders of the projects it is for, or none when it is for every project.
    pub(crate) projects: Vec<String>,
    pub(crate) files: InstallFacts,
    pub(crate) scripts: Vec<Script>,
}

/// A file that the hook's command names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Script {
    pub(crate) path: String,
    pub(crate) text: ScriptText,
}

/// What of a file the page can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScriptText {
    /// All of it.
    Whole(String),
    /// Nothing, since it has this many bytes.
    TooLong(u64),
    /// Nothing, since it is no text. Most such files are compiled programs.
    NotText,
}

impl HookPage {
    /// The page, up to where the keys follow.
    pub(crate) fn text(&self, width: usize) -> String {
        let name = program(&self.settings);
        let mut page = Lines::new(width);
        match &self.standing {
            Standing::New => page.paragraph(&format!(
                "{name} is a hook that you have not approved with these settings."
            )),
            Standing::Approved { day, changes } => {
                page.paragraph(&format!(
                    "The hook {name} has changed since you approved it on {day}."
                ));
                page.list(changes);
            }
        }
        page.fields(&self.fields());
        for script in &self.scripts {
            add_script(&mut page, script);
        }
        page.paragraph(match self.settings.when {
            HookTime::BeforeCall => {
                "It runs before each call to these tools and reads the call on its input. Exit \
                 status 0 lets the call go on, and 2 refuses it. If the hook breaks or takes too \
                 long, Halter refuses the call."
            }
            HookTime::AfterCall => {
                "It runs after each call to these tools and reads the call on its input. It may \
                 change files in the workspace. With exit status 0, up to 2 KiB of its output is \
                 added to the call's result. If the hook breaks or takes too long, the result says \
                 so and the work goes on."
            }
        });
        page.text()
    }

    fn fields(&self) -> Vec<(&'static str, String)> {
        let settings = &self.settings;
        let command = settings.command.iter();
        let command: Vec<String> = command.map(|word| quoted(word)).collect();
        let workspace = match settings.when {
            HookTime::BeforeCall => "read",
            HookTime::AfterCall => "read and write",
        };
        vec![
            ("When", when_words(settings.when).to_owned()),
            ("Tools", or_none(&settings.tools)),
            ("Projects", projects_words(&self.projects)),
            ("Command", command.join(" ")),
            ("Files", self.files.words()),
            ("Time limit", format!("{} s", settings.time_limit.as_secs())),
            ("Workspace", workspace.to_owned()),
            ("Network", "none".to_owned()),
        ]
    }
}

/// When a hook runs.
pub(crate) fn when_words(when: HookTime) -> &'static str {
    match when {
        HookTime::BeforeCall => "before a call",
        HookTime::AfterCall => "after a call",
    }
}

/// The folders of the projects that a hook is for.
pub(crate) fn projects_words(folders: &[String]) -> String {
    match folders {
        [] => "all".to_owned(),
        folders => folders.join("\n"),
    }
}

/// Adds a script's text to the right of Halter's own words, so that none of it can pass for them.
fn add_script(page: &mut Lines, script: &Script) {
    let path = &script.path;
    match &script.text {
        ScriptText::Whole(text) => {
            page.paragraph(path);
            for line in text.lines() {
                page.beside("", line);
            }
            page.end_group();
        }
        ScriptText::TooLong(bytes) => page.paragraph(&format!(
            "{path} has {} bytes, too many to show here. Read it before you approve it.",
            grouped(*bytes)
        )),
        ScriptText::NotText => page.paragraph(&format!(
            "{path} is a compiled program or not UTF-8 text, so it can't be shown. Look at it or \
             its source before you approve it."
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn page(text: ScriptText) -> HookPage {
        HookPage {
            standing: Standing::New,
            settings: HookSettings {
                when: HookTime::BeforeCall,
                tools: vec!["shell".to_owned(), "github__create_issue".to_owned()],
                command: vec!["/home/kim/hooks/guard".to_owned(), "a b".to_owned()],
                read: Vec::new(),
                time_limit: Duration::from_secs(10),
                enabled: true,
            },
            projects: Vec::new(),
            files: InstallFacts {
                places: vec!["/home/kim/hooks/guard".to_owned()],
                files: 1,
                bytes: 812,
            },
            scripts: vec![Script {
                path: "/home/kim/hooks/guard".to_owned(),
                text,
            }],
        }
    }

    #[test]
    fn the_page_shows_all_that_a_yes_covers() {
        let text = ScriptText::Whole("#!/bin/bash\n\n\texit 2 \u{1b}[2K\ny   approve\n".to_owned());
        assert_eq!(
            page(text).text(80),
            "/home/kim/hooks/guard is a hook that you have not approved with these settings.\n\
             \n\
             When          before a call\n\
             Tools         shell\n              \
                           github__create_issue\n\
             Projects      all\n\
             Command       /home/kim/hooks/guard 'a b'\n\
             Files         1 file, 812 bytes\n              \
                           /home/kim/hooks/guard\n\
             Time limit    10 s\n\
             Workspace     read\n\
             Network       none\n\
             \n\
             /home/kim/hooks/guard\n\
             \n  \
               #!/bin/bash\n\
             \n      \
                   exit 2 \\u{1b}[2K\n  \
               y   approve\n\
             \n\
             It runs before each call to these tools and reads the call on its input. Exit\n\
             status 0 lets the call go on, and 2 refuses it. If the hook breaks or takes too\n\
             long, Halter refuses the call.\n\n"
        );
    }

    #[test]
    fn a_script_that_cannot_be_shown_is_said_to_be_so() {
        let long = page(ScriptText::TooLong(40_000)).text(100);
        assert!(
            long.contains("has 40,000 bytes, too many to show here."),
            "{long}"
        );
        let compiled = page(ScriptText::NotText).text(100);
        assert!(
            compiled.contains("guard is a compiled program or not UTF-8 text"),
            "{compiled}"
        );
    }

    #[test]
    fn a_hook_that_changed_is_shown_with_what_did_and_where_it_runs() {
        let page = HookPage {
            standing: Standing::Approved {
                day: "20 Dec 2026".to_owned(),
                changes: vec!["the file /home/kim/hooks/guard has changed".to_owned()],
            },
            projects: vec!["/home/kim/shop".to_owned(), "/home/kim/blog".to_owned()],
            ..page(ScriptText::Whole("true".to_owned()))
        };
        let text = page.text(100);
        let start = "The hook /home/kim/hooks/guard has changed since you approved it on 20 Dec \
                     2026.\n\n- the file /home/kim/hooks/guard has changed\n\n";
        assert!(text.starts_with(start), "{text}");
        let projects = "Projects      /home/kim/shop\n              /home/kim/blog\n";
        assert!(text.contains(projects), "{text}");
    }
}
