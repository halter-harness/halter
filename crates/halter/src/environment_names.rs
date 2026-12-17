//! The names of the variables in Halter's environment, which the record lists.

/// The names of the variables in this process's environment. A name that is not UTF-8 is
/// written with replacement characters, since the record only lists it.
pub(crate) fn environment_names() -> Vec<String> {
    std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect()
}
