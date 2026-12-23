//! The user's earlier sessions, as the editor lists them.

use std::path::PathBuf;

use agent_client_protocol::v1::schema::{ListSessionsResponse, SessionInfo};
use halter_core::attached_files::own_words;
use halter_core::unseen_characters::with_unseen_written_out;
use jiff::Timestamp;

/// The most characters of a session's title. An editor cuts it further to the room it has.
const MOST_TITLE_CHARS: usize = 100;

/// A session the editor can open again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierSession {
    /// The session's id.
    pub id: String,
    /// The folder it works in, by an absolute path.
    pub workspace: PathBuf,
    /// Its latest prompt, with what was attached.
    pub prompt: String,
    /// When something last happened in it.
    pub last_used: Timestamp,
}

/// All of `sessions` in one page, in the order they came.
pub(crate) fn listed(sessions: Vec<EarlierSession>) -> ListSessionsResponse {
    let listed = sessions.into_iter().map(|session| {
        SessionInfo::new(session.id, session.workspace)
            .title(title(&session.prompt))
            .updated_at(session.last_used.to_string())
    });
    ListSessionsResponse::new(listed.collect::<Vec<_>>())
}

/// The first line of the user's own words in `prompt`, cut to fit a list. None when they wrote
/// nothing, as in a prompt that only attaches a file.
fn title(prompt: &str) -> Option<String> {
    let line = own_words(prompt).trim().lines().next()?;
    let line = with_unseen_written_out(line);
    let mut characters = line.chars();
    let mut title: String = characters.by_ref().take(MOST_TITLE_CHARS).collect();
    if characters.next().is_some() {
        title.push('…');
    }
    Some(title)
}

#[cfg(test)]
mod tests {
    use halter_core::attached_files::{Attached, with_attached};

    use super::title;

    #[test]
    fn a_title_is_the_first_line_of_the_users_own_words() {
        let file = Attached {
            name: "notes.md".to_owned(),
            uri: "file:///work/notes.md".to_owned(),
            text: Some("made-up notes".to_owned()),
        };
        let with_a_file = with_attached(
            "\n  fix the uploader\nand test it",
            std::slice::from_ref(&file),
        );
        assert_eq!(title(&with_a_file).as_deref(), Some("fix the uploader"));
        assert_eq!(title(&with_attached("", &[file])), None);
    }

    #[test]
    fn a_title_is_cut_and_shows_what_cannot_be_seen() {
        assert_eq!(title(&"é".repeat(100)), Some("é".repeat(100)));
        assert_eq!(
            title(&"é".repeat(101)),
            Some(format!("{}…", "é".repeat(100)))
        );
        let hidden = title("fix\u{202e}this").unwrap();
        assert!(!hidden.contains('\u{202e}'), "{hidden}");
    }
}
