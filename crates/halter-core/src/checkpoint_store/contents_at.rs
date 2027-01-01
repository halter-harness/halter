//! Finds what snapshots hold at some paths.

use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoint_store::stored_tree::StoredTree;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// The ids of what one snapshot holds at each of some paths, none where it holds no file.
pub(crate) type ContentsAtPaths = Vec<Option<String>>;

/// What each of `snapshots` holds at each of `paths`, or none for one that the store no longer has.
pub(crate) fn contents_at(
    git: &StoreGit,
    snapshots: &[String],
    paths: &[WorkspacePath],
) -> Result<Vec<Option<ContentsAtPaths>>, CheckpointFailure> {
    let mut reader = ObjectReader::start(git)?;
    let mut held = Vec::new();
    for snapshot in snapshots {
        let Some(snapshot) = reader.read_snapshot(snapshot)? else {
            held.push(None);
            continue;
        };
        let mut tree = StoredTree::new(&mut reader, &snapshot.tree);
        let at_paths = paths.iter().map(|path| tree.contents_at(path));
        held.push(Some(at_paths.collect::<Result<_, _>>()?));
    }
    Ok(held)
}
