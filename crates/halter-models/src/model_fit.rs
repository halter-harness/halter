//! Tells whether a model fits into the memory of a machine, and with which context window.

use crate::local_servers::SMALLEST_WINDOW;
use crate::model_file::ModelFile;

/// What llama.cpp takes for itself and for the earlier prompts it keeps, in bytes.
const FOR_THE_PROGRAM: u64 = 2_000_000_000;

/// The largest table that llama.cpp reads into memory although it could be left on disk, in bytes.
const LARGEST_READ_TABLE: u64 = 4 << 30;

/// From this size on, macOS lets the graphics chip have three quarters of the memory, in bytes. On
/// a smaller Mac it is two thirds.
const LARGE_MAC: u64 = 36 << 30;

/// What a graphics card keeps for the screen, in bytes.
const FOR_THE_SCREEN: u64 = 1_000_000_000;

/// The context window that a model gets when it was made for one as long, in tokens.
const USUAL_WINDOW: u64 = 64 * 1024;

/// The same on a machine with a lot of memory.
const LARGE_WINDOW: u64 = 128 * 1024;

/// What a machine that is sold with 64 GB has at least, in bytes. Linux counts a part of it out.
const A_LOT_OF_MEMORY: u64 = 60 << 30;

/// What the models of a machine run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelChip {
    /// A graphics chip that shares the machine's memory, as in a Mac with Apple silicon.
    SharedMemory,
    /// Graphics cards with this much memory of their own together, in bytes.
    Card(u64),
    /// The processor alone, which is slow.
    Processor,
}

/// A machine that can run models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    /// Its memory in bytes, without that of a graphics card.
    pub memory_bytes: u64,
    /// What models run on.
    pub chip: ModelChip,
}

/// How well a model fits, the best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// It leaves enough memory for other programs.
    Fits,
    /// It runs, and other programs may get slow.
    Tight,
    /// It runs on the processor, in whole or in part.
    Slow,
    /// It doesn't run here.
    TooBig,
}

/// How a model would run on a machine. These are estimates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFit {
    /// How well it fits.
    pub fit: Fit,
    /// The context window it would get, in tokens.
    pub window_tokens: u64,
    /// The memory it needs with that window, in bytes.
    pub memory_bytes: u64,
}

/// How the model in `parts`, the headers of its files, runs on `machine`, or none when its context
/// window is too small for Halter or unknown.
///
/// A shorter window than the usual one is taken only where it makes the model fit better.
pub fn model_fit(parts: &[ModelFile], machine: &Machine) -> Option<ModelFit> {
    let first = parts.first()?;
    let made_for = first.window_tokens.filter(|it| *it >= SMALLEST_WINDOW)?;
    let largest = if machine.memory_bytes >= A_LOT_OF_MEMORY {
        LARGE_WINDOW
    } else {
        USUAL_WINDOW
    };
    let weights = parts.iter().map(|part| match part.left_on_disk_bytes {
        table @ ..=LARGEST_READ_TABLE => part.memory_bytes.saturating_add(table),
        _ => part.memory_bytes,
    });
    let weights = weights.fold(FOR_THE_PROGRAM, u64::saturating_add);
    [largest, USUAL_WINDOW, SMALLEST_WINDOW]
        .map(|window| {
            let window_tokens = window.min(made_for);
            let memory_bytes = weights.saturating_add(first.conversation.bytes(window_tokens));
            ModelFit {
                fit: machine.fit(memory_bytes),
                window_tokens,
                memory_bytes,
            }
        })
        .into_iter()
        // The first of those that fit as well as each other, so the longest window.
        .min_by_key(|with_window| with_window.fit)
}

impl Machine {
    /// How well a model fits whose files have `bytes` together, as far as their size tells. A part
    /// of them can stay on the disk, and the conversation needs memory too, so [`model_fit`] knows
    /// better.
    pub fn fit_of_files(&self, bytes: u64) -> Fit {
        self.fit(bytes.saturating_add(FOR_THE_PROGRAM))
    }

    /// How well a model that needs `bytes` of memory fits.
    pub fn fit(&self, bytes: u64) -> Fit {
        // Dividing first loses a few bytes and can't overflow.
        let two_thirds = self.memory_bytes / 3 * 2;
        match self.chip {
            ModelChip::SharedMemory if bytes <= two_thirds => Fit::Fits,
            ModelChip::SharedMemory
                if self.memory_bytes >= LARGE_MAC && bytes <= self.memory_bytes / 4 * 3 =>
            {
                Fit::Tight
            }
            ModelChip::SharedMemory => Fit::TooBig,
            ModelChip::Card(card) => {
                let card = card.saturating_sub(FOR_THE_SCREEN);
                if bytes <= card {
                    Fit::Fits
                } else {
                    slow_or_too_big(bytes, card.saturating_add(two_thirds))
                }
            }
            ModelChip::Processor => slow_or_too_big(bytes, two_thirds),
        }
    }
}

