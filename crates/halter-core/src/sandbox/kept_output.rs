//! Reads what a program writes for as long as it runs, since a full pipe would stop it, and keeps
//! a part of it.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::grant::Mask;
use crate::tool::kept_ends::output_text;

/// How long the output is still read once the program has ended.
const LAST_READ: Duration = Duration::from_millis(250);

/// One output of a running program. Dropping it stops the reading.
pub(crate) struct KeptOutput {
    kept: Arc<Mutex<Kept>>,
    reading: JoinHandle<()>,
}

/// What was read so far.
#[derive(Debug, Default)]
struct Kept {
    bytes: Vec<u8>,
    left_out: u64,
}

/// The part of an output that was kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputPart {
    /// Its text, without the space around it.
    pub(crate) text: String,
    /// How many bytes of the output are not in it.
    pub(crate) left_out: u64,
}

impl KeptOutput {
    /// Keeps the first `most` bytes of `output`.
    pub(crate) fn start_of(
        output: impl AsyncRead + Send + Unpin + 'static,
        most: usize,
        mask: Mask,
    ) -> KeptOutput {
        KeptOutput::reading(output, mask, move |kept| kept.truncate(most))
    }

    /// Keeps the last `most` bytes of `output`.
    pub(crate) fn end_of(
        output: impl AsyncRead + Send + Unpin + 'static,
        most: usize,
        mask: Mask,
    ) -> KeptOutput {
        KeptOutput::reading(output, mask, move |kept| {
            kept.drain(..kept.len().saturating_sub(most));
        })
    }

    /// Reads `output` to its end. After each part `shorten` drops what is not to be kept. A
    /// credential is hidden by then, since one cut in two would no longer be found.
    fn reading(
        mut output: impl AsyncRead + Send + Unpin + 'static,
        mut mask: Mask,
        shorten: impl Fn(&mut Vec<u8>) + Send + 'static,
    ) -> KeptOutput {
        let kept = Arc::new(Mutex::new(Kept::default()));
        let keep = Arc::clone(&kept);
        let add = move |more: &[u8]| {
            let mut kept = keep.lock().unwrap_or_else(PoisonError::into_inner);
            kept.bytes.extend_from_slice(more);
            let all = kept.bytes.len();
            shorten(&mut kept.bytes);
            kept.left_out += (all - kept.bytes.len()) as u64;
        };
        let reading = tokio::spawn(async move {
            let mut part = [0_u8; 4096];
            // A failed read ends the output as its close does.
            while let Ok(read @ 1..) = output.read(&mut part).await {
                add(&mask.push(&part[..read]));
            }
            add(&mask.end());
        });
        KeptOutput { kept, reading }
    }

    /// What was kept, once the output has closed. A process that got away with a copy of the
    /// pipe holds this up only a moment. It gives the same when it is asked again.
    pub(crate) async fn end(&mut self, clock: &impl Clock) -> OutputPart {
        if !self.reading.is_finished() {
            tokio::select! {
                _ = &mut self.reading => {}
                () = clock.sleep(LAST_READ) => {}
            }
        }
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let whole = match str::from_utf8(&kept.bytes) {
            // The limit fell inside the last character.
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Ok(_) | Err(_) => kept.bytes.len(),
        };
        let (text, cut) = kept.bytes.split_at(whole);
        OutputPart {
            text: output_text(text).trim().to_owned(),
            left_out: kept.left_out + cut.len() as u64,
        }
    }
}

impl Drop for KeptOutput {
    fn drop(&mut self) {
        self.reading.abort();
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncWriteExt, duplex};

    use super::*;
    use crate::clock::ManualClock;

    #[tokio::test]
    async fn only_a_character_that_the_limit_cut_is_left_out_and_not_what_follows_a_broken_byte() {
        for (written, most, text, left_out) in [
            ("caf\u{e9}".as_bytes(), 4, "caf", 2),
            (b"caf\xe9 is open".as_slice(), 64, "caf\u{fffd} is open", 0),
        ] {
            let mut kept = KeptOutput::start_of(written, most, Mask::default());
            let part = kept
                .end(&ManualClock::new(jiff::Timestamp::UNIX_EPOCH))
                .await;
            let text = text.to_owned();
            assert_eq!(part, OutputPart { text, left_out });
        }
    }

    #[tokio::test]
    async fn an_output_that_is_dropped_is_read_no_further() {
        let (mut program, output) = duplex(1);
        let kept = KeptOutput::end_of(output, 64, Mask::default());
        drop(kept);
        tokio::task::yield_now().await;
        assert!(program.write_all(b"more").await.is_err());
    }
}
