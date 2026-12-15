//! Writes the session's events to standard output, as JSON lines or as the plain log.

use std::io;

use clap::ValueEnum;
use halter_core::event::Line;
use halter_core::session::Event;
use serde::Serialize;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::text_log;

/// How events are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputForm {
    /// A plain log for a person reading along.
    Text,
    /// One JSON object per event. A recorded line is the same bytes as in the record.
    Json,
}

/// A text delta as a JSON line. It has no `seq`, which tells a client it is not in the record.
#[derive(Serialize)]
struct MessageDelta<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    turn: u32,
    attempt: u32,
    text: &'a str,
}

/// Writes events one at a time, each flushed before the next is read.
pub(crate) struct Printer<W> {
    form: OutputForm,
    out: W,
}

impl<W: AsyncWrite + Unpin> Printer<W> {
    pub(crate) fn new(form: OutputForm, out: W) -> Self {
        Self { form, out }
    }

    /// Writes one event and flushes it. An error means the reader has gone or the output
    /// cannot take more, such as a closed pipe.
    pub(crate) async fn print(&mut self, event: &Event) -> io::Result<()> {
        let bytes = match (self.form, event) {
            (OutputForm::Json, Event::Recorded(line)) => json_line(line)?,
            (
                OutputForm::Json,
                Event::MessageDelta {
                    turn,
                    attempt,
                    text,
                },
            ) => {
                let delta = MessageDelta {
                    kind: "message_delta",
                    turn: *turn,
                    attempt: *attempt,
                    text,
                };
                let mut bytes = serde_json::to_vec(&delta)?;
                bytes.push(b'\n');
                bytes
            }
            (OutputForm::Text, Event::Recorded(line)) => match text_log::render(line) {
                Some(text) => text.into_bytes(),
                None => return Ok(()),
            },
            // The plain log shows a reply's text once it is whole, since a failed attempt's
            // text belongs to no reply.
            (OutputForm::Text, Event::MessageDelta { .. }) => return Ok(()),
        };
        self.out.write_all(&bytes).await?;
        self.out.flush().await
    }
}

/// A recorded line as the record holds it, newline included.
fn json_line(line: &Line) -> io::Result<Vec<u8>> {
    // The record writes each line with this same call, so the bytes match.
    let mut bytes = serde_json::to_vec(line)?;
    bytes.push(b'\n');
    Ok(bytes)
}
