//! The rule for old pictures: when some are cleared from the requests, which, and how many may be new
//! in one step.
//!
//! It is worked out from the record alone and keeps no state, so a resumed session decides the same as
//! the process that stopped.

use std::collections::HashMap;

use crate::active_path::active_path;
use crate::changed_profile::{leaves_pictures_out_now, profile_now};
use crate::compacted_view::Covered;
use crate::event::{Entry, Line};
use crate::message_file::sent_as_pictures;
use crate::model::Provider;
use crate::picture::SavedPicture;

/// How many pictures there may be, and how many bytes they may have together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureLimits {
    pub(crate) pictures: usize,
    pub(crate) bytes: u64,
}

const MEGABYTE: u64 = 1024 * 1024;

/// The most that one message of the user, or the results of one reply, may bring. The model hasn't
/// seen these pictures yet, so none of them can be cleared to make room.
pub(crate) const IN_ONE_STEP: PictureLimits = PictureLimits {
    pictures: 20,
    bytes: 10 * MEGABYTE,
};

/// The most that a conversation with Claude keeps. It is more than elsewhere because a clear also
/// costs the thinking that came after the first cleared picture. A model with a window of 200K tokens
/// takes 100 pictures.
const WITH_CLAUDE: PictureLimits = PictureLimits {
    pictures: 60,
    bytes: 30 * MEGABYTE,
};

impl PictureLimits {
    fn of_the_conversation(provider: Provider) -> PictureLimits {
        match provider {
            Provider::Anthropic => WITH_CLAUDE,
            Provider::OpenaiCompatible | Provider::OpenaiResponses | Provider::Local => IN_ONE_STEP,
        }
    }

    pub(crate) fn hold(self, held: Held) -> bool {
        held.pictures <= self.pictures && held.bytes <= self.bytes
    }

    fn halved(self) -> PictureLimits {
        PictureLimits {
            pictures: self.pictures / 2,
            bytes: self.bytes / 2,
        }
    }
}

/// How many pictures there are, and how many bytes they have together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) pictures: usize,
    pub(crate) bytes: u64,
}

impl Held {
    /// These and one more, of this many `bytes`.
    pub(crate) fn and_one_of(self, bytes: u64) -> Held {
        Held {
            pictures: self.pictures.saturating_add(1),
            bytes: self.bytes.saturating_add(bytes),
        }
    }

    fn and(self, more: Held) -> Held {
        Held {
            pictures: self.pictures.saturating_add(more.pictures),
            bytes: self.bytes.saturating_add(more.bytes),
        }
    }

    fn less(self, fewer: Held) -> Held {
        Held {
            pictures: self.pictures.saturating_sub(fewer.pictures),
            bytes: self.bytes.saturating_sub(fewer.bytes),
        }
    }
}

/// Old pictures to clear, as a `pictures_cleared` line records them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureBatch {
    /// The `seq` of the newest line whose pictures are cleared.
    pub(crate) through_seq: u64,
    /// How many pictures the batch clears.
    pub(crate) pictures: u32,
}

/// The pictures to clear before the next turn, if that is due.
///
/// It is due once the next request would hold more than the provider's limits. The oldest pictures
/// then go at once, until at most half of the limits is left, so the prompt cache is missed once and
/// not on every turn. All pictures of one line go together. One that the model has not seen stays,
/// unless its prompt has ended: a prompt that failed and is sent again would else make the request
/// larger each time. None goes while the model in force reads none, since they are left out already.
pub(crate) fn pictures_to_clear(lines: &[Line]) -> Option<PictureBatch> {
    if leaves_pictures_out_now(lines) {
        return None;
    }
    let provider = profile_now(lines)?.model.provider;
    let limits = PictureLimits::of_the_conversation(provider);
    let path = active_path(lines);
    let held = held_by_line(&path, provider);
    let mut left = held
        .iter()
        .fold(Held::default(), |sum, (_, held)| sum.and(*held));
    if limits.hold(left) {
        return None;
    }
    let last_prompt = path
        .iter()
        .rfind(|line| matches!(line.entry, Entry::PromptStarted { .. }))
        .map_or(0, |line| line.seq);
    let old_before = seen_before(&path).max(last_prompt);
    let mut batch = None;
    let mut pictures = 0_usize;
    for (seq, held) in held.iter().take_while(|(seq, _)| *seq < old_before) {
        if limits.halved().hold(left) {
            break;
        }
        left = left.less(*held);
        pictures += held.pictures;
        batch = Some(PictureBatch {
            through_seq: *seq,
            pictures: u32::try_from(pictures).unwrap_or(u32::MAX),
        });
    }
    batch
}

