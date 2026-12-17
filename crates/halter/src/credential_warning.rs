//! The warning before a session whose workspace holds credential files.

use halter_core::credential_files::{CredentialFiles, MOST_ENTRIES_SEARCHED};

/// The warning for what the search `found`, or none when it found nothing and looked
/// everywhere.
pub(crate) fn credential_warning(found: &CredentialFiles) -> Option<String> {
    let stopped = found.search_stopped.then(|| {
        format!(
            "halter: the search for credential files stopped after {MOST_ENTRIES_SEARCHED} \
             files, so the workspace may hold more than it names"
        )
    });
    if found.found.is_empty() {
        return stopped;
    }
    let mut warning = format!(
        "halter: commands can read these files, whose names usually mean they hold credentials: \
         {}. Move a live token out of the project, or hide the file with the hidden list of the \
         project's table in the policy",
        found.found.join(", ")
    );
    if let Some(stopped) = stopped {
        warning.push('\n');
        warning.push_str(&stopped);
    }
    Some(warning)
}

/// Prints the warning for `found`, if any, on standard error before the session starts.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_credential_files(found: &CredentialFiles) {
    if let Some(warning) = credential_warning(found) {
        eprintln!("{warning}");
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

    #[test]
    fn nothing_found_everywhere_needs_no_warning() {
        assert_eq!(credential_warning(&found(&[], false)), None);
    }

    #[test]
    fn the_warning_names_each_file_and_what_to_do() {
        let warning = credential_warning(&found(&[".env", "deploy/prod.tfvars"], false)).unwrap();
        assert!(
            warning.contains("credentials: .env, deploy/prod.tfvars."),
            "{warning}"
        );
        assert!(warning.contains("Move a live token out of the project"));
        assert!(!warning.contains("stopped"));
    }

    #[test]
    fn a_search_that_stopped_says_so_with_or_without_files() {
        let alone = credential_warning(&found(&[], true)).unwrap();
        assert!(alone.contains("stopped after 20000 files"), "{alone}");
        let both = credential_warning(&found(&[".env"], true)).unwrap();
        assert!(both.contains(".env"));
        assert!(both.contains("stopped after 20000 files"), "{both}");
    }
}
