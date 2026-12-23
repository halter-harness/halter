//! The warning before a session whose workspace holds credential files.

use std::path::{Path, PathBuf};

use halter_core::credential_files::{CredentialFiles, MOST_ENTRIES_SEARCHED};
use halter_core::sandbox_setting::SandboxSetting;

use crate::stored_keys::readable_keys_warning;

/// The lines of the warning for what the search found in `workspace`, or none when commands can
/// read none of it and the search looked everywhere. In the `os` setting a file under one of
/// the policy's `hidden` paths is left out, since commands cannot read it. Each line is a
/// sentence with no `halter:` in front, so the terminal and the full-screen session can each
/// show it their own way.
pub(crate) fn credential_warning(
    found: &CredentialFiles,
    workspace: &Path,
    hidden: &[PathBuf],
    setting: SandboxSetting,
) -> Vec<String> {
    let readable: Vec<String> = found
        .found
        .iter()
        .filter(|name| match setting {
            SandboxSetting::Os => !is_hidden(&workspace.join(name), hidden),
            SandboxSetting::Outside => true,
        })
        // A file name can hold a control character that would move the cursor or change the
        // colours of the terminal it is shown in.
        .map(|name| name.escape_debug().to_string())
        .collect();
    let mut lines = Vec::new();
    if !readable.is_empty() {
        let advice = match setting {
            SandboxSetting::Os => {
                "Move a live token out of the project, or hide the file with the hidden list of \
                 the project's table in the policy."
            }
            SandboxSetting::Outside => {
                "Move a live token out of the project: with the sandbox outside, the policy's \
                 hidden list does not apply."
            }
        };
        lines.push(format!(
            "Commands can read these files in the workspace, whose names usually mean they hold \
             credentials: {}. {advice}",
            readable.join(", ")
        ));
    }
    if found.search_stopped {
        lines.push(format!(
            "The search for credential files stopped after {MOST_ENTRIES_SEARCHED} files, so the \
             workspace may hold more than it names."
        ));
    }
    lines
}

/// Whether `path` is one of the `hidden` paths or inside one. A hidden path is compared after
/// its links are followed, as the workspace path already is.
fn is_hidden(path: &Path, hidden: &[PathBuf]) -> bool {
    hidden.iter().any(|hidden| {
        let real = hidden.canonicalize().unwrap_or_else(|_| hidden.clone());
        path.starts_with(&real)
    })
}

/// Prints the warning for `found`, if any, and the one for stored API keys that commands can read,
/// on standard error before the session starts.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_credential_files(
    found: &CredentialFiles,
    workspace: &Path,
    hidden: &[PathBuf],
    setting: SandboxSetting,
) {
    let of_files = credential_warning(found, workspace, hidden, setting);
    for line in of_files.into_iter().chain(readable_keys_warning(setting)) {
        eprintln!("halter: {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(names: &[&str], search_stopped: bool) -> CredentialFiles {
        CredentialFiles {
            found: names.iter().map(|name| (*name).to_owned()).collect(),
            search_stopped,
        }
    }

    fn warning(found: &CredentialFiles, hidden: &[&str], setting: SandboxSetting) -> Vec<String> {
        let hidden: Vec<PathBuf> = hidden.iter().map(PathBuf::from).collect();
        credential_warning(found, Path::new("/made-up/project"), &hidden, setting)
    }

    #[test]
    fn nothing_found_everywhere_needs_no_warning() {
        assert_eq!(
            warning(&found(&[], false), &[], SandboxSetting::Os),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_warning_names_each_file_and_what_to_do() {
        let lines = warning(
            &found(&[".env", "deploy/prod.tfvars"], false),
            &[],
            SandboxSetting::Os,
        );
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("credentials: .env, deploy/prod.tfvars."),
            "{lines:?}"
        );
        assert!(lines[0].contains("hide the file with the hidden list"));
    }

    #[test]
    fn a_file_the_policy_hides_is_not_named_in_the_os_setting() {
        let files = found(&[".env", "deploy/prod.tfvars"], false);
        let lines = warning(&files, &["/made-up/project/deploy"], SandboxSetting::Os);
        assert!(lines[0].contains("credentials: .env."), "{lines:?}");

        let all_hidden = warning(
            &files,
            &["/made-up/project/.env", "/made-up/project/deploy"],
            SandboxSetting::Os,
        );
        assert_eq!(all_hidden, Vec::<String>::new());
    }

    #[test]
    fn with_the_sandbox_outside_every_file_is_named_and_hiding_is_not_offered() {
        let lines = warning(
            &found(&[".env"], false),
            &["/made-up/project/.env"],
            SandboxSetting::Outside,
        );
        assert!(lines[0].contains("credentials: .env."), "{lines:?}");
        assert!(lines[0].contains("does not apply"), "{lines:?}");
        assert!(!lines[0].contains("hide the file"), "{lines:?}");
    }

    #[test]
    fn a_control_character_in_a_name_is_shown_escaped() {
        let lines = warning(&found(&["a\u{1b}[2J.env"], false), &[], SandboxSetting::Os);
        assert!(lines[0].contains("a\\u{1b}[2J.env"), "{lines:?}");
        assert!(!lines[0].contains('\u{1b}'));
    }

    #[test]
    fn a_search_that_stopped_says_so_with_or_without_files() {
        let alone = warning(&found(&[], true), &[], SandboxSetting::Os);
        assert_eq!(alone.len(), 1);
        assert!(alone[0].contains("stopped after 20000 files"), "{alone:?}");
        let both = warning(&found(&[".env"], true), &[], SandboxSetting::Os);
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(both[0].contains(".env"));
        assert!(both[1].contains("stopped after 20000 files"));
    }
}