/// The pictures of the next request that the model has not seen yet.
pub(crate) fn not_seen_yet(lines: &[Line]) -> Held {
    let path = active_path(lines);
    let seen_before = seen_before(&path);
    path.iter()
        .filter(|line| line.seq >= seen_before)
        .fold(Held::default(), |sum, line| {
            sum.and(held(pictures_on(line)))
        })
}

/// The newest line whose pictures a `pictures_cleared` line on the path clears, if any.
pub(crate) fn cleared_through(path: &[&Line]) -> Option<u64> {
    path.iter()
        .filter_map(|line| {
            let Entry::PicturesCleared { through_seq, .. } = line.entry else {
                return None;
            };
            Some(through_seq)
        })
        .max()
}

/// The pictures whose files are gone, so that a request says so in their place.
#[derive(Debug)]
pub(crate) struct MissingPictures<'a> {
    /// The last line that says it of each file. A picture that came after it was saved again.
    said_by: HashMap<&'a str, u64>,
}

impl<'a> MissingPictures<'a> {
    pub(crate) fn on(path: &[&'a Line]) -> MissingPictures<'a> {
        let mut said_by = HashMap::new();
        for line in path {
            if let Entry::PicturesMissing { files } = &line.entry {
                said_by.extend(files.iter().map(|file| (file.as_str(), line.seq)));
            }
        }
        MissingPictures { said_by }
    }

    /// Whether `picture`, which came with `line`, is one of them.
    pub(crate) fn has(&self, line: &Line, picture: &SavedPicture) -> bool {
        let said_by = self.said_by.get(picture.file.as_str());
        said_by.is_some_and(|by| *by >= line.seq)
    }
}

/// What each line with a picture in the next request holds, in the order of the lines.
fn held_by_line(path: &[&Line], provider: Provider) -> Vec<(u64, Held)> {
    let cleared = cleared_through(path);
    // Claude's server clears an old result itself, so its picture still goes out with each request.
    let cleared_results = match provider {
        Provider::Anthropic => None,
        Provider::OpenaiCompatible | Provider::OpenaiResponses | Provider::Local => {
            results_cleared_through(path)
        }
    };
    let missing = MissingPictures::on(path);
    let covered = Covered::on(path);
    path.iter()
        .filter(|line| !covered.covers(line.seq))
        .filter(|line| cleared.is_none_or(|through| line.seq > through))
        .filter(|line| {
            !matches!(line.entry, Entry::ToolCallFinished { .. })
                || cleared_results.is_none_or(|through| line.seq > through)
        })
        .map(|line| {
            let there = pictures_on(line).into_iter();
            let there = there.filter(|picture| !missing.has(line, picture));
            (line.seq, held(there))
        })
        .filter(|(_, held)| held.pictures > 0)
        .collect()
}

/// The newest result line that a `context_cleared` line on the path clears, if any.
pub(crate) fn results_cleared_through(path: &[&Line]) -> Option<u64> {
    path.iter()
        .filter_map(|line| {
            let Entry::ContextCleared { through_seq, .. } = line.entry else {
                return None;
            };
            Some(through_seq)
        })
        .max()
}

/// The `seq` of the line before which the model has seen everything: the start of the last turn that
/// got a reply. What came while that reply was made was not in its request.
fn seen_before(path: &[&Line]) -> u64 {
    let mut before_replies = path
        .iter()
        .rev()
        .skip_while(|line| !matches!(line.entry, Entry::AssistantMessage { .. }));
    before_replies
        .find(|line| matches!(line.entry, Entry::TurnStarted { .. }))
        .map_or(0, |line| line.seq)
}

/// The pictures that a line brings into the conversation.
pub(crate) fn pictures_on(line: &Line) -> Vec<&SavedPicture> {
    match &line.entry {
        Entry::ToolCallFinished { pictures, .. } => pictures.iter().collect(),
        Entry::PromptStarted { attached, .. } | Entry::UserMessage { attached, .. } => {
            sent_as_pictures(attached)
                .map(|(_, picture)| picture)
                .collect()
        }
        Entry::SessionStarted(_)
        | Entry::GuardMessage { .. }
        | Entry::TurnStarted { .. }
        | Entry::AssistantMessage { .. }
        | Entry::ModelCallFailed { .. }
        | Entry::ModelCallStopped { .. }
        | Entry::ToolCallStarted { .. }
        | Entry::CheckpointFailed { .. }
        | Entry::SessionChanged(_)
        | Entry::HookFinished { .. }
        | Entry::GitChecked { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::PartTitled { .. }
        | Entry::Compacted { .. }
        | Entry::CheckStarted { .. }
        | Entry::CheckFinished { .. }
        | Entry::JobStarted { .. }
        | Entry::JobEnded { .. }
        | Entry::HelperStarted { .. }
        | Entry::HelperEnded { .. }
        | Entry::Inspected { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => Vec::new(),
    }
}

fn held<'a>(pictures: impl IntoIterator<Item = &'a SavedPicture>) -> Held {
    pictures.into_iter().fold(Held::default(), |sum, picture| {
        sum.and_one_of(picture.bytes)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const RECORD: &str = include_str!("../tests/fixtures/record.jsonl");

    /// A record with pictures, written by hand.
    struct Record {
        lines: Vec<Line>,
    }

    impl Record {
        fn with(provider: Provider) -> Record {
            let first = RECORD.lines().next().unwrap();
            let mut first: Line = serde_json::from_str(first).unwrap();
            if let Entry::SessionStarted(manifest) = &mut first.entry {
                manifest.profile.model.provider = provider;
            }
            Record { lines: vec![first] }
        }

        /// A record whose adapter leaves a cleared result's picture out.
        fn new() -> Record {
            Record::with(Provider::OpenaiCompatible)
        }

        /// Adds a line that holds these `fields`, and returns its `seq`.
        fn push(&mut self, fields: &Value) -> u64 {
            let seq = self.lines.len() as u64;
            let mut line = json!({"seq": seq, "parent": seq - 1, "ts": "2027-01-15T09:00:00Z"});
            let fields = fields.as_object().unwrap().clone();
            line.as_object_mut().unwrap().extend(fields);
            self.lines.push(serde_json::from_value(line).unwrap());
            seq
        }

        /// A result with one picture for each of these sizes in bytes.
        fn result(&mut self, sizes: &[u64]) -> u64 {
            let named = format!("{}", self.lines.len());
            self.push(&json!({
                "type": "tool_call_finished", "call_id": "call_1", "status": "completed",
                "output": "", "exit_code": null, "duration_ms": 1, "bytes_left_out": 0,
                "pictures": pictures(&named, sizes),
            }))
        }

        /// A message with one picture for each of these sizes in bytes.
        fn message(&mut self, sizes: &[u64]) -> u64 {
            let named = format!("{}", self.lines.len());
            self.push(&json!({
                "type": "user_message", "prompt": 1, "text": "look",
                "attached": attached(&named, sizes),
            }))
        }

        fn turn(&mut self) {
            self.push(&json!({"type": "turn_started", "turn": 1, "request_sha256": "a"}));
        }

        fn reply(&mut self) {
            self.push(&json!({
                "type": "assistant_message", "turn": 1, "stop": "tool_use", "blocks": [],
                "usage": null, "cost_usd": null, "model": "example-model-1",
                "provider_content": {"provider": "openai-compatible", "message": {}},
            }));
        }

        /// A turn whose request holds all that came before.
        fn seen(&mut self) {
            self.turn();
            self.reply();
        }

        fn due(&self) -> Option<(u64, u32)> {
            pictures_to_clear(&self.lines).map(|batch| (batch.through_seq, batch.pictures))
        }
    }

    /// What a message says of the pictures attached to it.
    fn attached(named: &str, sizes: &[u64]) -> Vec<Value> {
        let pictures = pictures(named, sizes).into_iter();
        pictures
            .map(|picture| {
                json!({"path": "a.png", "bytes": 9, "sha256": "a", "kind": "picture",
                       "picture": picture})
            })
            .collect()
    }

    fn pictures(named: &str, sizes: &[u64]) -> Vec<Value> {
        let sizes = sizes.iter().enumerate();
        sizes
            .map(|(at, bytes)| {
                json!({
                    "file": format!("outputs/{named}-{at}.png"), "sha256": "a", "bytes": bytes,
                    "format": "png", "size": {"width": 9, "height": 9}, "source_sha256": "a",
                })
            })
            .collect()
    }

    #[test]
    fn one_picture_too_many_clears_all_but_the_newest_ten() {
        let mut record = Record::new();
        let results: Vec<u64> = (0..20).map(|_| record.result(&[1])).collect();
        record.seen();
        assert_eq!(record.due(), None);

        record.message(&[1]);
        assert_eq!(record.due(), Some((results[10], 11)));
        record.push(&json!({
            "type": "pictures_cleared", "through_seq": results[10], "pictures": 11,
        }));
        assert_eq!(record.due(), None);

        // The next clear counts only what the first one left.
        let later: Vec<u64> = (0..10).map(|_| record.result(&[1])).collect();
        record.seen();
        assert_eq!(record.due(), None);
        record.result(&[1]);
        assert_eq!(record.due(), Some((later[0], 11)));
    }

    #[test]
    fn too_many_bytes_clear_until_half_of_them_is_left() {
        let mut record = Record::new();
        let first = record.result(&[4_194_304]);
        let second = record.message(&[2_097_152]);
        record.result(&[4_194_304]);
        record.seen();
        assert_eq!(record.due(), None);
        record.result(&[1]);
        assert_eq!(record.due(), Some((second, 2)));
        assert!(first < second);
    }

    #[test]
    fn the_pictures_of_one_line_go_together() {
        let mut record = Record::new();
        let first = record.message(&[1; 18]);
        record.result(&[1]);
        record.seen();
        record.result(&[1; 2]);
        assert_eq!(record.due(), Some((first, 18)));
    }

    #[test]
    fn what_the_model_has_not_seen_stays() {
        let mut record = Record::new();
        let seen = record.result(&[1; 2]);
        record.turn();
        // This one came while the reply was made, so it was not in the request.
        record.message(&[1; 9]);
        record.reply();
        record.result(&[1; 11]);
        assert_eq!(record.due(), Some((seen, 2)));
        let new = not_seen_yet(&record.lines);
        assert_eq!((new.pictures, new.bytes), (20, 20));

        // A call that failed showed the model nothing.
        record.turn();
        assert_eq!(record.due(), Some((seen, 2)));
        assert_eq!(not_seen_yet(&record.lines).pictures, 20);
        record.seen();
        assert_eq!(not_seen_yet(&record.lines), Held::default());
    }

    #[test]
    fn the_pictures_of_a_prompt_that_failed_make_room_for_those_of_the_next() {
        let mut record = Record::new();
        let failed = record.message(&[1; 20]);
        record.turn();
        record.push(&json!({"type": "prompt_started", "prompt": 2, "text": "again"}));
        record.message(&[1; 20]);
        assert_eq!(record.due(), Some((failed, 20)));
    }

    #[test]
    fn the_pictures_of_the_running_prompt_stay() {
        let mut record = Record::new();
        let seen = record.result(&[1; 9]);
        record.seen();
        let attached = attached("prompt", &[1; 12]);
        record.push(&json!({
            "type": "prompt_started", "prompt": 2, "text": "look", "attached": attached,
        }));
        assert_eq!(record.due(), Some((seen, 9)));
    }

    #[test]
    fn a_missing_picture_that_came_again_counts() {
        let mut record = Record::new();
        record.message(&[1; 10]);
        record.seen();
        let file = "outputs/again-0.png";
        record.push(&json!({"type": "pictures_missing", "files": [file]}));
        record.message(&[1; 10]);
        assert_eq!(record.due(), None);

        record.push(&json!({
            "type": "user_message", "prompt": 1, "text": "look",
            "attached": attached("again", &[1]),
        }));

        assert!(record.due().is_some());
    }

    #[test]
    fn a_picture_that_is_not_sent_does_not_count() {
        let mut record = Record::new();
        let first = record.result(&[1; 5]);
        record.result(&[1; 15]);
        record.seen();
        record.message(&[1; 6]);
        assert!(record.due().is_some());
        let gone = record.lines.len();
        let files: Vec<String> = (0..5).map(|at| format!("outputs/2-{at}.png")).collect();
        record.push(&json!({"type": "pictures_missing", "files": files}));
        assert!(record.due().is_some());
        // With the result cleared as well, only 16 are left.
        let cleared = json!({
            "type": "context_cleared", "through_seq": first, "results": 1, "bytes": 0,
        });
        record.push(&cleared);
        assert_eq!(record.due(), None);
        record.lines.truncate(gone);
        record.push(&cleared);
        assert!(record.due().is_some());
    }

    #[test]
    fn the_limits_are_those_of_the_model_in_force() {
        let mut record = Record::new();
        record.result(&[1; 21]);
        record.seen();
        assert!(record.due().is_some());
        let mut settings = profile_now(&record.lines).unwrap().clone();
        settings.model.provider = Provider::Anthropic;

        record.push(&json!({
            "type": "session_changed", "profile": {"sha256": "a", "settings": settings},
        }));

        assert_eq!(record.due(), None);
    }

    #[test]
    fn nothing_is_cleared_while_the_model_in_force_reads_no_pictures() {
        let mut record = Record::new();
        record.result(&[1; 21]);
        record.seen();
        let mut settings = profile_now(&record.lines).unwrap().clone();
        for (reads_pictures, is_due) in [(Some(false), false), (None, false), (Some(true), true)] {
            settings.model.reads_pictures = reads_pictures;
            record.push(&json!({
                "type": "session_changed", "profile": {"sha256": "a", "settings": settings},
            }));
            assert_eq!(record.due().is_some(), is_due, "{reads_pictures:?}");
        }
    }

    #[test]
    fn a_message_keeps_its_picture_when_the_results_before_it_are_cleared() {
        let mut record = Record::new();
        record.message(&[1; 10]);
        let result = record.result(&[1]);
        record.seen();
        record.push(&json!({
            "type": "context_cleared", "through_seq": result, "results": 1, "bytes": 0,
        }));
        record.message(&[1; 10]);
        assert_eq!(record.due(), None);
        record.message(&[1]);
        assert!(record.due().is_some());
    }

    #[test]
    fn claude_keeps_sixty_and_a_result_its_server_cleared_still_counts() {
        let mut record = Record::with(Provider::Anthropic);
        let first = record.result(&[1; 31]);
        record.result(&[1; 29]);
        record.seen();
        record.push(&json!({
            "type": "context_cleared", "through_seq": first, "results": 1, "bytes": 0,
        }));
        assert_eq!(record.due(), None);
        record.message(&[1]);
        assert_eq!(record.due(), Some((first, 31)));

        let mut record = Record::with(Provider::Anthropic);
        let first = record.result(&[15 * MEGABYTE]);
        record.result(&[15 * MEGABYTE]);
        record.seen();
        assert_eq!(record.due(), None);
        record.message(&[1]);
        // The two that are left are one byte over the half, and the newest was not seen.
        assert_eq!(record.due(), Some((first + 1, 2)));
    }

    #[test]
    fn pictures_that_a_compaction_took_are_not_counted_but_those_of_the_first_message_are() {
        let mut record = Record::new();
        record.message(&[1]);
        let results: Vec<u64> = (0..20).map(|_| record.result(&[1])).collect();
        record.seen();
        record.push(&json!({
            "type": "compacted", "because": "limit", "through_seq": results[4], "digest": "",
            "user_words": "", "shortened": [], "calls": 5, "user_messages": 1, "tokens_before": 9,
            "bytes_removed": 9,
        }));
        for _ in 0..4 {
            record.result(&[1]);
        }
        record.seen();
        assert_eq!(record.due(), None);

        record.message(&[1]);
        assert_eq!(record.due(), Some((results[14], 11)));
    }
}
