//! Tells a project's test files by their paths.

/// Whether the file at `path` is taken for one of tests: `test` or `spec` stands in its path, in any
/// case.
pub(crate) fn is_test_file(path: &str) -> bool {
    let path = path.to_lowercase();
    path.contains("test") || path.contains("spec")
}
