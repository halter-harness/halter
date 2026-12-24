//! Works out how much memory a model needs for the conversation, from the facts in its header.

use super::Facts;
use super::header_bytes::Fact;

/// The most layers that llama.cpp gives a model.
const MOST_LAYERS: u64 = 512;

/// The size of one number of what a model remembers of a token.
const BYTES_PER_NUMBER: u64 = 2;

/// How many tokens a layer with a sliding window holds beyond that window: those that are read at
/// once.
const READ_AT_ONCE: u64 = 512;

/// The kinds of model whose header names no pattern, and in which only the last of so many layers
/// sees the whole conversation. llama.cpp holds the same numbers.
const SLIDING: [(&str, u64); 8] = [
    ("cohere2", 4),
    ("exaone4", 4),
    ("gemma2", 2),
    ("gemma3", 6),
    ("gemma3n", 5),
    ("gpt-oss", 2),
    ("muse-glimmer", 4),
    ("olmo2", 4),
];

/// The same for kinds of model whose other layers keep a summary of one size.
const SUMMARIZING: [(&str, u64); 4] = [
    ("qwen35", 4),
    ("qwen35moe", 4),
    ("qwen3next", 4),
    ("qwen4exp", 4),
];

/// The memory that a model needs for a conversation.
///
/// It is an estimate. A kind of model that saves memory in a way of its own needs less, and one that
/// goes through its layers several times needs more. It is nothing for a header that doesn't tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConversationMemory {
    /// How many bytes each token takes.
    pub(crate) bytes_per_token: u64,
    /// The layers that keep only the last tokens, as those tokens and the bytes each one takes.
    pub(crate) sliding: Option<(u64, u64)>,
}

impl ConversationMemory {
    /// How many bytes a context window of `window_tokens` takes.
    pub fn bytes(&self, window_tokens: u64) -> u64 {
        let (kept, each) = self.sliding.unwrap_or((0, 0));
        let whole = self.bytes_per_token.saturating_mul(window_tokens);
        whole.saturating_add(each.saturating_mul(kept.min(window_tokens)))
    }

    /// Reads it from `facts` of a model of the kind `architecture`.
    pub(super) fn of(facts: &Facts<'_>, architecture: &str) -> ConversationMemory {
        let layers = Layers {
            facts,
            architecture,
        };
        let sliding_window = layers
            .number("attention.sliding_window")
            .filter(|it| *it > 0);
        let mut memory = ConversationMemory::default();
        let mut sliding: u64 = 0;
        let shared = layers.number("attention.shared_kv_layers").unwrap_or(0);
        let count = layers.number("block_count").unwrap_or(0);
        for layer in 0..count.min(MOST_LAYERS).saturating_sub(shared) {
            if layers.keeps_a_summary(layer) {
                continue;
            }
            let slides = sliding_window.is_some() && layers.slides(layer);
            let bytes = layers.bytes_per_token(layer, slides).unwrap_or(0);
            let sum = if slides {
                &mut sliding
            } else {
                &mut memory.bytes_per_token
            };
            *sum = sum.saturating_add(bytes);
        }
        memory.sliding = sliding_window
            .filter(|_| sliding > 0)
            .map(|window| (window.saturating_add(READ_AT_ONCE), sliding));
        memory
    }
}

/// The facts about the layers of a model.
struct Layers<'a> {
    facts: &'a Facts<'a>,
    architecture: &'a str,
}

impl Layers<'_> {
    fn fact(&self, name: &str) -> Option<&Fact<'_>> {
        let key = format!("{}.{name}", self.architecture);
        self.facts.0.get(key.as_str())
    }

    fn number(&self, name: &str) -> Option<u64> {
        self.number_of(name, 0)
    }

    /// The number that `name` gives for `layer`, where it has one for all layers or one for each.
    fn number_of(&self, name: &str, layer: u64) -> Option<u64> {
        match self.fact(name)? {
            Fact::Number(number) => Some(*number),
            Fact::List(list) => list.number_at(layer),
            Fact::Text(_) | Fact::Other => None,
        }
    }

    /// Whether the list `name` marks `layer`. One number there says instead that all but the last of
    /// so many layers are, and `usual` has that number for a header without either.
    fn marks(&self, name: &str, usual: &[(&str, u64)], layer: u64) -> bool {
        let period = match self.fact(name) {
            Some(Fact::List(list)) => return list.number_at(layer).is_some_and(|mark| mark != 0),
            Some(Fact::Number(period)) => Some(*period),
            Some(Fact::Text(_) | Fact::Other) | None => {
                let mut usual = usual.iter();
                let found = usual.find(|(architecture, _)| *architecture == self.architecture);
                found.map(|(_, period)| *period)
            }
        };
        period.is_some_and(|period| period == 0 || layer % period != period - 1)
    }

    fn slides(&self, layer: u64) -> bool {
        self.marks("attention.sliding_window_pattern", &SLIDING, layer)
    }

    fn keeps_a_summary(&self, layer: u64) -> bool {
        if self.fact("attention.recurrent_layers").is_some() {
            return self.marks("attention.recurrent_layers", &[], layer);
        }
        self.marks("full_attention_interval", &SUMMARIZING, layer)
    }

    /// What one token takes in `layer`, or none when the header doesn't tell.
    fn bytes_per_token(&self, layer: u64, slides: bool) -> Option<u64> {
        let heads = self.number_of("attention.head_count", layer)?;
        let kept = self
            .number_of("attention.head_count_kv", layer)
            .unwrap_or(heads);
        let length = |name: &str| {
            let of_sliding = || self.number(&format!("{name}_swa")).filter(|_| slides);
            let usual = || self.number("embedding_length")?.checked_div(heads);
            of_sliding().or_else(|| self.number(name)).or_else(usual)
        };
        let key = length("attention.key_length")?;
        let numbers = key.checked_add(length("attention.value_length")?)?;
        numbers.checked_mul(kept)?.checked_mul(BYTES_PER_NUMBER)
    }
}
