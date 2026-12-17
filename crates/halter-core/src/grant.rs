//! The credentials a user grants to one session by name, and the mask that keeps their values
//! out of what the model and the record see.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;

use crate::grant_use::GrantUse;

/// The shortest value the mask replaces. A shorter one would match ordinary text.
pub const SHORTEST_MASKED: usize = 8;

/// One credential granted to a session.
#[derive(Clone)]
pub struct Grant {
    /// The variable's name, which a call lists to get it.
    pub name: String,
    /// Whether a call that lists it stops for a decision first.
    pub used: GrantUse,
    value: OsString,
}

impl Grant {
    /// Whether the mask replaces this value in output. A value under `SHORTEST_MASKED` bytes
    /// is passed on but not masked.
    pub fn is_masked(&self) -> bool {
        self.value.len() >= SHORTEST_MASKED
    }
}

// The value is a secret, so it never reaches `Debug` output.
impl fmt::Debug for Grant {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Grant")
            .field("name", &self.name)
            .field("used", &self.used)
            .finish_non_exhaustive()
    }
}

/// Why a name cannot be granted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GrantError {
    /// Halter's environment holds no variable by that name.
    #[error("--grant {0}: the variable {0} is not set")]
    NotSet(String),
    /// The value holds a line break, which the mask could miss when a command prints it.
    #[error("--grant {0}: its value holds a line break, so it cannot be masked in output")]
    LineBreak(String),
    /// The variable is the model's API key, which never reaches a command.
    #[error("--grant {0}: it holds the model's API key, which no command may get")]
    Hidden(String),
    /// Every command gets the variable already.
    #[error("--grant {0}: every command gets this variable already, so it needs no grant")]
    AlreadyPassed(String),
}

/// The credentials granted to a session, each once, in the order they were named.
#[derive(Debug, Clone, Default)]
pub struct Grants(Vec<Grant>);

impl Grants {
    /// The grants for `names`, with their values from `current`, Halter's own environment.
    /// A name in `uses` takes that use setting; any other is `Ask`. A name given twice counts
    /// once.
    ///
    /// Fails for a name that is not set, that `hidden_env` holds back, that `passed` already
    /// gives every command, or whose value holds a line break.
    pub fn new(
        names: &[String],
        current: impl IntoIterator<Item = (OsString, OsString)>,
        uses: &BTreeMap<String, GrantUse>,
        hidden_env: &[String],
        passed: &[(OsString, OsString)],
    ) -> Result<Grants, GrantError> {
        let current: BTreeMap<OsString, OsString> = current.into_iter().collect();
        let mut grants: Vec<Grant> = Vec::new();
        for name in names {
            if grants.iter().any(|grant| &grant.name == name) {
                continue;
            }
            if hidden_env.contains(name) {
                return Err(GrantError::Hidden(name.clone()));
            }
            if passed.iter().any(|(passed, _)| passed == OsStr::new(name)) {
                return Err(GrantError::AlreadyPassed(name.clone()));
            }
            let value = current
                .get(OsStr::new(name))
                .ok_or_else(|| GrantError::NotSet(name.clone()))?;
            if value
                .as_encoded_bytes()
                .iter()
                .any(|&byte| byte == b'\n' || byte == b'\r')
            {
                return Err(GrantError::LineBreak(name.clone()));
            }
            grants.push(Grant {
                name: name.clone(),
                used: uses.get(name).copied().unwrap_or(GrantUse::Ask),
                value: value.clone(),
            });
        }
        Ok(Grants(grants))
    }

    /// The grants, in the order they were named.
    pub fn iter(&self) -> impl Iterator<Item = &Grant> {
        self.0.iter()
    }

    /// The granted names, in the order they were named.
    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(|grant| grant.name.clone()).collect()
    }

    /// Whether nothing was granted.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The use setting of each granted name, for the gate.
    pub(crate) fn uses(&self) -> BTreeMap<String, GrantUse> {
        self.0
            .iter()
            .map(|grant| (grant.name.clone(), grant.used))
            .collect()
    }

    /// The variables a call gets for the grants it lists. A name that was not granted gives
    /// nothing; the gate refuses such a call before it runs.
    pub(crate) fn variables_for(&self, listed: &[String]) -> Vec<(OsString, OsString)> {
        self.0
            .iter()
            .filter(|grant| listed.contains(&grant.name))
            .map(|grant| (OsString::from(&grant.name), grant.value.clone()))
            .collect()
    }

    /// The mask for these grants' values.
    pub(crate) fn mask(&self) -> Mask {
        Mask::new(
            self.0
                .iter()
                .filter(|grant| grant.is_masked())
                .map(|grant| {
                    (
                        grant.value.as_encoded_bytes().to_vec(),
                        format!("[{}]", grant.name).into_bytes(),
                    )
                })
                .collect(),
        )
    }
}

