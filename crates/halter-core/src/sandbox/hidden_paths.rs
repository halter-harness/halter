//! The built-in list of paths a sandboxed command can neither read nor write: where credentials,
//! shell history and browser profiles live.

use std::path::{Path, PathBuf};

/// Folders that hold credentials for a cloud, a cluster, a registry or a signing key.
const CREDENTIAL_FOLDERS: [&str; 10] = [
    ".ssh",
    ".aws",
    ".azure",
    ".config/gcloud",
    ".kube",
    ".docker",
    ".gnupg",
    ".config/gh",
    ".terraform.d",
    // The desktop keyring on Linux, the counterpart of the macOS keychains.
    ".local/share/keyrings",
];

/// Single files that hold a password or a token.
const CREDENTIAL_FILES: [&str; 8] = [
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".vault-token",
    ".cargo/credentials.toml",
    // The name older versions of Cargo wrote, which Cargo still reads.
    ".cargo/credentials",
    ".pgpass",
];

/// History files of shells and interactive tools, where a pasted token often ends up.
const HISTORY_FILES: [&str; 9] = [
    ".bash_history",
    ".zsh_history",
    ".zhistory",
    ".local/share/fish/fish_history",
    ".python_history",
    ".node_repl_history",
    ".psql_history",
    ".mysql_history",
    ".sqlite_history",
];

/// Browser profiles, which hold cookies and saved passwords, and on macOS the keychains.
const BROWSER_FOLDERS: [&str; 12] = [
    ".mozilla",
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Firefox",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "Library/Safari",
    "Library/Cookies",
    "Library/Keychains",
];

/// Whether `relative`, a path inside a folder that may be the user's home, is or lies in one
/// of the credential folders or files of the built-in list.
pub(crate) fn in_credential_place(relative: &Path) -> bool {
    CREDENTIAL_FOLDERS
        .iter()
        .chain(&CREDENTIAL_FILES)
        .any(|place| relative.starts_with(place))
}

/// The built-in hidden paths under the user's `home` folder, credentials first. A path that
/// does not exist on this machine is in the list all the same; the sandbox skips it.
pub fn built_in_hidden(home: &Path) -> Vec<PathBuf> {
    CREDENTIAL_FOLDERS
        .iter()
        .chain(&CREDENTIAL_FILES)
        .chain(&HISTORY_FILES)
        .chain(&BROWSER_FOLDERS)
        .map(|path| home.join(path))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_path_lies_under_the_home_folder() {
        let hidden = built_in_hidden(Path::new("/home/someone"));
        assert!(hidden.contains(&PathBuf::from("/home/someone/.ssh")));
        for path in [".cargo/credentials.toml", ".cargo/credentials", ".pgpass"] {
            assert!(
                hidden.contains(&Path::new("/home/someone").join(path)),
                "{path}"
            );
        }
        assert!(hidden.iter().all(|path| path.starts_with("/home/someone/")));
    }

    #[test]
    fn a_path_in_a_credential_folder_or_file_is_a_credential_place() {
        for path in [
            ".aws/credentials",
            ".kube/config",
            ".config/gh/hosts.yml",
            ".pgpass",
        ] {
            assert!(in_credential_place(Path::new(path)), "{path}");
        }
        for path in [
            "deploy.sh",
            "scripts/.aws.sh",
            ".awsome/run.sh",
            "src/.aws/x",
        ] {
            assert!(!in_credential_place(Path::new(path)), "{path}");
        }
    }
}
