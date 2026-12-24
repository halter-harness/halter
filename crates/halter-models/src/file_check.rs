//! Holds the files of a model to the checksums they had when Halter read them.

use halter_core::model_list::LocalFile;

use crate::model_download::checksum;

/// Checks that each of `files` still is what it was, and gives them as they are now, or says why
/// the model can't be used.
///
/// A file with the size and the date it had is taken for the same. One with another date is read to
/// its end, which takes a while for a large one. Dropping the future stops the work.
pub(crate) async fn still_the_same(files: &[LocalFile]) -> Result<Vec<LocalFile>, String> {
    let mut checked = Vec::new();
    for file in files {
        checked.push(same_file(file).await?);
    }
    Ok(checked)
}

async fn same_file(file: &LocalFile) -> Result<LocalFile, String> {
    let path = &file.path;
    let cannot_read = |error| format!("cannot read {}: {error}", path.display());
    let now = LocalFile::at(path.clone(), file.sha256.clone()).map_err(cannot_read)?;
    let is_same = now.bytes == file.bytes
        && (now.changed == file.changed
            || checksum(path).await.map_err(cannot_read)? == file.sha256);
    if is_same {
        Ok(now)
    } else {
        Err(format!(
            "{} has changed since Halter checked it",
            path.display()
        ))
    }
}
