//! The files the program of a server or a hook is made of: those its pin covers, which are the
//! ones its sandbox shows.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::install_files::{install_files, is_node_or_python, programs};
use crate::linked_libraries::linked_libraries;
use crate::mach_file::read_mach_file;
use crate::pinned_files::{PinError, PinnedEntry, PinnedFiles, pin_install};
use crate::python_library::{added_folders, python_library};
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
    /// Folders in the install that its Python does without. They are not shown, so whatever the
    /// user's other programs put there changes nothing here.
    pub(crate) left_out: Vec<PathBuf>,
    /// The roots that are libraries, by the paths they are loaded from, with their settings.
    pub(crate) libraries: Vec<PathBuf>,
    /// The folders from which its Python loads modules besides, each with the file that says so.
    /// They are no part of the install, and the program does without those it is not shown.
    pub(crate) added_folders: BTreeMap<PathBuf, PathBuf>,
    pub(crate) pinned: PinnedFiles,
    pub(crate) certificate_check: CertificateCheck,
}

/// The files and folders that the install of the program that `command` starts begins with: the
/// program's own, the library of its Python, and each path in `read`. Nothing in them is read, and the
/// compiled libraries of a Mac are not among them.
pub(crate) fn named_files(
    command: &[String],
    read: &[PathBuf],
    search_path: &OsStr,
) -> Vec<PathBuf> {
    let mut files = install_files(command, search_path);
    files.extend_from_slice(read);
    let programs = programs(command, search_path);
    let pythons = programs
        .iter()
        .filter_map(|program| python_library(program));
    files.extend(pythons.flat_map(|python| python.folders));
    files
}

impl ExtensionInstall {
    /// Reads the install of the program that `command` starts, whose first word is an absolute
    /// path, and all that lies under each path in `read`. `search_path` is the `PATH` the
    /// program will run with. The library of a Python and the compiled libraries of a Mac are
    /// part of it, wherever they lie.
    ///
    /// Fails when `pin_install` does.
    pub fn read(
        command: &[String],
        read: &[PathBuf],
        search_path: &OsStr,
    ) -> Result<ExtensionInstall, PinError> {
        let mut roots = named_files(command, read, search_path);
        let mut left_out: Vec<PathBuf> = programs(command, search_path)
            .iter()
            .filter_map(|program| python_library(program)?.unused)
            .collect();
        // The user can still ask for them.
        left_out.retain(|folder| !read.iter().any(|path| asks_for(path, folder)));
        let mut pinned = pin_install(&roots, &left_out)?;
        let libraries: Vec<PathBuf> = linked_libraries(&pinned).into_iter().collect();
        if !libraries.is_empty() {
            roots.extend_from_slice(&libraries);
            pinned = pin_install(&roots, &left_out)?;
        }
        let added_folders = added_folders(&programs(command, search_path), &pinned);
        let certificate_check = certificate_check(command, search_path, &pinned);
        Ok(ExtensionInstall {
            roots,
            left_out,
            libraries,
            added_folders,
            pinned,
            certificate_check,
        })
    }

    /// This install without the folders of compiled modules, called `__pycache__`, that are not as
    /// `approved` has them. In their place its pin has what was approved, and the program is not
    /// shown them.
    ///
    /// Python writes such a folder beside a module when any program first uses it, so with the
    /// library of a shared Python they change all the time. A program that can't see one compiles
    /// the module itself, from the source that is pinned. When there are more of them than a
    /// sandbox can hide, all of them stay, and the install counts as changed. So does one that is
    /// not inside a folder of the install, since nothing would hide it.
    #[must_use]
    pub fn with_approved_caches(mut self, approved: &PinnedFiles) -> ExtensionInstall {
        let places = self.places();
        let is_shown = |cache: &Path| {
            let lies_in = |place: &PathBuf| cache.starts_with(place) && cache != place;
            places.iter().any(lies_in)
        };
        let set_aside = self.pinned.keep_approved_caches(approved, is_shown);
        self.left_out.extend(set_aside);
        self
    }

