//! The path of a file inside a workspace, as the bytes the disk holds.

use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::raw_text;

/// A path below a workspace's top folder, with `/` between its parts.
///
/// It never leaves the workspace by its spelling: it is not empty, has no leading `/`, and no
/// part is empty, `.` or `..`. A link on the way can still lead out. The bytes need not be
/// UTF-8, so it is shown and written as escaped text, which reads back the same.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkspacePath(Vec<u8>);

impl WorkspacePath {
    /// The path `bytes` spell, or none when they do not name something below the workspace.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Option<WorkspacePath> {
        let bytes = bytes.into();
        let sound = bytes
            .split(|&byte| byte == b'/')
            .all(|part| !matches!(part, b"" | b"." | b"..") && !part.contains(&0));
        sound.then_some(WorkspacePath(bytes))
    }

    /// The path in `workspace` of what is at the absolute path `place`. None for the workspace
    /// itself and for what lies elsewhere.
    pub(crate) fn of(place: &Path, workspace: &Path) -> Option<WorkspacePath> {
        let below = place.strip_prefix(workspace).ok()?;
        WorkspacePath::new(below.as_os_str().as_bytes())
    }

    /// The path's bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The path relative to the workspace.
    pub fn as_path(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.0))
    }

    /// The path's parts, from the workspace down.
    pub(crate) fn parts(&self) -> impl Iterator<Item = &OsStr> {
        self.0.split(|&byte| byte == b'/').map(OsStr::from_bytes)
    }

    /// The path's last part.
    pub(crate) fn name(&self) -> &OsStr {
        self.parts().last().unwrap_or_default()
    }

    /// The folder the path lies in, or none when that is the workspace itself.
    pub fn folder(&self) -> Option<WorkspacePath> {
        let end = self.0.iter().rposition(|&byte| byte == b'/')?;
        Some(WorkspacePath(self.0[..end].to_vec()))
    }

    /// Whether this is `folder` or lies in it.
    pub fn is_in(&self, folder: &WorkspacePath) -> bool {
        self.0
            .strip_prefix(folder.0.as_slice())
            .is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
    }

    /// The path of `part` in `folder`, which is none for the workspace itself.
    pub(crate) fn below(folder: Option<&WorkspacePath>, part: &OsStr) -> WorkspacePath {
        match folder {
            Some(folder) => folder.join(part),
            None => WorkspacePath(part.as_bytes().to_vec()),
        }
    }

    /// The path of `name` in this folder.
    pub(crate) fn join(&self, name: &OsStr) -> WorkspacePath {
        WorkspacePath([&self.0, &b"/"[..], name.as_bytes()].concat())
    }
}

impl fmt::Display for WorkspacePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&raw_text::escape(&self.0))
    }
}

impl Serialize for WorkspacePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        raw_text::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for WorkspacePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<WorkspacePath, D::Error> {
        let bytes = raw_text::deserialize(deserializer)?;
        WorkspacePath::new(bytes)
            .ok_or_else(|| serde::de::Error::custom("the path does not lie below the workspace"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> WorkspacePath {
        WorkspacePath::new(text).unwrap()
    }

    #[test]
    fn a_path_that_could_leave_the_workspace_is_refused() {
        for text in [
            "", "/etc", "a//b", "a/", "..", "../a", "a/../b", ".", "./a", "a/.", "a\0b",
        ] {
            assert_eq!(WorkspacePath::new(text), None, "{text:?}");
            let json = serde_json::to_string(text).unwrap();
            assert!(
                serde_json::from_str::<WorkspacePath>(&json).is_err(),
                "{text:?}"
            );
        }
        for text in ["a", "a/b", "..a/b..", ".env", "a b/.c"] {
            assert_eq!(path(text).as_bytes(), text.as_bytes());
        }
    }

    #[test]
    fn a_name_that_is_not_text_reads_back_from_json() {
        let odd = WorkspacePath::new(b"src/\xff\n.txt".to_vec()).unwrap();
        let json = serde_json::to_string(&odd).unwrap();
        assert_eq!(json, r#""src/\\xff\\x0a.txt""#);
        assert_eq!(serde_json::from_str::<WorkspacePath>(&json).unwrap(), odd);
        assert_eq!(odd.to_string(), r"src/\xff\x0a.txt");
    }

    #[test]
    fn folders_are_found_by_whole_parts() {
        assert_eq!(path("a/b/c").folder(), Some(path("a/b")));
        assert_eq!(path("a").folder(), None);
        assert_eq!(path("a/b/c").name(), "c");
        assert!(path("a/b/c").is_in(&path("a/b")));
        assert!(path("a/b").is_in(&path("a/b")));
        assert!(!path("a/bc").is_in(&path("a/b")));
        assert!(!path("a").is_in(&path("a/b")));
        assert_eq!(path("a/b").join("c".as_ref()), path("a/b/c"));
    }
}
