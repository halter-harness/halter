//! The files the program of a server or a hook is made of: those its pin covers, which are the
//! ones its sandbox shows.

use std::ffi::OsStr;
use std::path::PathBuf;

use crate::install_files::{install_files, runs_in_node_or_python};
use crate::pinned_files::{PinError, PinnedFiles, pin_install};

/// What checks whether the certificate of a host is to be trusted when a program connects to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertificateCheck {
    /// The program itself, by its own list of authorities. Node and Python come with one.
    Program,
    /// The operating system, as far as is known. On macOS a compiled program, such as one written
    /// in Go or Swift, asks a service of the system. That service can fetch an address that the
    /// certificate names, so a program that may ask it has a narrow way out past its proxy.
    System,
}

/// The files of one program, read a moment ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInstall {
    /// The files and folders the pin starts from, as the policy file and the program name them.
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) pinned: PinnedFiles,
    pub(crate) certificate_check: CertificateCheck,
}

impl ExtensionInstall {
    /// Reads the install of the program that `command` starts, whose first word is an absolute
    /// path, and all that lies under each path in `read`. `search_path` is the `PATH` the
    /// program will run with.
    ///
    /// Fails when `pin_install` does.
    pub fn read(
        command: &[String],
        read: &[PathBuf],
        search_path: &OsStr,
    ) -> Result<ExtensionInstall, PinError> {
        let mut roots = install_files(command, search_path);
        roots.extend_from_slice(read);
        let pinned = pin_install(&roots)?;
        let certificate_check = if runs_in_node_or_python(command, search_path) {
            CertificateCheck::Program
        } else {
            CertificateCheck::System
        };
        Ok(ExtensionInstall {
            roots,
            pinned,
            certificate_check,
        })
    }

    /// What checks the certificates of the hosts the program connects to. The sandbox on macOS
    /// lets a program ask the system only when this is `System` and it may reach a host.
    pub fn certificate_check(&self) -> CertificateCheck {
        self.certificate_check
    }

    /// What each file held, to compare with what the user approved.
    pub fn pinned(&self) -> &PinnedFiles {
        &self.pinned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn the_program_and_all_it_may_read_are_pinned() {
        let folder =
            std::env::temp_dir().join(format!("halter-extension-install-{}", std::process::id()));
        fs::create_dir_all(folder.join("data")).unwrap();
        // A Mac's temporary folder is reached through a link.
        let folder = folder.canonicalize().unwrap();
        for file in ["serve", "data/words"] {
            fs::write(folder.join(file), file).unwrap();
        }
        let command = [folder.join("serve").display().to_string()];
        let install = ExtensionInstall::read(&command, &[folder.join("data")], OsStr::new(""));
        let pinned = pin_install(&[folder.join("serve"), folder.join("data")]);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(install.unwrap().pinned(), &pinned.unwrap());
    }

    #[test]
    fn a_program_in_node_or_python_checks_certificates_itself() {
        let folder =
            std::env::temp_dir().join(format!("halter-certificate-check-{}", std::process::id()));
        fs::create_dir_all(folder.join("bin")).unwrap();
        let folder = folder.canonicalize().unwrap();
        let bin = folder.join("bin");
        let program = |name: &str, text: &str| {
            let path = bin.join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path.display().to_string()
        };
        let node = program("node", "compiled");
        program("python3.13", "compiled");
        symlink("python3.13", bin.join("python3")).unwrap();
        symlink("python3.13", bin.join("snake")).unwrap();
        let framework = program("Python", "compiled");
        let compiled = program("github-mcp-server", "compiled");
        let python_tool = program("python-tool", "compiled");
        let shell = program("start", &format!("#!{compiled}\n"));
        let script = program("serve", "#!/usr/bin/env node\n");
        let by_link = program("notes", &format!("#!{}/snake -I\n", bin.display()));
        let own_script = folder.join("server.js").display().to_string();
        fs::write(&own_script, "").unwrap();
        let checked_by = |command: &[&str]| {
            let command: Vec<String> = command.iter().map(|word| (*word).to_owned()).collect();
            let install = ExtensionInstall::read(&command, &[], bin.as_os_str());
            install.map(|install| install.certificate_check())
        };
        let by_program = [
            vec![node.as_str(), &own_script],
            vec![&framework],
            vec![&script],
            vec![&by_link],
            vec!["/usr/bin/env", "python3", "-m", "server"],
        ]
        .map(|command| (checked_by(&command), command));
        // A compiled program that is only given a script does not run in Node.
        let by_system = [
            vec![compiled.as_str()],
            vec![&compiled, &node],
            vec![&python_tool],
            vec![&shell],
        ]
        .map(|command| (checked_by(&command), command));
        fs::remove_dir_all(&folder).unwrap();
        for (check, command) in by_program {
            assert_eq!(check.unwrap(), CertificateCheck::Program, "{command:?}");
        }
        for (check, command) in by_system {
            assert_eq!(check.unwrap(), CertificateCheck::System, "{command:?}");
        }
    }
}
