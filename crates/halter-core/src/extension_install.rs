//! The files the program of a server or a hook is made of: those its pin covers, which are the
//! ones its sandbox shows.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::install_files::{install_files, is_node_or_python, programs};
use crate::mach_program::is_mach_program;
use crate::pinned_files::{PinError, PinnedEntry, PinnedFiles, pin_install};
use crate::sandbox::extension_files::system_folders;

/// What checks whether the certificate of a host is to be trusted when a program connects to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertificateCheck {
    /// The program itself, by its own list of authorities. Node and Python come with one, and
    /// nothing else in the install is a compiled program.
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
        let certificate_check = certificate_check(command, search_path, &pinned);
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

    /// What the program sees besides the system's own folders: the files and folders the install
    /// starts from, as the policy file and the program name them, and each place outside them that
    /// one of them leads to when it is a link, or that a link in one of them leads to. All that
    /// lies in one of the folders is part of the install.
    pub fn places(&self) -> Vec<PathBuf> {
        let mut places: Vec<PathBuf> = Vec::new();
        for root in &self.roots {
            if !places.contains(root) {
                places.push(root.clone());
            }
        }
        let targets = self.pinned.entries().values().filter_map(|entry| {
            let PinnedEntry::Link(target) = entry else {
                return None;
            };
            // One that leads nowhere has nothing to show.
            Path::new(target).exists().then(|| target.into())
        });
        let roots = self
            .roots
            .iter()
            .filter_map(|root| root.canonicalize().ok());
        let system: Vec<&Path> = system_folders().collect();
        for real in roots.chain(targets) {
            let is_known = system.iter().any(|folder| real.starts_with(folder))
                || places.iter().any(|place| real.starts_with(place));
            if !is_known {
                places.push(real);
            }
        }
        places
    }

    /// What each file held, to compare with what the user approved.
    pub fn pinned(&self) -> &PinnedFiles {
        &self.pinned
    }
}

