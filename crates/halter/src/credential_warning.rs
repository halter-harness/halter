//! The warning before a session whose workspace holds credential files.

use std::path::{Path, PathBuf};

use halter_core::credential_files::{CredentialFiles, MOST_ENTRIES_SEARCHED};
use halter_core::policy::Policy;
use halter_core::sandbox::hidden_paths::built_in_hidden;
use halter_core::sandbox_setting::SandboxSetting;

use crate::halter_home::home_folder;
use crate::stored_keys::readable_keys_warning;

/// The lines of the warning for what the search found in `workspace`, or none when commands can
/// read none of it but what the user lets them and the search looked everywhere. Each line is a
/// sentence with no `halter:` in front, so the terminal and the full-screen session can each show
/// it their own way.
pub(crate) fn credential_warning(
    found: &CredentialFiles,
    workspace: &Path,
    policy: &Policy,
    setting: SandboxSetting,
) -> Vec<String> {
    let home = home_folder();
    let readable = readable_files(found, workspace, policy, setting, home.as_deref());
    warning_about(&readable, found.search_stopped, setting)
}

/// The warning about the files `readable`, found by a search that `stopped` early or not.
fn warning_about(readable: &[&str], stopped: bool, setting: SandboxSetting) -> Vec<String> {
    let readable: Vec<String> = readable
        .iter()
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
    if stopped {
        lines.push(format!(
            "The search for credential files stopped after {MOST_ENTRIES_SEARCHED} files, so the \
             workspace may hold more than it names."
        ));
    }
    lines
}

/// Those of the files `found` in `workspace` that commands can read and that the user has not said
/// they may. In the `os` setting that leaves out a file under one of the policy's `hidden` paths or
/// Halter's own in the user's home folder `home`, and a link to one, unless a folder that commands
/// may write lies between the two. In the `outside` setting nothing is hidden.
pub(crate) fn readable_files<'a>(
    found: &'a CredentialFiles,
    workspace: &Path,
    policy: &Policy,
    setting: SandboxSetting,
    home: Option<&Path>,
) -> Vec<&'a str> {
    let hidden: Vec<PathBuf> = match setting {
        SandboxSetting::Os => {
            let built_in = home.map(built_in_hidden);
            let built_in = built_in.into_iter().flatten();
            let named = policy.hidden.iter().cloned();
            named.chain(built_in).map(|path| followed(&path)).collect()
        }
        SandboxSetting::Outside => Vec::new(),
    };
    let writable = policy.writable.iter().map(|path| followed(path));
    let open: Vec<PathBuf> = writable.chain([followed(workspace)]).collect();
    // As in the sandbox, the deepest folder around a file decides.
    let depth = |path: &Path, places: &[PathBuf]| {
        let around = places.iter().filter(|place| path.starts_with(place));
        around.map(|place| place.components().count()).max()
    };
    let is_hidden = |path: &Path| {
        let hidden = depth(path, &hidden);
        hidden.is_some() && hidden >= depth(path, &open)
    };
    let is_unanswered = |name: &&str| {
        let path = workspace.join(name);
        depth(&path, &policy.left_readable).is_none()
            && !is_hidden(&path)
            && !is_hidden(&followed(&path))
    };
    let names = found.found.iter().map(String::as_str);
    names.filter(is_unanswered).collect()
}

/// `path` with its links followed, or as it is when it leads nowhere.
fn followed(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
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
    policy: &Policy,
    setting: SandboxSetting,
) {
    let of_files = credential_warning(found, workspace, policy, setting);
    for line in of_files.into_iter().chain(readable_keys_warning(setting)) {
        eprintln!("halter: {line}");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    fn found(names: &[&str], search_stopped: bool) -> CredentialFiles {
        CredentialFiles {
            found: names.iter().map(|name| (*name).to_owned()).collect(),
            search_stopped,
        }
    }

    fn warning_under(
        found: &CredentialFiles,
        policy: &Policy,
        setting: SandboxSetting,
    ) -> Vec<String> {
        let workspace = Path::new("/made-up/project");
        let readable = readable_files(found, workspace, policy, setting, None);
        warning_about(&readable, found.search_stopped, setting)
    }

    fn warning(found: &CredentialFiles, hidden: &[&str], setting: SandboxSetting) -> Vec<String> {
        let policy = Policy {
            hidden: hidden.iter().map(PathBuf::from).collect(),
            ..Policy::default()
        };
        warning_under(found, &policy, setting)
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
    fn a_file_left_readable_is_named_no_more() {
        let files = found(&[".env", ".env.local"], false);
        let policy = Policy {
            left_readable: vec!["/made-up/project/.env".into()],
            ..Policy::default()
        };
        for setting in [SandboxSetting::Os, SandboxSetting::Outside] {
            let lines = warning_under(&files, &policy, setting);
            assert!(lines[0].contains("credentials: .env.local."), "{lines:?}");
        }
    }

    #[test]
    fn a_file_that_halter_always_hides_is_not_named() {
        let home = Path::new("/made-up/home");
        let files = found(&["id_ed25519", "other.key"], false);
        let readable = |setting| {
            readable_files(
                &files,
                &home.join(".ssh"),
                &Policy::default(),
                setting,
                Some(home),
            )
        };
        assert_eq!(readable(SandboxSetting::Os), [""; 0]);
        assert_eq!(readable(SandboxSetting::Outside).len(), 2);
    }

    #[test]
    fn a_file_in_a_writable_folder_below_a_hidden_one_is_named() {
        let files = found(&[".env", "keys/a.pem", "keys/old/b.pem"], false);
        let home = Path::new("/made-up/home");
        let named = |workspace: &str, hidden: &[&str], writable: &[&str]| {
            let policy = Policy {
                hidden: hidden.iter().map(PathBuf::from).collect(),
                writable: writable.iter().map(PathBuf::from).collect(),
                ..Policy::default()
            };
            let workspace = Path::new(workspace);
            let named = readable_files(&files, workspace, &policy, SandboxSetting::Os, Some(home));
            named.into_iter().map(str::to_owned).collect::<Vec<_>>()
        };
        let all = &files.found;
        assert_eq!(named("/made-up/project", &["/made-up"], &[]), *all);
        let keys = ["/made-up/project/keys"];
        let old = ["/made-up/project/keys/old"];
        assert_eq!(named("/made-up/project", &keys, &[]), [".env"]);
        assert_eq!(
            named("/made-up/project", &keys, &old),
            [".env", "keys/old/b.pem"]
        );
        assert_eq!(named("/made-up/home/.ssh/project", &[], &[]), *all);
    }

    #[test]
    fn a_link_to_a_hidden_file_is_not_named() {
        let folder =
            std::env::temp_dir().join(format!("halter-hidden-link-{}", std::process::id()));
        fs::create_dir_all(folder.join("config")).unwrap();
        let workspace = folder.canonicalize().unwrap();
        fs::write(workspace.join("config/.env"), "A=made-up\n").unwrap();
        symlink("config/.env", workspace.join(".env")).unwrap();
        let files = found(&[".env", "config/.env"], false);
        let readable = |hidden: &[&str]| {
            let policy = Policy {
                hidden: hidden.iter().map(|path| workspace.join(path)).collect(),
                ..Policy::default()
            };
            readable_files(&files, &workspace, &policy, SandboxSetting::Os, None)
        };

        let with_none_hidden = readable(&[]);
        let with_its_target_hidden = readable(&["config/.env"]);

        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(with_none_hidden, [".env", "config/.env"]);
        assert_eq!(with_its_target_hidden, [""; 0]);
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
