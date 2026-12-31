//! Lets a session's commands start Apple's developer tools themselves on macOS, past the stand-ins in
//! `/usr/bin`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use halter_core::sandbox::session_sandbox::SDK_VARIABLE;

/// Where macOS has a stand-in for each of Apple's developer tools.
const STAND_INS: &str = "/usr/bin";

/// The variable with which a user chooses the developer tools for one program.
const CHOICE_VARIABLE: &str = "DEVELOPER_DIR";

/// Apple's developer tools and what the compilers build against.
///
/// A stand-in looks for the tool and starts it. It keeps what it found in the user's own temporary
/// folder, which is closed to commands, and says so on every start. A compiler started without
/// one keeps its files where `TMPDIR` says, but has to be told where the system's headers are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppleTools {
    /// The folders with the compilers and with the other tools, such as `git` and `make`.
    programs: Vec<PathBuf>,
    /// The folder with the system's headers and libraries.
    sdk: PathBuf,
}

impl AppleTools {
    /// Those the user chose, for Halter with `DEVELOPER_DIR` or for all programs with `xcode-select`,
    /// or else those in the places they are installed in.
    /// None when there are none, as on any other system.
    pub(crate) fn installed() -> Option<AppleTools> {
        // Asking `xcrun` instead would open a window on a Mac that has no developer tools.
        let chosen = std::env::var_os(CHOICE_VARIABLE).map(PathBuf::from);
        let chosen_for_all = std::fs::read_link("/var/db/xcode_select_link").ok();
        let usual = [
            "/Applications/Xcode.app/Contents/Developer",
            "/Library/Developer/CommandLineTools",
        ];
        let chosen = chosen.into_iter().chain(chosen_for_all);
        let mut folders = chosen.chain(usual.map(PathBuf::from));
        folders.find_map(|folder| AppleTools::inside(&folder))
    }

    /// Those in the developer `folder`, which is laid out as Xcode's or as that of the command line
    /// tools alone.
    fn inside(folder: &Path) -> Option<AppleTools> {
        let compilers = "Toolchains/XcodeDefault.xctoolchain/usr/bin";
        let layouts = [
            (
                vec![compilers, "usr/bin"],
                "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
            ),
            (vec!["usr/bin"], "SDKs/MacOSX.sdk"),
        ];
        let mut layouts = layouts.into_iter().map(|(programs, sdk)| AppleTools {
            programs: programs.iter().map(|inside| folder.join(inside)).collect(),
            sdk: folder.join(sdk),
        });
        layouts.find(|tools| tools.programs[0].join("clang").is_file() && tools.sdk.is_dir())
    }

    /// `environment` with these tools found right before their stand-ins, so that a compiler the
    /// user has earlier in `PATH` stays the one that is used. An `SDKROOT` of the user's stays too when
    /// it is a path. Only a stand-in understands a name, such as `macosx`.
    pub(crate) fn put_in(
        &self,
        environment: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Vec<(OsString, OsString)> {
        let mut environment: Vec<_> = environment.into_iter().collect();
        for (name, value) in &mut environment {
            if name == "PATH" {
                *value = self.before_the_stand_ins(value);
            }
        }
        environment.retain(|(name, value)| name != SDK_VARIABLE || Path::new(value).is_absolute());
        if !environment.iter().any(|(name, _)| name == SDK_VARIABLE) {
            environment.push((SDK_VARIABLE.into(), self.sdk.clone().into()));
        }
        environment
    }

    fn before_the_stand_ins(&self, path: &OsStr) -> OsString {
        let mut folders: Vec<PathBuf> = std::env::split_paths(path).collect();
        if let Some(at) = folders
            .iter()
            .position(|folder| folder == Path::new(STAND_INS))
        {
            folders.splice(at..at, self.programs.iter().cloned());
        }
        // Only a folder with a `:` in its name can't be joined, and then the stand-ins still work.
        std::env::join_paths(folders).unwrap_or_else(|_| path.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn tools() -> AppleTools {
        AppleTools {
            programs: vec!["/developer/compilers".into(), "/developer/bin".into()],
            sdk: PathBuf::from("/developer/sdk"),
        }
    }

    fn put_in(variables: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        let variables = variables.iter();
        tools().put_in(variables.map(|(name, value)| ((*name).into(), (*value).into())))
    }

    fn pairs(variables: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        let variables = variables.iter();
        variables
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    #[test]
    fn the_tools_come_right_before_their_stand_ins_and_after_what_the_user_put_first() {
        assert_eq!(
            put_in(&[("PATH", "/own/bin:/usr/bin:/bin:/usr/bin"), ("LANG", "C")]),
            pairs(&[
                (
                    "PATH",
                    "/own/bin:/developer/compilers:/developer/bin:/usr/bin:/bin:/usr/bin"
                ),
                ("LANG", "C"),
                ("SDKROOT", "/developer/sdk"),
            ])
        );
        assert_eq!(
            put_in(&[("PATH", "/own/bin"), ("SDKROOT", "/own/sdk")]),
            pairs(&[("PATH", "/own/bin"), ("SDKROOT", "/own/sdk")])
        );
        for no_path in ["", "macosx"] {
            assert_eq!(
                put_in(&[("SDKROOT", no_path)]),
                pairs(&[("SDKROOT", "/developer/sdk")])
            );
        }
    }

    #[test]
    fn a_folder_whose_name_cannot_stand_in_a_path_leaves_the_path_as_it_was() {
        let tools = AppleTools {
            programs: vec![PathBuf::from("/a:b/bin")],
            ..tools()
        };
        let path = OsStr::new("/own/bin:/usr/bin");
        assert_eq!(tools.before_the_stand_ins(path), path);
    }

    #[test]
    fn the_tools_are_found_in_either_layout_and_only_with_their_sdk() {
        let scratch = std::env::temp_dir().join(format!("halter-tools-{}", std::process::id()));
        let _ = fs::remove_dir_all(&scratch);
        let compilers = "Toolchains/XcodeDefault.xctoolchain/usr/bin";
        let xcode_sdk = "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk";
        for (folder, programs, sdk) in [
            ("xcode", vec![compilers, "usr/bin"], xcode_sdk),
            ("command-line", vec!["usr/bin"], "SDKs/MacOSX.sdk"),
        ] {
            let folder = scratch.join(folder);
            let programs: Vec<PathBuf> = programs.iter().map(|part| folder.join(part)).collect();
            let sdk = folder.join(sdk);
            let clang = programs[0].join("clang");
            fs::create_dir_all(&programs[0]).unwrap();
            fs::write(&clang, "").unwrap();
            assert_eq!(AppleTools::inside(&folder), None);
            fs::create_dir_all(&sdk).unwrap();
            assert_eq!(
                AppleTools::inside(&folder),
                Some(AppleTools { programs, sdk })
            );
            fs::remove_file(clang).unwrap();
            assert_eq!(AppleTools::inside(&folder), None);
        }
        fs::remove_dir_all(&scratch).unwrap();
    }
}