fn slow_or_too_big(bytes: u64, most: u64) -> Fit {
    if bytes <= most {
        Fit::Slow
    } else {
        Fit::TooBig
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_file::ConversationMemory;

    const GB: u64 = 1_000_000_000;
    const GIB: u64 = 1 << 30;

    /// A file with `gigabytes` of weights that takes 50 KB for each token of a conversation.
    fn model(gigabytes: u64) -> ModelFile {
        ModelFile {
            architecture: Some("example".to_owned()),
            window_tokens: Some(262_144),
            chat_templates: Vec::new(),
            memory_bytes: gigabytes * GB,
            left_on_disk_bytes: 90 * GB,
            conversation: ConversationMemory {
                bytes_per_token: 50_000,
                sliding: None,
            },
            part: None,
        }
    }

    fn mac(gibibytes: u64) -> Machine {
        Machine {
            memory_bytes: gibibytes * GIB,
            chip: ModelChip::SharedMemory,
        }
    }

    /// How `parts` fit, with the window in units of 1,024 tokens.
    fn fits(parts: &[ModelFile], machine: &Machine) -> (Fit, u64) {
        let found = model_fit(parts, machine).unwrap();
        (found.fit, found.window_tokens / 1024)
    }

    #[test]
    fn a_mac_gives_a_model_up_to_three_quarters_of_its_memory() {
        let mac = Machine {
            memory_bytes: 48 * GB,
            chip: ModelChip::SharedMemory,
        };
        for (bytes, fit) in [
            (32 * GB, Fit::Fits),
            (32 * GB + 1, Fit::Tight),
            (36 * GB, Fit::Tight),
            (36 * GB + 1, Fit::TooBig),
        ] {
            assert_eq!(mac.fit(bytes), fit, "{bytes}");
            assert_eq!(mac.fit_of_files(bytes - 2 * GB), fit, "{bytes}");
        }
    }

    #[test]
    fn a_model_that_a_card_cannot_hold_is_slow() {
        let mut machine = Machine {
            memory_bytes: 30 * GB,
            chip: ModelChip::Card(24 * GB),
        };
        for (bytes, fit) in [
            (23 * GB, Fit::Fits),
            (23 * GB + 1, Fit::Slow),
            (43 * GB, Fit::Slow),
            (43 * GB + 1, Fit::TooBig),
        ] {
            assert_eq!(machine.fit(bytes), fit, "{bytes}");
        }
        machine.chip = ModelChip::Processor;
        assert_eq!(machine.fit(20 * GB), Fit::Slow);
        assert_eq!(machine.fit(20 * GB + 1), Fit::TooBig);
    }

    #[test]
    fn the_memory_is_that_of_the_weights_the_conversation_and_the_program() {
        let found = model_fit(&[model(10), model(5)], &mac(48)).unwrap();
        let expected = ModelFit {
            fit: Fit::Fits,
            window_tokens: 65_536,
            memory_bytes: 17 * GB + 65_536 * 50_000,
        };
        assert_eq!(found, expected);
    }

    #[test]
    fn a_window_is_shorter_only_where_that_makes_the_model_fit_better() {
        // Two thirds of 48 GiB are 34.4 GB, and three quarters 38.7 GB.
        assert_eq!(fits(&[model(29)], &mac(48)), (Fit::Fits, 64));
        assert_eq!(fits(&[model(30)], &mac(48)), (Fit::Fits, 32));
        assert_eq!(fits(&[model(32)], &mac(48)), (Fit::Tight, 64));
        assert_eq!(fits(&[model(34)], &mac(48)), (Fit::Tight, 32));
        assert_eq!(fits(&[model(36)], &mac(48)), (Fit::TooBig, 64));
        // Two thirds of 64 GiB are 45.8 GB.
        assert_eq!(fits(&[model(37)], &mac(64)), (Fit::Fits, 128));
        assert_eq!(fits(&[model(40)], &mac(64)), (Fit::Fits, 64));
    }

    #[test]
    fn a_model_never_gets_a_window_it_was_not_made_for() {
        let mut short = model(1);
        short.window_tokens = Some(40_960);
        assert_eq!(fits(&[short.clone()], &mac(64)), (Fit::Fits, 40));
        short.window_tokens = Some(SMALLEST_WINDOW);
        assert_eq!(fits(&[short.clone()], &mac(64)), (Fit::Fits, 32));
        for too_short in [Some(SMALLEST_WINDOW - 1), None] {
            short.window_tokens = too_short;
            assert_eq!(model_fit(&[short.clone()], &mac(64)), None);
        }
        assert_eq!(model_fit(&[], &mac(64)), None);
    }

    #[test]
    fn a_small_mac_has_no_room_beyond_two_thirds() {
        assert_eq!(mac(36).fit(28 * GB), Fit::Tight);
        assert_eq!(mac(32).fit(22 * GB), Fit::Fits);
        assert_eq!(mac(32).fit(23 * GB), Fit::TooBig);
    }

    #[test]
    fn only_a_large_table_stays_on_the_disk() {
        let needs = |table| {
            let mut file = model(1);
            file.left_on_disk_bytes = table;
            model_fit(&[file], &mac(48)).unwrap().memory_bytes
        };
        let without = needs(0);
        assert_eq!(needs(4 * GIB), without + 4 * GIB);
        assert_eq!(needs(4 * GIB + 1), without);
    }
}