    /// What checks the certificates of the hosts the program connects to. The sandbox on macOS
    /// lets a program ask the system only when this is `System` and it may reach a host.
    pub fn certificate_check(&self) -> CertificateCheck {
        self.certificate_check
    }

    /// What the program sees besides the system's own folders: the files and folders the install
    /// starts from, as the policy file and the program name them, and each place outside them that
    /// one of them leads to when it is a link, or that a link in one of them leads to. All that
    /// lies in one of the folders is part of the install. The compiled libraries are left out,
    /// since there can be dozens: `library_folders` tells of them.
    pub fn places(&self) -> Vec<PathBuf> {
        let libraries = self.real_libraries();
        let is_library = |path: &PathBuf| libraries.contains(path) || self.libraries.contains(path);
        let mut places: Vec<PathBuf> = Vec::new();
        for root in &self.roots {
            if !places.contains(root) && !is_library(root) {
                places.push(root.clone());
            }
        }
        // One that leads nowhere has nothing to show.
        let targets = self.links().map(|(_, target)| target);
        let targets = targets.filter(|target| target.exists());
        let roots = self
            .roots
            .iter()
            .filter_map(|root| root.canonicalize().ok());
        let system: Vec<&Path> = system_folders().collect();
        for real in roots.chain(targets.map(Path::to_owned)) {
            let is_known = is_library(&real)
                || system.iter().any(|folder| real.starts_with(folder))
                || places.iter().any(|place| real.starts_with(place));
            if !is_known {
                places.push(real);
            }
        }
        places
    }

    /// How many compiled libraries of a Mac the program loads from outside the places above, with
    /// the files they read, below each of the folders that hold them. A folder is given by the
    /// first two steps of its path, such as `/opt/homebrew`.
    pub fn library_folders(&self) -> BTreeMap<PathBuf, usize> {
        let mut folders = BTreeMap::new();
        for library in self.real_libraries() {
            // The first of the three is the top folder itself.
            let folder = library.components().take(3).collect();
            *folders.entry(folder).or_default() += 1;
        }
        folders
    }

    fn real_libraries(&self) -> BTreeSet<PathBuf> {
        let libraries = self.libraries.iter();
        libraries
            .filter_map(|library| library.canonicalize().ok())
            .collect()
    }

    /// The folders outside the install from which its Python loads modules when it is shown them,
    /// each with the file that says so. A command that can write in one decides what a program that
    /// sees it does.
    pub fn added_folders(&self) -> &BTreeMap<PathBuf, PathBuf> {
        &self.added_folders
    }

    /// What each file held, to compare with what the user approved.
    pub fn pinned(&self) -> &PinnedFiles {
        &self.pinned
    }