/// What checks certificates for the program that `command` starts, whose install is `pinned`. A
/// script of Node or Python may be there only to start a compiled program from its package.
fn certificate_check(
    command: &[String],
    search_path: &OsStr,
    pinned: &PinnedFiles,
) -> CertificateCheck {
    let programs = programs(command, search_path);
    if !programs.iter().any(|program| is_node_or_python(program)) {
        return CertificateCheck::System;
    }
    // These run the script and nothing else, such as `env`. The pins have each by its real path.
    let runs_it: Vec<PathBuf> = programs
        .iter()
        .filter_map(|program| fs::canonicalize(program).ok())
        .collect();
    let is_in_the_package =
        |file: &Path| !runs_it.iter().any(|program| program == file) && !is_node_or_python(file);
    let has_a_compiled_program = pinned.entries().iter().any(|(path, entry)| {
        let file = Path::new(path);
        matches!(entry, PinnedEntry::File(_)) && is_in_the_package(file) && is_mach_program(file)
    });
    if has_a_compiled_program {
        CertificateCheck::System
    } else {
        CertificateCheck::Program
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mach_program::tests::compiled;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A folder of its own, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let folder = format!("halter-extension-install-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            fs::create_dir_all(&folder).expect("the temporary folder is writable");
            // A Mac's temporary folder is reached through a link.
            Scratch(folder.canonicalize().expect("the folder was just made"))
        }

        /// Writes a program at the path `inside`, and returns its whole path.
        fn program(&self, inside: &str, bytes: impl AsRef<[u8]>) -> String {
            let path = self.0.join(inside);
            let folder = path.parent().expect("a file lies in a folder");
            fs::create_dir_all(folder).expect("the scratch folder is writable");
            fs::write(&path, bytes).expect("the scratch folder is writable");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .expect("the file was just made");
            path.display().to_string()
        }

        /// What checks certificates for `command`, with `bin` as the only folder of the search
        /// path.
        fn checked_by(&self, command: &[&str]) -> CertificateCheck {
            let command: Vec<String> = command.iter().map(|word| (*word).to_owned()).collect();
            ExtensionInstall::read(&command, &[], self.0.join("bin").as_os_str())
                .expect("the install can be read")
                .certificate_check()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A drop cannot report an error, and a folder left in the temporary folder harms
            // nothing.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_program_and_all_it_may_read_are_pinned() {
        let scratch = Scratch::new("pinned");
        let serve = scratch.program("serve", "serve");
        scratch.program("data/words", "words");
        let data = scratch.0.join("data");
        let install = ExtensionInstall::read(
            std::slice::from_ref(&serve),
            std::slice::from_ref(&data),
            OsStr::new(""),
        );
        let pinned = pin_install(&[serve.into(), data]);
        assert_eq!(install.unwrap().pinned(), &pinned.unwrap());
    }

    #[test]
    fn a_place_that_a_link_leads_to_is_named_beside_the_install() {
        let scratch = Scratch::new("places");
        let serve = scratch.program("server/serve", "serve");
        scratch.program("server/lib/a", "a");
        scratch.program("data/words", "words");
        let server = scratch.0.join("server");
        let data = scratch.0.join("data");
        symlink(&data, server.join("words")).unwrap();
        symlink("lib/a", server.join("inside")).unwrap();
        symlink("/usr/bin/env", server.join("env")).unwrap();
        symlink("/no/such/file", server.join("nowhere")).unwrap();
        let install = ExtensionInstall::read(
            std::slice::from_ref(&serve),
            &[server.clone(), server.clone()],
            OsStr::new(""),
        );
        let places = [Path::new(&serve), &server, &data];
        assert_eq!(install.unwrap().places(), places);
    }

    #[test]
    fn an_install_that_is_itself_a_link_is_named_with_the_place_it_leads_to() {
        let scratch = Scratch::new("linked");
        let real = scratch.program("app/2.1/serve", "serve");
        let other = scratch.program("app/2.1/other", "other");
        fs::create_dir(scratch.0.join("bin")).unwrap();
        let serve = scratch.0.join("bin/serve");
        symlink(&real, &serve).unwrap();
        let files = scratch.0.join("files");
        symlink("app", &files).unwrap();
        let command = [serve.display().to_string()];
        let places = |more: &[PathBuf]| {
            let install = ExtensionInstall::read(&command, more, OsStr::new(""));
            install.unwrap().places()
        };
        assert_eq!(places(&[]), [serve.clone(), real.into()]);
        let app = scratch.0.join("app");
        assert_eq!(
            places(&[other.clone().into(), files.clone()])[..3],
            [serve, other.into(), files]
        );
        assert!(places(&[scratch.0.join("files")]).contains(&app));
    }

    #[test]
    fn a_script_of_node_or_python_checks_certificates_itself() {
        let scratch = Scratch::new("scripts");
        let node = scratch.program("bin/node", compiled(2));
        let python = scratch.program("bin/python3.13", compiled(2));
        let env = scratch.program("bin/env", compiled(2));
        let bin = scratch.0.join("bin");
        symlink("python3.13", bin.join("python3")).unwrap();
        symlink("python3.13", bin.join("snake")).unwrap();
        let script = scratch.program("serve", "#!/usr/bin/env node\n");
        let by_link = scratch.program("notes", format!("#!{}/snake -I\n", bin.display()));
        let own_script = scratch.program("server.js", "");
        for command in [
            vec![node.as_str(), &own_script],
            vec![&script],
            vec![&by_link],
            vec![&env, "python3", "-m", "server"],
            vec![&python],
        ] {
            let checked_by = scratch.checked_by(&command);
            assert_eq!(checked_by, CertificateCheck::Program, "{command:?}");
        }
        for name in ["Python", "python", "python3.13t", "pythonw", "pypy3"] {
            let program = scratch.program(name, compiled(2));
            let checked_by = scratch.checked_by(&[&program]);
            assert_eq!(checked_by, CertificateCheck::Program, "{name}");
        }
    }

    #[test]
    fn the_system_checks_certificates_for_what_neither_node_nor_python_runs() {
        let scratch = Scratch::new("compiled");
        let node = scratch.program("bin/node", compiled(2));
        let server = scratch.program("github-mcp-server", compiled(2));
        let python_tool = scratch.program("python-tool", compiled(2));
        let shell = scratch.program("start", format!("#!{server}\n"));
        // One that is only given Node does not run in it.
        for command in [
            vec![server.as_str()],
            vec![&server, &node],
            vec![&python_tool],
            vec![&shell],
        ] {
            let checked_by = scratch.checked_by(&command);
            assert_eq!(checked_by, CertificateCheck::System, "{command:?}");
        }
    }

    #[test]
    fn the_system_checks_certificates_for_a_script_that_comes_with_a_compiled_program() {
        let scratch = Scratch::new("wrapper");
        scratch.program("bin/node", compiled(2));
        let script = "#!/usr/bin/env node\n";
        let wrapper = scratch.program("one/node_modules/wrapper/start.js", script);
        assert_eq!(scratch.checked_by(&[&wrapper]), CertificateCheck::Program);
        // A library runs inside Node.
        scratch.program("one/node_modules/wrapper/build/part.node", compiled(8));
        assert_eq!(scratch.checked_by(&[&wrapper]), CertificateCheck::Program);
        scratch.program("one/node_modules/wrapper-mac/bin/server", compiled(2));
        assert_eq!(scratch.checked_by(&[&wrapper]), CertificateCheck::System);
    }
}
