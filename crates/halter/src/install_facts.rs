//! What a page says of the files that an extension is made of.

use std::fs;

use halter_core::extension_install::ExtensionInstall;
use halter_core::pinned_files::PinnedEntry;

use crate::meter_line::grouped;
use crate::page_lines::size_words;

/// Where the files of an extension are, and how many and how large they are together.
#[derive(Debug, Clone, Default)]
pub(crate) struct InstallFacts {
    pub(crate) places: Vec<String>,
    pub(crate) files: usize,
    pub(crate) bytes: u64,
}

impl InstallFacts {
    /// The facts of `install`. Files that have gone since it was read count as empty.
    pub(crate) fn of(install: &ExtensionInstall) -> InstallFacts {
        let entries = install.pinned().entries().iter();
        let files: Vec<&String> = entries
            .filter(|(_, entry)| matches!(entry, PinnedEntry::File(_)))
            .map(|(path, _)| path)
            .collect();
        let sizes = files.iter().filter_map(|path| fs::metadata(path).ok());
        let places = install.places().into_iter();
        InstallFacts {
            places: places.map(|path| path.display().to_string()).collect(),
            files: files.len(),
            bytes: sizes.map(|metadata| metadata.len()).sum(),
        }
    }

    /// The count and the size, and each place on a line of its own.
    pub(crate) fn words(&self) -> String {
        let count = match self.files {
            1 => "1 file".to_owned(),
            files => format!("{} files", grouped(files as u64)),
        };
        let mut words = format!("{count}, {}", size_words(self.bytes));
        for place in &self.places {
            words.push('\n');
            words.push_str(place);
        }
        words
    }
}
