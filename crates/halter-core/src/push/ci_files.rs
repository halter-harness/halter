//! Knows the files of a project that a CI server goes by.

/// The folders whose every file counts.
pub(crate) const CI_FOLDERS: [&str; 7] = [
    ".github/workflows",
    ".github/actions",
    ".circleci",
    ".buildkite",
    ".semaphore",
    ".woodpecker",
    ".gitlab/ci",
];

/// The files that count.
pub(crate) const CI_FILES: [&str; 20] = [
    ".travis.yml",
    ".appveyor.yml",
    "appveyor.yml",
    "azure-pipelines.yml",
    ".cirrus.yml",
    ".drone.yml",
    ".woodpecker.yml",
    ".gitlab-ci.yml",
    "bitbucket-pipelines.yml",
    "cloudbuild.yaml",
    "Jenkinsfile",
    ".travis.yaml",
    ".cirrus.star",
    ".drone.yaml",
    ".drone.star",
    ".woodpecker.yaml",
    "azure-pipelines.yaml",
    "buildkite.yml",
    "cloudbuild.yml",
    "cloudbuild.json",
];

/// Whether a CI server can go by the file at `path`, from the top of the project on.
pub(crate) fn is_ci_file(path: &str) -> bool {
    CI_FILES.contains(&path)
        || CI_FOLDERS.iter().any(|folder| {
            let rest = path.strip_prefix(folder);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
}

/// Whether the folder at `path` can hold such a file somewhere below it.
pub(crate) fn may_hold_ci_files(path: &str) -> bool {
    is_ci_file(path)
        || CI_FOLDERS.iter().any(|folder| {
            let rest = folder.strip_prefix(path);
            rest.is_some_and(|rest| rest.starts_with('/'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ci_file_is_one_by_its_whole_path() {
        for (path, is_one) in [
            (".github/workflows/test.yml", true),
            (".github/actions/build/action.yml", true),
            (".circleci/config.yml", true),
            ("Jenkinsfile", true),
            (".semaphore/semaphore.yml", true),
            (".woodpecker/build.yaml", true),
            ("cloudbuild.yml", true),
            // One that is a link or a file where the folder should be.
            (".github/workflows", true),
            (".github/workflows-old/test.yml", false),
            (".github/CODEOWNERS", false),
            ("docs/Jenkinsfile", false),
        ] {
            assert_eq!(is_ci_file(path), is_one, "{path}");
        }
        for (folder, may) in [
            (".github", true),
            (".github/workflows", true),
            (".github/actions/build", true),
            (".git", false),
            (".github/docs", false),
            ("src", false),
        ] {
            assert_eq!(may_hold_ci_files(folder), may, "{folder}");
        }
    }
}