/// Replaces each granted value in a stream of bytes with the variable's name in brackets.
///
/// It holds back the end of what it was given while that end could be the start of a value,
/// so a value split across two reads is still replaced. `end` gives back what it held.
#[derive(Clone, Default)]
pub(crate) struct Mask {
    // Each value with what replaces it, longest value first, so a value that holds another
    // is replaced whole.
    values: Vec<(Vec<u8>, Vec<u8>)>,
    held: Vec<u8>,
}

// The values are secrets, so `Debug` shows only how many there are.
impl fmt::Debug for Mask {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Mask")
            .field("values", &self.values.len())
            .finish_non_exhaustive()
    }
}

impl Mask {
    fn new(mut values: Vec<(Vec<u8>, Vec<u8>)>) -> Mask {
        values.sort_by_key(|(value, _)| std::cmp::Reverse(value.len()));
        Mask {
            values,
            held: Vec::new(),
        }
    }

    /// A fresh mask with the same values and nothing held, for one more stream.
    pub(crate) fn fresh(&self) -> Mask {
        Mask::new(self.values.clone())
    }

    /// Takes the next bytes of the stream and returns what can be passed on.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        if self.values.is_empty() {
            return bytes.to_vec();
        }
        self.held.extend_from_slice(bytes);
        let replaced = self.replace_all(&self.held);
        let keep = self.partial_end(&replaced);
        let (out, held) = replaced.split_at(replaced.len() - keep);
        let out = out.to_vec();
        self.held = held.to_vec();
        out
    }

    /// Ends the stream: returns what was held back, which can no longer become a value.
    pub(crate) fn end(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }

    /// `text` with every value replaced, for a text that is whole.
    pub(crate) fn text(&self, text: &str) -> String {
        if self.values.is_empty() {
            return text.to_owned();
        }
        String::from_utf8_lossy(&self.replace_all(text.as_bytes())).into_owned()
    }

    fn replace_all(&self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        let mut at = 0;
        'bytes: while at < bytes.len() {
            for (value, replacement) in &self.values {
                if bytes[at..].starts_with(value) {
                    out.extend_from_slice(replacement);
                    at += value.len();
                    continue 'bytes;
                }
            }
            out.push(bytes[at]);
            at += 1;
        }
        out
    }

    /// How many bytes at the end of `bytes` could be the start of a value.
    fn partial_end(&self, bytes: &[u8]) -> usize {
        let longest = self.values.first().map_or(0, |(value, _)| value.len());
        let most = longest.saturating_sub(1).min(bytes.len());
        (1..=most)
            .rev()
            .find(|&length| {
                let end = &bytes[bytes.len() - length..];
                self.values.iter().any(|(value, _)| value.starts_with(end))
            })
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "made-up-token-0123456789";

    fn granted(pairs: &[(&str, &str)], names: &[&str]) -> Result<Grants, GrantError> {
        let current: Vec<(OsString, OsString)> = pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        Grants::new(
            &names,
            current,
            &BTreeMap::new(),
            &["MODEL_KEY".to_owned()],
            &[(OsString::from("PATH"), OsString::from("/bin"))],
        )
    }

    fn mask_for(value: &str) -> Mask {
        granted(&[("CI_TOKEN", value)], &["CI_TOKEN"])
            .unwrap()
            .mask()
    }

    #[test]
    fn a_granted_name_takes_its_value_and_asks_by_default() {
        let grants = granted(&[("CI_TOKEN", TOKEN)], &["CI_TOKEN", "CI_TOKEN"]).unwrap();
        assert_eq!(grants.names(), ["CI_TOKEN"]);
        assert_eq!(grants.uses()["CI_TOKEN"], GrantUse::Ask);
        assert_eq!(
            grants.variables_for(&["CI_TOKEN".to_owned()]),
            [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))]
        );
        assert!(grants.variables_for(&["OTHER".to_owned()]).is_empty());
    }

    #[test]
    fn the_policy_can_mark_a_grant_free() {
        let uses = BTreeMap::from([("CI_TOKEN".to_owned(), GrantUse::Free)]);
        let grants = Grants::new(
            &["CI_TOKEN".to_owned()],
            [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))],
            &uses,
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(grants.uses()["CI_TOKEN"], GrantUse::Free);
    }

    #[test]
    fn names_that_cannot_be_granted_are_refused() {
        let cases = [
            (&["CI_TOKEN"][..], GrantError::NotSet("CI_TOKEN".to_owned())),
            (&["MODEL_KEY"], GrantError::Hidden("MODEL_KEY".to_owned())),
            (&["PATH"], GrantError::AlreadyPassed("PATH".to_owned())),
            (&["BROKEN"], GrantError::LineBreak("BROKEN".to_owned())),
            (&["CARRIAGE"], GrantError::LineBreak("CARRIAGE".to_owned())),
        ];
        for (names, expected) in cases {
            let refused = granted(
                &[
                    ("MODEL_KEY", TOKEN),
                    ("PATH", "/bin"),
                    ("BROKEN", "made-up\nvalue"),
                    ("CARRIAGE", "made-up\rvalue"),
                ],
                names,
            )
            .unwrap_err();
            assert_eq!(refused, expected);
        }
    }

    #[test]
    fn debug_output_shows_no_value() {
        let grants = granted(&[("CI_TOKEN", TOKEN)], &["CI_TOKEN"]).unwrap();
        let shown = format!("{grants:?} {:?}", grants.mask());
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(shown.contains("CI_TOKEN"), "{shown}");
    }

    #[test]
    fn a_value_is_replaced_by_its_name() {
        let mut mask = mask_for(TOKEN);
        let mut out = mask.push(format!("token={TOKEN} and {TOKEN}\n").as_bytes());
        out.extend(mask.end());
        assert_eq!(out, b"token=[CI_TOKEN] and [CI_TOKEN]\n");
    }

    #[test]
    fn a_value_split_across_reads_is_replaced() {
        let whole = format!("before {TOKEN} after");
        for split in 0..=whole.len() {
            let mut mask = mask_for(TOKEN);
            let mut out = mask.push(&whole.as_bytes()[..split]);
            out.extend(mask.push(&whole.as_bytes()[split..]));
            out.extend(mask.end());
            assert_eq!(out, b"before [CI_TOKEN] after", "split at {split}");
        }
    }

    #[test]
    fn a_start_of_a_value_that_never_finishes_comes_out_at_the_end() {
        let mut mask = mask_for(TOKEN);
        let mut out = mask.push(b"ends with made-up-tok");
        assert_eq!(out, b"ends with ");
        out.extend(mask.end());
        assert_eq!(out, b"ends with made-up-tok");
    }

    #[test]
    fn a_short_value_is_not_masked() {
        let grants = granted(&[("PIN", "1234567")], &["PIN"]).unwrap();
        assert!(!grants.iter().next().unwrap().is_masked());
        let mut mask = grants.mask();
        assert_eq!(mask.push(b"pin 1234567"), b"pin 1234567");
        let eight = granted(&[("PIN", "12345678")], &["PIN"]).unwrap();
        assert!(eight.iter().next().unwrap().is_masked());
        assert_eq!(eight.mask().text("pin 12345678"), "pin [PIN]");
    }

    #[test]
    fn a_value_that_holds_another_is_replaced_whole() {
        let grants = Grants::new(
            &["SHORT".to_owned(), "LONG".to_owned()],
            [
                (OsString::from("SHORT"), OsString::from("made-up-key")),
                (
                    OsString::from("LONG"),
                    OsString::from("made-up-key-and-more"),
                ),
            ],
            &BTreeMap::new(),
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(
            grants.mask().text("a made-up-key-and-more b made-up-key"),
            "a [LONG] b [SHORT]"
        );
    }

    #[test]
    fn a_fresh_mask_holds_nothing_of_the_last_stream() {
        let mut mask = mask_for(TOKEN);
        assert!(mask.push(b"made-up").is_empty());
        let mut fresh = mask.fresh();
        assert_eq!(fresh.end(), b"");
    }
}