    /// The links among the files the program is shown, each with the path it leads to.
    pub(crate) fn links(&self) -> impl Iterator<Item = (&Path, &Path)> {
        let is_left_out = |path: &Path| self.left_out.iter().any(|out| path.starts_with(out));
        let links = self.pinned.entries().iter().filter_map(|(path, entry)| {
            let PinnedEntry::Link(target) = entry else {
                return None;
            };
            Some((Path::new(path), Path::new(target)))
        });
        links.filter(move |(path, _)| !is_left_out(path))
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
    let is_program = |file: &Path| read_mach_file(file).is_some_and(|file| file.is_program);
    let has_a_compiled_program = pinned.entries().iter().any(|(path, entry)| {
        let file = Path::new(path);
        matches!(entry, PinnedEntry::File(_)) && is_in_the_package(file) && is_program(file)
    });
    if has_a_compiled_program {
        CertificateCheck::System
    } else {
        CertificateCheck::Program
    }
}

/// Whether `read`, a path the policy file names, is `folder`, lies in it or has it inside. Either
/// may be named through a link, as `python-3.13` leads to `python-3.13.1`.
fn asks_for(read: &Path, folder: &Path) -> bool {
    let overlap = |one: &Path, other: &Path| one.starts_with(other) || other.starts_with(one);
    let reals = fs::canonicalize(read)
        .ok()
        .zip(fs::canonicalize(folder).ok());
    overlap(read, folder) || reals.is_some_and(|(read, folder)| overlap(&read, &folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mach_file::tests::{compiled, compiled_with};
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

        fn path(&self, inside: &str) -> PathBuf {
            self.0.join(inside)
        }

        /// Makes a link at the path `inside` that leads to `target`.
        fn link(&self, target: &str, inside: &str) {
            let path = self.path(inside);
            let folder = path.parent().expect("a file lies in a folder");
            fs::create_dir_all(folder).expect("the scratch folder is writable");
            symlink(target, path).expect("nothing is there yet");
        }

        /// Writes a Python of its own below `inside`, with one module and one package installed
        /// for all its users, and returns the path of its program.
        fn python(&self, inside: &str) -> String {
            for file in ["os.py", "json/decoder.py", "site-packages/shared.py"] {
                self.program(&format!("{inside}/lib/python3.13/{file}"), file);
            }
            self.program(&format!("{inside}/bin/python3.13"), "python")
        }

        /// Writes a virtual environment below `inside` whose Python is a link to `python`.
        fn environment(&self, inside: &str, python: &str, uses_shared_packages: bool) -> String {
            let settings = format!("include-system-site-packages = {uses_shared_packages}\n");
            self.program(&format!("{inside}/pyvenv.cfg"), settings);
            self.link(python, &format!("{inside}/bin/python"));
            self.path(&format!("{inside}/bin/python"))
                .display()
                .to_string()
        }

        /// Whether the pin of `install` has a file at the path `inside`.
        fn pins(&self, install: &ExtensionInstall, inside: &str) -> bool {
            let path = self.path(inside).display().to_string();
            install.pinned().entries().contains_key(&path)
        }

        /// The libraries of `install`, by their paths inside the folder.
        fn libraries(&self, install: &ExtensionInstall) -> Vec<String> {
            let libraries = install.libraries.iter().map(|library| {
                let inside = library.strip_prefix(&self.0);
                inside
                    .expect("the libraries lie in it")
                    .display()
                    .to_string()
            });
            libraries.collect()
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

    /// The install of `program`, which may read `read` besides.
    fn read_install(program: &str, read: &[PathBuf]) -> ExtensionInstall {
        ExtensionInstall::read(&[program.to_owned()], read, OsStr::new(""))
            .expect("the install can be read")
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
        let pinned = pin_install(&[serve.into(), data], &[]);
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
    #[test]
    fn the_library_of_a_python_is_part_of_what_it_runs() {
        let scratch = Scratch::new("python");
        let python = scratch.python("python");
        let install = read_install(&python, &[]);
        assert!(scratch.pins(&install, "python/lib/python3.13/json/decoder.py"));
        assert!(scratch.pins(&install, "python/lib/python3.13/site-packages/shared.py"));
        assert_eq!(install.left_out, [] as [PathBuf; 0]);
        // The one that a Mac's framework starts in its place.
        let started = "python/Resources/Python.app/Contents/MacOS/Python";
        scratch.program(started, "python");
        assert!(scratch.pins(&read_install(&python, &[]), started));
    }

    #[test]
    fn packages_that_a_virtual_environment_passes_over_are_left_out() {
        let scratch = Scratch::new("environment");
        let python = scratch.python("python");
        let shared = "python/lib/python3.13/site-packages/shared.py";
        let own = scratch.environment("own", &python, false);
        let install = read_install(&own, &[]);
        assert!(scratch.pins(&install, "own/pyvenv.cfg"));
        assert!(scratch.pins(&install, "python/lib/python3.13/os.py"));
        assert!(!scratch.pins(&install, shared));
        let packages = scratch.path("python/lib/python3.13/site-packages");
        assert_eq!(install.left_out, std::slice::from_ref(&packages));

        scratch.program("words", "words");
        let install = read_install(&own, &[scratch.path("words")]);
        assert_eq!(install.left_out, std::slice::from_ref(&packages));

        // One that uses them has them, and so does one whose policy names them or a folder
        // around them.
        let both = scratch.environment("both", &python, true);
        assert!(scratch.pins(&read_install(&both, &[]), shared));
        for read in [packages.join("shared.py"), scratch.path("python")] {
            let install = read_install(&own, std::slice::from_ref(&read));
            assert!(scratch.pins(&install, shared), "{read:?}");
            assert_eq!(install.left_out, [] as [PathBuf; 0]);
        }
        scratch.link("python", "python-3.13");
        for read in ["python-3.13", "python-3.13/lib/python3.13/site-packages"] {
            let install = read_install(&own, &[scratch.path(read)]);
            assert!(scratch.pins(&install, shared), "{read}");
            assert_eq!(install.left_out, [] as [PathBuf; 0]);
        }
    }

    #[test]
    fn modules_that_python_compiled_since_the_yes_are_set_aside() {
        let scratch = Scratch::new("caches");
        let python = scratch.python("python");
        let library = "python/lib/python3.13";
        let write = |cache: &str, text: &str| {
            scratch.program(&format!("{library}/{cache}"), text);
        };
        write("json/__pycache__/decoder.pyc", "decoder");
        write("__pycache__/os.pyc", "os");
        write("test/__pycache__/deeper/__pycache__/old.pyc", "old");
        let approved = read_install(&python, &[]);
        let since = || {
            let install = read_install(&python, &[]);
            install.with_approved_caches(approved.pinned())
        };
        assert_eq!(since(), approved);

        // One folder is new, one has a new file, one has a changed one and one is gone.
        write("email/__pycache__/parser.pyc", "parser");
        write("__pycache__/re.pyc", "re");
        write("json/__pycache__/decoder.pyc", "another");
        fs::remove_dir_all(scratch.path(&format!("{library}/test"))).unwrap();
        let install = since();
        assert_eq!(install.pinned(), approved.pinned());
        let set_aside = [
            "__pycache__",
            "email/__pycache__",
            "json/__pycache__",
            "test/__pycache__",
        ];
        let set_aside = set_aside.map(|cache| scratch.path(library).join(cache));
        assert_eq!(install.left_out, set_aside);

        // A module itself is what the user approved, wherever it lies.
        write("json/__pycache__.py", "a module");
        write("os.py", "changed");
        let changed = since();
        assert!(scratch.pins(&changed, &format!("{library}/json/__pycache__.py")));
        let os = scratch.path(library).join("os.py").display().to_string();
        assert_ne!(
            changed.pinned().entries()[&os],
            approved.pinned().entries()[&os]
        );
    }

    #[test]
    fn a_compiled_module_that_the_sandbox_would_still_show_is_not_set_aside() {
        let scratch = Scratch::new("shown-cache");
        let serve = scratch.program("server/__pycache__/serve.pyc", "serve");
        let linked = scratch.program("tool/run", "run");
        scratch.link("../server/__pycache__", "tool/__pycache__");
        let below = scratch.program("__pycache__/tool/run", "run");
        for program in [&serve, &linked, &below] {
            let read: Vec<PathBuf> = Path::new(program)
                .parent()
                .map(Path::to_owned)
                .into_iter()
                .collect();
            for read in [&[], read.as_slice()] {
                let approved = read_install(program, read);
                fs::write(&serve, "changed").unwrap();
                fs::write(&below, "changed").unwrap();
                let now = read_install(program, read);
                let since = now.clone().with_approved_caches(approved.pinned());
                assert_eq!(since, now, "{program} {read:?}");
                fs::write(&serve, "serve").unwrap();
                fs::write(&below, "run").unwrap();
            }
        }
    }

    #[test]
    fn more_compiled_folders_than_a_sandbox_can_hide_count_as_a_change() {
        let scratch = Scratch::new("many-caches");
        let python = scratch.python("python");
        let approved = read_install(&python, &[]);
        let compile = |number: usize| {
            let cache = format!("python/lib/python3.13/p{number}/__pycache__/a.pyc");
            scratch.program(&cache, "a");
        };
        (0..500).for_each(compile);
        let since = || read_install(&python, &[]).with_approved_caches(approved.pinned());
        assert_eq!(since().pinned(), approved.pinned());
        assert_eq!(since().left_out.len(), 500);
        compile(500);
        assert_eq!(since(), read_install(&python, &[]));
    }

    #[test]
    fn no_library_is_taken_for_a_python_without_one_or_for_another_program() {
        let scratch = Scratch::new("no-library");
        let python = scratch.program("python/bin/python3.13", "python");
        scratch.program("python/lib/python3.13/other.py", "");
        assert_eq!(read_install(&python, &[]).roots, [Path::new(&python)]);
        let ruby = scratch.program("ruby/bin/ruby", "ruby");
        scratch.program("ruby/lib/ruby/os.py", "");
        assert_eq!(read_install(&ruby, &[]).roots, [Path::new(&ruby)]);
    }

    #[test]
    fn a_library_is_found_by_every_kind_of_name_and_so_are_those_it_loads() {
        let scratch = Scratch::new("libraries");
        let absolute = scratch.path("named/lib/liba.1.dylib");
        let absolute = absolute.to_str().unwrap();
        let program = scratch.program(
            "app/bin/serve",
            compiled_with(
                2,
                &[
                    absolute,
                    "@rpath/libb.dylib",
                    "@executable_path/../lib/libc.dylib",
                    "/usr/lib/libSystem.B.dylib",
                    "/no/such/library.dylib",
                    "libwithout.dylib",
                ],
                &["@loader_path/../missing", "@loader_path/../lib"],
            ),
        );
        // It is looked for beside where the link leads.
        scratch.link("2/liba.2.dylib", "named/lib/liba.1.dylib");
        let next = compiled_with(6, &["@loader_path/libd.dylib"], &[]);
        scratch.program("named/lib/2/liba.2.dylib", next);
        // This one leaves it to the program to say which folder is meant.
        let next = compiled_with(6, &["@rpath/libe.dylib"], &["@loader_path/more"]);
        scratch.program("named/lib/2/libd.dylib", next);
        scratch.program("app/lib/libe.dylib", compiled(6));
        scratch.program("named/lib/2/more/libe.dylib", compiled(6));
        scratch.program("app/lib/libb.dylib", compiled_with(6, &[absolute], &[]));
        scratch.program("app/lib/libc.dylib", compiled(6));
        scratch.program("app/lib/libunused.dylib", compiled(6));
        scratch.program("libwithout.dylib", compiled(6));

        let install = read_install(&program, &[]);

        let expected = [
            "app/lib/libb.dylib",
            "app/lib/libc.dylib",
            "app/lib/libe.dylib",
            "named/lib/2/libd.dylib",
            "named/lib/2/more/libe.dylib",
            "named/lib/liba.1.dylib",
        ];
        assert_eq!(scratch.libraries(&install), expected);
        assert!(scratch.pins(&install, "named/lib/2/liba.2.dylib"));
        // They are told of by the folder, not one by one.
        assert_eq!(install.places(), [Path::new(&program)]);
        let folder: PathBuf = scratch.0.components().take(3).collect();
        assert_eq!(install.library_folders(), [(folder, 6)].into());
    }

    #[test]
    fn a_library_is_looked_for_in_the_folders_of_each_that_leads_to_it() {
        for names_the_folder in ["liba", "libb"] {
            let scratch = Scratch::new(&format!("two-ways-{names_the_folder}"));
            for library in ["liba", "libb"] {
                let folders: &[&str] = if library == names_the_folder {
                    &["@loader_path/more"]
                } else {
                    &[]
                };
                let loads = compiled_with(6, &["@loader_path/libnext.dylib"], folders);
                scratch.program(&format!("lib/{library}.dylib"), loads);
            }
            // It leads back to the first, as libraries that need each other do.
            let next = compiled_with(6, &["@rpath/liblast.dylib", "@loader_path/liba.dylib"], &[]);
            scratch.program("lib/libnext.dylib", next);
            scratch.program("lib/more/liblast.dylib", compiled(6));
            let loads = ["liba", "libb"].map(|name| format!("@loader_path/lib/{name}.dylib"));
            let loads = compiled_with(2, &loads.each_ref().map(String::as_str), &[]);
            let program = scratch.program("serve", loads);
            let install = read_install(&program, &[]);
            assert!(
                scratch.pins(&install, "lib/more/liblast.dylib"),
                "{names_the_folder}"
            );
        }
    }

    #[test]
    fn a_library_that_a_package_loads_is_found_and_one_inside_the_install_is_no_other() {
        let scratch = Scratch::new("package");
        let folder = scratch.path("");
        let outside = scratch.path("opt/libssl.dylib").display().to_string();
        let part = compiled_with(8, &[&outside, "@loader_path/libinside.dylib"], &[]);
        scratch.program("server/part.so", part);
        scratch.program("server/libinside.dylib", compiled(6));
        scratch.program("opt/libssl.dylib", compiled(6));
        let serve = scratch.program("serve", "serve");
        let install = read_install(&serve, &[folder.join("server")]);
        assert_eq!(scratch.libraries(&install), ["opt/libssl.dylib"]);
    }

    #[test]
    fn a_file_that_is_no_library_is_not_shown_because_a_program_names_it() {
        let scratch = Scratch::new("named");
        scratch.program("letters/secret", "made-up");
        let part = compiled_with(8, &["@loader_path/../letters/secret"], &[]);
        scratch.program("server/part.so", part);
        // Nor when OpenSSL's settings lead to it.
        scratch.program("server/lib/libcrypto.3.dylib", compiled(6));
        scratch.program("server/etc/openssl/openssl.cnf", "settings");
        scratch.link("../../../letters/secret", "server/etc/openssl/cert.pem");
        let library = "@loader_path/server/lib/libcrypto.3.dylib";
        let serve = scratch.program("serve", compiled_with(2, &[library], &[]));
        let install = read_install(&serve, &[scratch.path("server/part.so")]);
        let expected = [
            "server/etc/openssl/openssl.cnf",
            "server/lib/libcrypto.3.dylib",
        ];
        assert_eq!(scratch.libraries(&install), expected);
        assert!(!scratch.pins(&install, "letters/secret"));
    }

    #[test]
    fn the_settings_of_openssl_come_with_it() {
        let scratch = Scratch::new("openssl");
        let crypto = "Cellar/openssl@3/3.5.1/lib/libcrypto.3.dylib";
        scratch.program(crypto, compiled(6));
        scratch.link("../Cellar/openssl@3/3.5.1", "opt/openssl@3");
        scratch.program("etc/openssl@3/openssl.cnf", "settings");
        scratch.program("etc/openssl@3/private/key", "made-up");
        scratch.program("etc/certificates/cert.pem", "certificates");
        scratch.link("../certificates/cert.pem", "etc/openssl@3/cert.pem");
        let library = scratch.path("opt/openssl@3/lib/libcrypto.3.dylib");
        let library = library.to_str().unwrap();
        let node = scratch.program("node", compiled_with(2, &[library], &[]));
        let install = read_install(&node, &[]);
        let expected = [
            "etc/openssl@3/cert.pem",
            "etc/openssl@3/openssl.cnf",
            "opt/openssl@3/lib/libcrypto.3.dylib",
        ];
        assert_eq!(scratch.libraries(&install), expected);
        assert!(scratch.pins(&install, "etc/certificates/cert.pem"));

        // The Python of python.org has its own.
        scratch.program("python/lib/libcrypto.3.dylib", compiled(6));
        scratch.program("python/etc/openssl/openssl.cnf", "settings");
        let loads = compiled_with(2, &["@loader_path/lib/libcrypto.3.dylib"], &[]);
        let python = scratch.program("python/serve", loads);
        let install = read_install(&python, &[]);
        let expected = [
            "python/etc/openssl/openssl.cnf",
            "python/lib/libcrypto.3.dylib",
        ];
        assert_eq!(scratch.libraries(&install), expected);
    }
}
