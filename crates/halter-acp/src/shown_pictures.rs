//! The pictures that go to the editor with what a session did, read from the session's folder.

use std::path::{Path, PathBuf};

use agent_client_protocol::v1::schema::{
    ContentBlock, ContentChunk, ImageContent, SessionUpdate, ToolCallContent,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use halter_core::file_reader::request::PictureFormat;
use halter_core::picture::SavedPicture;

/// What stands for a picture whose saved copy was deleted or changed.
const COPY_IS_GONE: &str = "[The saved copy of this picture is gone.]";

/// `update` with `pictures` behind what it holds, as one update or as several in a row. Their copies
/// are in the session in `folder`. A line stands for each one that can't be read.
pub(crate) async fn with_pictures(
    update: SessionUpdate,
    pictures: Vec<SavedPicture>,
    folder: &Path,
) -> Vec<SessionUpdate> {
    let blocks = read_all(pictures, folder.to_path_buf()).await;
    match update {
        SessionUpdate::ToolCallUpdate(mut update) => {
            let shown = update.fields.content.get_or_insert_default();
            shown.extend(blocks.into_iter().map(ToolCallContent::from));
            vec![SessionUpdate::ToolCallUpdate(update)]
        }
        SessionUpdate::UserMessageChunk(words) => {
            let id = words.message_id.clone();
            let pictures = blocks.into_iter().map(|block| {
                let chunk = ContentChunk::new(block).message_id(id.clone());
                SessionUpdate::UserMessageChunk(chunk)
            });
            [SessionUpdate::UserMessageChunk(words)]
                .into_iter()
                .chain(pictures)
                .collect()
        }
        other => vec![other],
    }
}

async fn read_all(pictures: Vec<SavedPicture>, folder: PathBuf) -> Vec<ContentBlock> {
    let count = pictures.len();
    let read = move || pictures.iter().map(|saved| block(saved, &folder)).collect();
    // It fails only when the program ends, and then nobody is shown anything.
    tokio::task::spawn_blocking(read)
        .await
        .unwrap_or_else(|_| vec![COPY_IS_GONE.into(); count])
}

fn block(saved: &SavedPicture, folder: &Path) -> ContentBlock {
    let Some(bytes) = saved.read(folder) else {
        return COPY_IS_GONE.into();
    };
    let kind = match saved.format {
        PictureFormat::Png => "image/png",
        PictureFormat::Jpeg => "image/jpeg",
        PictureFormat::Gif => "image/gif",
        PictureFormat::WebP => "image/webp",
    };
    ContentBlock::Image(ImageContent::new(STANDARD.encode(bytes), kind))
}
