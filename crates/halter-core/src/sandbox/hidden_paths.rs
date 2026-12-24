//! The built-in list of paths a sandboxed command can neither read nor write: where credentials,
//! shell history, browser profiles and, on Linux, the sockets of Docker and of key agents live.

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

/// Where Docker or a key agent listens on a Unix socket: the socket, or the folder it lies in. A
/// socket that a command can see it can also use, and the program behind it runs outside the
/// sandbox.
const SOCKET_PLACES: [&str; 8] = [
    ".colima",
    // Where Colima keeps its files when there is no `.colima`.
    ".config/colima",
    // Not all of `.rd`, which also holds programs such as `kubectl` and `helm`.
    ".rd/docker.sock",
    // Rancher Desktop's virtual machine, with the socket of an open SSH connection into it.
    ".local/share/rancher-desktop",
    ".1password",
    ".bitwarden-ssh-agent.sock",
    "snap/bitwarden/current/.bitwarden-ssh-agent.sock",
    ".var/app/com.bitwarden.desktop/data/.bitwarden-ssh-agent.sock",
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
///
/// The sockets of Docker and of key agents are in it on Linux alone. The macOS sandbox lets a
/// command connect only to sockets in the folders it may write.
pub fn built_in_hidden(home: &Path) -> Vec<PathBuf> {
    let socket_places: &[&str] = if cfg!(target_os = "linux") {
        &SOCKET_PLACES
    } else {
        &[]
    };
    CREDENTIAL_FOLDERS
        .iter()
        .chain(&CREDENTIAL_FILES)
        .chain(&HISTORY_FILES)
        .chain(&BROWSER_FOLDERS)
        .chain(socket_places)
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
    fn sockets_are_hidden_on_linux_alone() {
        let hidden = built_in_hidden(Path::new("/home/someone"));
        let is_hidden = hidden.contains(&PathBuf::from("/home/someone/.colima"));
        assert_eq!(is_hidden, cfg!(target_os = "linux"));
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
