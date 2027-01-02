//! The credentials a user grants to one session by name, and the mask that keeps their values
//! out of what the model and the record see.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::{fmt, mem};

use crate::earlier_no::RefusedHosts;
use crate::grant_use::GrantUse;
use crate::key_filler::{GivenKeys, KeyFiller};
use crate::key_reach::{KeyRule, reach_of};
use crate::key_server::KeyServer;
use crate::listed_keys::ListedKeys;
use crate::network_use::NetworkUse;
use crate::proxy::certificates::CertificateError;
use crate::proxy::keys_in_use::Pushes;
use crate::raw_text;
use crate::stand_in::{NoStandIn, can_have_stand_in};

/// The shortest value the mask replaces. A shorter one would match ordinary text.
pub const SHORTEST_MASKED: usize = 8;

/// What a command holds that gets a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    /// The credential itself.
    Itself,
    /// A stand-in, which Halter's proxy replaces on the way to the credential's servers only.
    StandIn {
        /// What the user's policy file says about the credential, if it names it.
        rule: Option<KeyRule>,
    },
}

/// On what terms a command gets a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Terms {
    pub(crate) used: GrantUse,
    pub(crate) given: Given,
}

/// One credential granted to a session.
#[derive(Clone)]
pub struct Grant {
    /// The variable's name, which a call lists to get it.
    pub name: String,
    /// Whether a call that lists it stops for a decision first.
    pub used: GrantUse,
    /// What a command that gets it holds.
    pub given: Given,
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
            .field("given", &self.given)
            .finish_non_exhaustive()
    }
}

/// Why a name cannot be granted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GrantError {
    /// Halter's environment holds no variable by that name.
    #[error("--grant {0}: the variable {0} is not set")]
    NotSet(String),
    /// The value is empty or only spaces. A word that such a variable stands for is gone when a command
    /// runs, so the command would read as another one than it is.
    #[error("--grant {0}: the variable {0} is empty")]
    Blank(String),
    /// The value holds a line break, which the mask could miss when a command prints it.
    #[error("--grant {0}: its value holds a line break, so it cannot be masked in output")]
    LineBreak(String),
    /// The variable is the model's API key, which never reaches a command.
    #[error("--grant {0}: it holds the model's API key, which no command may get")]
    Hidden(String),
    /// Every command gets the variable already.
    #[error("--grant {0}: every command gets this variable already, so it needs no grant")]
    AlreadyPassed(String),
    /// A command would get a stand-in for it, and no program could use one.
    #[error(
        "--grant {name}: a command would get a stand-in for it that Halter's proxy replaces in the \
         login header of a request, and that can't work: {why}. To give the key itself to the \
         commands that ask for it, start Halter with --hand-over {name} in place of --grant {name}"
    )]
    NoStandIn {
        /// The variable's name.
        name: String,
        /// Why not, never with any of the value.
        why: String,
    },
    /// The proxy could not be told to fill in credentials.
    #[error("--grant: {0}")]
    Certificates(#[from] CertificateError),
    /// The file with the certificates that commands trust could not be written.
    #[error("--grant: the certificates for commands could not be written: {0}")]
    CertificatesFile(String),
    /// A file that a variable names for the programs of a command could not be read, so they would
    /// miss its certificates.
    #[error(
        "--grant: commands must go on trusting the certificates in the file that {variable} names, \
         and they could not be read: {why}"
    )]
    CertificatesVariable {
        /// The variable's name.
        variable: String,
        /// Why they could not be read, never with any of the file's text.
        why: String,
    },
}

/// The credentials granted to a session, each once, in the order they were named.
#[derive(Debug, Clone, Default)]
pub struct Grants {
    each: Vec<Grant>,
    /// Gives the stand-ins, for a session in which some credential has one.
    filler: Option<KeyFiller>,
}

impl Grants {
    /// The grants for `names`, with their values from `current`, Halter's own environment.
    /// A name in `uses` takes that use setting; any other is `Ask`. A name given twice counts
    /// once.
    ///
    /// Fails for a name that is not set or blank, that `hidden_env` holds back, that `passed` already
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
            let bytes = value.as_encoded_bytes();
            if bytes.trim_ascii().is_empty() {
                return Err(GrantError::Blank(name.clone()));
            }
            if bytes.iter().any(|&byte| byte == b'\n' || byte == b'\r') {
                return Err(GrantError::LineBreak(name.clone()));
            }
            grants.push(Grant {
                name: name.clone(),
                used: uses.get(name).copied().unwrap_or(GrantUse::Ask),
                given: Given::Itself,
                value: value.clone(),
            });
        }
        Ok(Grants {
            each: grants,
            filler: None,
        })
    }

    /// These grants without those named in `names`.
    #[must_use]
    pub(crate) fn without(mut self, names: &[String]) -> Grants {
        self.each.retain(|grant| !names.contains(&grant.name));
        self
    }

    /// The grants, in the order they were named.
    pub fn iter(&self) -> impl Iterator<Item = &Grant> {
        self.each.iter()
    }

    /// The granted names, in the order they were named.
    pub fn names(&self) -> Vec<String> {
        self.each.iter().map(|grant| grant.name.clone()).collect()
    }

    /// The names of those that a command gets itself, in the order they were named.
    pub(crate) fn handed_over(&self) -> Vec<String> {
        let itself = self.each.iter().filter(|grant| match grant.given {
            Given::Itself => true,
            Given::StandIn { .. } => false,
        });
        itself.map(|grant| grant.name.clone()).collect()
    }

    /// Why commands may not trust all the certificates that this machine does, one reason for each
    /// file that could not be read. Empty when no credential gets a stand-in.
    pub fn unread_certificates(&self) -> &[String] {
        self.filler.as_ref().map_or(&[], KeyFiller::unread)
    }

    /// Whether nothing was granted.
    pub fn is_empty(&self) -> bool {
        self.each.is_empty()
    }

    /// These grants for a session whose commands get a stand-in from `filler` for each but those in
    /// `handed_over`, with what `rules`, the user's policy, says about them.
    #[must_use]
    pub(crate) fn with_stand_ins(
        mut self,
        rules: &BTreeMap<String, KeyRule>,
        handed_over: &[String],
        filler: KeyFiller,
    ) -> Grants {
        for grant in &mut self.each {
            if !handed_over.contains(&grant.name) {
                grant.given = Given::StandIn {
                    rule: rules.get(&grant.name).cloned(),
                };
            }
        }
        self.filler = Some(filler);
        self
    }

    /// Looks whether each credential but those in `handed_over` can have a stand-in, and returns
    /// whether there is any that gets one.
    ///
    /// Fails for the first that can't, which a command could only get itself.
    pub(crate) fn can_be_stood_in_for(&self, handed_over: &[String]) -> Result<bool, GrantError> {
        let mut any = false;
        for grant in &self.each {
            if handed_over.contains(&grant.name) {
                continue;
            }
            if let Some(why) = unfit(&grant.name, &grant.value) {
                return Err(GrantError::NoStandIn {
                    name: grant.name.clone(),
                    why,
                });
            }
            any = true;
        }
        Ok(any)
    }

    /// The terms of each granted name, for the gate.
    pub(crate) fn terms(&self) -> BTreeMap<String, Terms> {
        let terms = |grant: &Grant| Terms {
            used: grant.used,
            given: grant.given.clone(),
        };
        self.each
            .iter()
            .map(|grant| (grant.name.clone(), terms(grant)))
            .collect()
    }

    /// What a command gets for the credentials that its call `listed`: each itself or a new
    /// stand-in, as it was granted. A push with a stand-in is treated as `pushes` says. A name that
    /// was not granted gives nothing, and neither does one that has no server: the gate refuses such a
    /// call before it runs. A host in `refused`, which the user said no to, is none of its servers.
    ///
    /// When no stand-in can be drawn, a command that gets what this returns does not start.
    pub(crate) fn given_to(
        &self,
        listed: &ListedKeys,
        pushes: Pushes,
        refused: &RefusedHosts,
    ) -> GivenKeys {
        let mut given = GivenKeys::default();
        for grant in &self.each {
            if !listed.names.contains(&grant.name) {
                continue;
            }
            match (&grant.given, &self.filler) {
                (Given::Itself, _) => given.add_itself(&grant.name, &grant.value),
                (Given::StandIn { rule }, Some(filler)) => {
                    let proposed = listed.proposed(&grant.name);
                    if let Ok(mut reach) = reach_of(&grant.name, rule.as_ref(), proposed) {
                        let servers = mem::take(&mut reach.servers);
                        let (no, yes): (Vec<KeyServer>, Vec<KeyServer>) = servers
                            .into_iter()
                            .partition(|server| refused.hold(&server.to_string()));
                        if yes.is_empty() {
                            given.keep_from_starting(refused_servers(&grant.name, &no));
                            continue;
                        }
                        reach.servers = yes;
                        given.add_stand_in(&grant.name, &grant.value, reach, filler, pushes);
                    }
                }
                (Given::StandIn { .. }, None) => {}
            }
        }
        given
    }
}

/// Why a command that needs the credential `name` for `servers` alone does not start.
fn refused_servers(name: &str, servers: &[KeyServer]) -> String {
    let servers: Vec<String> = servers.iter().map(ToString::to_string).collect();
    format!(
        "{name} goes only to {}, and the user said no to that in this session; ask the user how to go \
         on",
        servers.join(" and ")
    )
}

/// Variables that hold a secret which never travels as it is in a login header, with why. Programs
/// that use one would fail with a stand-in, and some lock the account after a few tries.
const NEVER_IN_A_HEADER: [(&str, &str); 10] = [
    (
        "AWS_ACCESS_KEY_ID",
        "AWS programs send it only inside a signature",
    ),
    ("AWS_SECRET_ACCESS_KEY", SIGNS),
    ("AWS_SESSION_TOKEN", SIGNS),
    ("PGPASSWORD", DATABASE),
    ("MYSQL_PWD", DATABASE),
    ("MYSQL_PASSWORD", DATABASE),
    ("POSTGRES_PASSWORD", DATABASE),
    ("REDISCLI_AUTH", DATABASE),
    ("SSHPASS", "it is a password for SSH, which is not https"),
    ("GOOGLE_APPLICATION_CREDENTIALS", "it is the path of a file"),
];

const SIGNS: &str = "AWS programs sign each request with it and never send it";

const DATABASE: &str = "it is a database password, and databases don't speak https";

/// Why no stand-in can take the place of the credential `value` in the variable `name`, or none when
/// one can.
fn unfit(name: &str, value: &OsStr) -> Option<String> {
    let known = NEVER_IN_A_HEADER.iter().find(|(known, _)| *known == name);
    if let Some((_, why)) = known {
        return Some((*why).to_owned());
    }
    let Some(value) = value.to_str() else {
        return Some(NoStandIn::NotOneWord.to_string());
    };
    if value.contains("://") {
        return Some("it is an address with a password in it, as databases use".to_owned());
    }
    can_have_stand_in(value).err().map(|why| why.to_string())
}

/// The mask for a session that was granted the credentials `names`, with their values from
/// `current`. It finds a value as it is, in the escaped text a path is shown as, inside a JSON
/// string, and percent-encoded as in a URL, with its slashes encoded or left as they are. It finds
/// each of these in lower case too, since programs write the host names they were given that way.
///
/// No command gets a value by this, so nothing is refused: a name that is not set is left out.
pub(crate) fn mask_for(names: &[String], current: &[(OsString, OsString)]) -> Mask {
    let mut values = Vec::new();
    for (name, value) in current {
        let value = value.as_encoded_bytes();
        if value.len() < SHORTEST_MASKED || !names.iter().any(|granted| name == granted.as_str()) {
            continue;
        }
        let replacement = format!("[{}]", name.display()).into_bytes();
        let in_json = json_escaped(value);
        let mut forms = vec![
            value.to_vec(),
            // Some programs write a slash in JSON with a backslash in front.
            in_json.replace('/', "\\/").into_bytes(),
            in_json.into_bytes(),
            raw_text::escape(value).into_bytes(),
            percent_encoded(value, b"-._~", CAPITAL_HEX),
            percent_encoded(value, b"-._~", LOWER_HEX),
            percent_encoded(value, b"-._~/", CAPITAL_HEX),
            percent_encoded(value, b"-._~/", LOWER_HEX),
        ];
        let lowered: Vec<_> = forms.iter().map(|form| form.to_ascii_lowercase()).collect();
        forms.extend(lowered);
        forms.sort();
        forms.dedup();
        for form in forms {
            values.push((form, replacement.clone()));
        }
    }
    Mask::new(values)
}

/// `value` as it is written between the quotes of a JSON string.
fn json_escaped(value: &[u8]) -> String {
    let quoted = serde_json::Value::from(String::from_utf8_lossy(value)).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

/// The digits most programs percent-encode with.
const CAPITAL_HEX: &[u8; 16] = b"0123456789ABCDEF";

/// The digits some programs percent-encode with, such as those on .NET.
const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";

/// `value` as it stands in a URL: every byte but letters, digits and those in `kept` becomes a
/// percent sign with two of `digits`.
fn percent_encoded(value: &[u8], kept: &[u8], digits: &[u8; 16]) -> Vec<u8> {
    let mut encoded = Vec::with_capacity(value.len());
    for &byte in value {
        if byte.is_ascii_alphanumeric() || kept.contains(&byte) {
            encoded.push(byte);
        } else {
            let (high, low) = (usize::from(byte >> 4), usize::from(byte & 0xf));
            encoded.extend_from_slice(&[b'%', digits[high], digits[low]]);
        }
    }
    encoded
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

/// The values of the credentials a session was granted, now or at its start, to look for in a
/// text the user or the model wrote. The default holds none.
#[derive(Clone, Default)]
pub struct GrantedValues {
    values: Vec<OsString>,
    mask: Mask,
}

// The values are secrets, so `Debug` shows only how many there are.
impl fmt::Debug for GrantedValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrantedValues")
            .field("values", &self.values.len())
            .finish_non_exhaustive()
    }
}

impl GrantedValues {
    /// The values that the variables `names` have in `current`. One that is not set is left out.
    pub fn new(names: &[String], current: &[(OsString, OsString)]) -> GrantedValues {
        let values = current
            .iter()
            .filter(|(name, value)| {
                !value.is_empty() && names.iter().any(|granted| name == granted.as_str())
            })
            .map(|(_, value)| value.clone());
        GrantedValues {
            values: values.collect(),
            mask: mask_for(names, current),
        }
    }

    /// The mask that hides them in what Halter tells of a command's work.
    pub(crate) fn mask(&self) -> &Mask {
        &self.mask
    }

    /// `text` with each of them replaced by its name, apart from one too short for the mask.
    pub fn masked(&self, text: &str) -> String {
        self.mask.text(text)
    }

    /// Whether `text` holds one of them, as it is, escaped or as it stands in a URL. One too
    /// short for the mask is found as it is.
    pub fn are_in(&self, text: &str) -> bool {
        self.mask.text(text) != text
            || self.values.iter().any(|value| {
                let value = value.as_encoded_bytes();
                text.as_bytes()
                    .windows(value.len())
                    .any(|part| part == value)
            })
    }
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

    /// This mask, which also puts `replacement` in place of each of `values`.
    pub(crate) fn also_hiding(self, values: &[String], replacement: &str) -> Mask {
        let more = values
            .iter()
            .map(|value| (value.clone().into_bytes(), replacement.as_bytes().to_vec()));
        Mask::new(self.values.into_iter().chain(more).collect())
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
        let held = std::mem::take(&mut self.held);
        let (out, keep_from) = self.replaced(&held, false);
        self.held = held[keep_from..].to_vec();
        out
    }

    /// Ends the stream: returns what was held back, with any value in it replaced.
    pub(crate) fn end(&mut self) -> Vec<u8> {
        let held = std::mem::take(&mut self.held);
        self.replaced(&held, true).0
    }

    /// `host` in lower case, with every value replaced whatever its case was.
    pub(crate) fn host(&self, host: &str) -> String {
        self.text(&host.to_ascii_lowercase())
    }

    /// `network` with every value replaced in the names of its hosts and in the paths asked for.
    pub(crate) fn network(&self, network: &mut NetworkUse) {
        for host in &mut network.reached {
            *host = self.host(host);
        }
        for refused in &mut network.refused {
            refused.host = self.host(&refused.host);
        }
        for asked in &mut network.with_keys {
            asked.server = self.host(&asked.server);
            for path in &mut asked.paths {
                *path = self.text(path);
            }
        }
    }

    /// `text` with every value replaced, for a text that is whole.
    pub(crate) fn text(&self, text: &str) -> String {
        if self.values.is_empty() {
            return text.to_owned();
        }
        String::from_utf8_lossy(&self.whole(text.as_bytes())).into_owned()
    }

    /// Whether a text or a key anywhere in `input` holds a value.
    pub(crate) fn finds_a_value_in(&self, input: &serde_json::Value) -> bool {
        use serde_json::Value;
        let holds = |text: &str| self.text(text) != text;
        match input {
            Value::Null | Value::Bool(_) => false,
            Value::Number(number) => holds(&number.to_string()),
            Value::String(text) => holds(text),
            Value::Array(items) => items.iter().any(|item| self.finds_a_value_in(item)),
            Value::Object(fields) => fields
                .iter()
                .any(|(key, value)| holds(key) || self.finds_a_value_in(value)),
        }
    }

    /// `bytes` with every value replaced, for bytes that are whole.
    pub(crate) fn whole(&self, bytes: &[u8]) -> Vec<u8> {
        self.replaced(bytes, true).0
    }

    /// `bytes` with every value replaced, up to where the stream must wait for more, and that
    /// point. At the stream's `ended` nothing waits.
    ///
    /// Values found in the bytes can overlap, so the bytes any of them cover are replaced as
    /// one run, by the names of the values that start in it. A run is never cut, so no part of
    /// a value is passed on before the rest of it is known.
    fn replaced(&self, bytes: &[u8], ended: bool) -> (Vec<u8>, usize) {
        let runs = self.runs(bytes);
        let mut keep_from = if ended {
            bytes.len()
        } else {
            self.could_start_at(bytes)
        };
        if let Some(run) = runs
            .iter()
            .find(|run| run.start < keep_from && keep_from < run.end)
        {
            keep_from = run.start;
        }
        let mut out = Vec::with_capacity(keep_from);
        let mut at = 0;
        for run in runs.iter().filter(|run| run.end <= keep_from) {
            out.extend_from_slice(&bytes[at..run.start]);
            for &index in &run.values {
                out.extend_from_slice(&self.values[index].1);
            }
            at = run.end;
        }
        out.extend_from_slice(&bytes[at..keep_from]);
        (out, keep_from)
    }

    /// Where every value occurs in `bytes`, merged into runs where they overlap or touch none
    /// apart, in order.
    fn runs(&self, bytes: &[u8]) -> Vec<Run> {
        let mut runs: Vec<Run> = Vec::new();
        for start in 0..bytes.len() {
            for (index, (value, _)) in self.values.iter().enumerate() {
                if !bytes[start..].starts_with(value) {
                    continue;
                }
                let end = start + value.len();
                match runs.last_mut() {
                    // A match wholly inside one already found is part of that value's text,
                    // so its own replacement would add a name the output never held.
                    Some(run) if start < run.end && end <= run.end => {}
                    Some(run) if start < run.end => {
                        run.end = end;
                        if !run.values.contains(&index) {
                            run.values.push(index);
                        }
                    }
                    _ => runs.push(Run {
                        start,
                        end,
                        values: vec![index],
                    }),
                }
            }
        }
        runs
    }

    /// The first place from which the end of `bytes` could still become a value, once more
    /// bytes come, or the length of `bytes` when none could.
    fn could_start_at(&self, bytes: &[u8]) -> usize {
        (0..bytes.len())
            .find(|&start| {
                let rest = &bytes[start..];
                self.values
                    .iter()
                    .any(|(value, _)| value.len() > rest.len() && value.starts_with(rest))
            })
            .unwrap_or(bytes.len())
    }
}

/// Bytes that one or more overlapping values cover.
struct Run {
    start: usize,
    end: usize,
    // The values that start in the run, as indexes into the mask's values, in the order found.
    values: Vec<usize>,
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

    /// The mask for a session that was granted each name in `values`.
    fn masking(values: &[(&str, &str)]) -> Mask {
        let names: Vec<String> = values.iter().map(|(name, _)| (*name).to_owned()).collect();
        let value = |(name, value): &(&str, &str)| (OsString::from(name), OsString::from(value));
        let current: Vec<(OsString, OsString)> = values.iter().map(value).collect();
        mask_for(&names, &current)
    }

    fn masking_token(value: &str) -> Mask {
        masking(&[("CI_TOKEN", value)])
    }

    #[test]
    fn a_name_is_masked_whether_or_not_its_value_could_be_granted() {
        let current = [
            ("CI_TOKEN", "made\\up\ntoken"),
            ("PIN", "1234567"),
            ("CODE", "abcdefgh"),
            ("OTHER", "another-value"),
        ];
        let current = current.map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let names = ["CI_TOKEN", "PIN", "CODE", "GONE"].map(str::to_owned);
        let mask = mask_for(&names, &current);
        assert_eq!(mask.text("a/made\\up\ntoken.txt"), "a/[CI_TOKEN].txt");
        assert_eq!(mask.text("a/made\\x5cup\\x0atoken.txt"), "a/[CI_TOKEN].txt");
        assert_eq!(
            mask.text("1234567/abcdefgh/another-value"),
            "1234567/[CODE]/another-value"
        );
    }

    #[test]
    fn a_value_is_masked_as_it_stands_in_a_url() {
        let mask = masking_token("ab+cd/ef-gh==\n");
        assert_eq!(
            mask.text("https://example.org/?q=ab%2Bcd%2Fef-gh%3D%3D%0A&r=1"),
            "https://example.org/?q=[CI_TOKEN]&r=1"
        );
        assert_eq!(
            mask.text("https://example.org/ab%2Bcd/ef-gh%3D%3D%0A/x"),
            "https://example.org/[CI_TOKEN]/x"
        );
    }

    #[test]
    fn a_granted_value_is_found_in_a_text_however_short_it_is() {
        let current = [
            ("PIN", "4711"),
            ("EMPTY", ""),
            ("CI_TOKEN", TOKEN),
            ("OTHER", "9999"),
        ];
        let current = current.map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let names = ["PIN", "EMPTY", "CI_TOKEN", "NOT_SET"].map(str::to_owned);
        let granted = GrantedValues::new(&names, &current);
        for text in [
            "The door opens with 4711.",
            &format!("Log in with {TOKEN}."),
        ] {
            assert!(granted.are_in(text), "{text}");
        }
        for text in ["The door opens with 4712.", "It is not 9999.", ""] {
            assert!(!granted.are_in(text), "{text}");
        }
        assert_eq!(
            granted.masked(&format!("Log in with {TOKEN}.")),
            "Log in with [CI_TOKEN]."
        );
        let shown = format!("{granted:?}");
        assert!(!shown.contains("4711") && !shown.contains(TOKEN), "{shown}");
    }

    #[test]
    fn a_value_is_masked_as_it_stands_in_a_json_string() {
        let mask = masking_token("ab\"cd/ef\\gh");
        for written in [r#"{"key":"ab\"cd/ef\\gh"}"#, r#"{"key":"ab\"cd\/ef\\gh"}"#] {
            assert_eq!(mask.text(written), r#"{"key":"[CI_TOKEN]"}"#, "{written}");
        }
    }

    #[test]
    fn a_value_is_masked_in_lower_case_too() {
        let mask = masking_token("MadeUp/Token42");
        assert_eq!(
            mask.text("MadeUp/Token42 madeup/token42 madeup%2ftoken42 MadeUp%2fToken42"),
            "[CI_TOKEN] [CI_TOKEN] [CI_TOKEN] [CI_TOKEN]"
        );
    }

    #[test]
    fn a_granted_name_takes_its_value_and_asks_by_default() {
        let grants = granted(&[("CI_TOKEN", TOKEN)], &["CI_TOKEN", "CI_TOKEN"]).unwrap();
        assert_eq!(grants.names(), ["CI_TOKEN"]);
        assert_eq!(grants.terms()["CI_TOKEN"].used, GrantUse::Ask);
        let given = |name: &str| {
            let listed = ListedKeys::read(vec![name.to_owned()]).unwrap();
            let mut given = grants.given_to(&listed, Pushes::Refused, &RefusedHosts::default());
            given.take_variables()
        };
        assert_eq!(
            given("CI_TOKEN"),
            [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))]
        );
        assert_eq!(given("OTHER"), []);
    }

    #[test]
    fn a_credential_that_no_program_sends_in_a_login_header_has_to_be_handed_over() {
        let word = "k3Yx9Qb7Lm2Wd8Rt5Zp1";
        for (name, value, why) in [
            (
                "DATABASE_URL",
                "postgres://app:pa55@db.shop.example/orders",
                "an address",
            ),
            ("PGPASSWORD", word, "a database password"),
            ("AWS_SECRET_ACCESS_KEY", word, "sign each request"),
            ("DOOR_CODE", "4711", "too short"),
            ("SHOP_KEY", "two words of more than 20 letters", "one word"),
        ] {
            let grants = granted(&[(name, value)], &[name]).unwrap();
            let said = grants.can_be_stood_in_for(&[]).unwrap_err().to_string();
            assert!(said.starts_with(&format!("--grant {name}: ")), "{said}");
            assert!(said.contains(why), "{said}");
            assert!(
                said.contains(&format!("start Halter with --hand-over {name}")),
                "{said}"
            );
            assert!(!said.contains(value), "{said}");
            assert!(!grants.can_be_stood_in_for(&[name.to_owned()]).unwrap());
        }
        let fit = granted(&[("SHOP_KEY", word)], &["SHOP_KEY"]).unwrap();
        assert!(fit.can_be_stood_in_for(&[]).unwrap());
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
        assert_eq!(grants.terms()["CI_TOKEN"].used, GrantUse::Free);
    }

    #[test]
    fn names_that_cannot_be_granted_are_refused() {
        let cases = [
            (&["CI_TOKEN"][..], GrantError::NotSet("CI_TOKEN".to_owned())),
            (&["MODEL_KEY"], GrantError::Hidden("MODEL_KEY".to_owned())),
            (&["PATH"], GrantError::AlreadyPassed("PATH".to_owned())),
            (&["BROKEN"], GrantError::LineBreak("BROKEN".to_owned())),
            (&["CARRIAGE"], GrantError::LineBreak("CARRIAGE".to_owned())),
            (&["EMPTY"], GrantError::Blank("EMPTY".to_owned())),
            (&["SPACES"], GrantError::Blank("SPACES".to_owned())),
        ];
        for (names, expected) in cases {
            let refused = granted(
                &[
                    ("MODEL_KEY", TOKEN),
                    ("PATH", "/bin"),
                    ("BROKEN", "made-up\nvalue"),
                    ("CARRIAGE", "made-up\rvalue"),
                    ("EMPTY", ""),
                    ("SPACES", " \t "),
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
        let shown = format!("{grants:?} {:?}", masking_token(TOKEN));
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(shown.contains("CI_TOKEN"), "{shown}");
        assert!(shown.contains("Mask { values: 1"), "{shown}");
    }

    #[test]
    fn debug_output_of_granted_values_shows_only_how_many_there_are() {
        let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
        let values = GrantedValues::new(&["CI_TOKEN".to_owned()], &current);
        assert_eq!(format!("{values:?}"), "GrantedValues { values: 1, .. }");
    }

    #[test]
    fn a_value_is_replaced_by_its_name() {
        let mut mask = masking_token(TOKEN);
        let mut out = mask.push(format!("token={TOKEN} and {TOKEN}\n").as_bytes());
        out.extend(mask.end());
        assert_eq!(out, b"token=[CI_TOKEN] and [CI_TOKEN]\n");
    }

    #[test]
    fn a_value_written_twice_with_nothing_between_gets_two_names() {
        let mut mask = masking_token(TOKEN);
        let mut out = mask.push(format!("{TOKEN}{TOKEN}").as_bytes());
        out.extend(mask.end());
        assert_eq!(out, b"[CI_TOKEN][CI_TOKEN]");
    }

    #[test]
    fn a_whole_value_at_the_end_of_a_read_is_passed_on_at_once() {
        let mut mask = masking_token(TOKEN);
        let out = mask.push(format!("token={TOKEN}").as_bytes());
        assert_eq!(out, b"token=[CI_TOKEN]");
        assert_eq!(mask.end(), Vec::<u8>::new());
    }

    #[test]
    fn a_value_split_across_reads_is_replaced() {
        let whole = format!("before {TOKEN} after");
        for split in 0..=whole.len() {
            let mut mask = masking_token(TOKEN);
            let mut out = mask.push(&whole.as_bytes()[..split]);
            out.extend(mask.push(&whole.as_bytes()[split..]));
            out.extend(mask.end());
            assert_eq!(out, b"before [CI_TOKEN] after", "split at {split}");
        }
    }

    #[test]
    fn a_start_of_a_value_that_never_finishes_comes_out_at_the_end() {
        let mut mask = masking_token(TOKEN);
        let mut out = mask.push(b"ends with made-up-tok");
        assert_eq!(out, b"ends with ");
        out.extend(mask.end());
        assert_eq!(out, b"ends with made-up-tok");
    }

    #[test]
    fn a_short_value_is_not_masked() {
        let grants = granted(&[("PIN", "1234567")], &["PIN"]).unwrap();
        assert!(!grants.iter().next().unwrap().is_masked());
        let mut mask = masking(&[("PIN", "1234567")]);
        assert_eq!(mask.push(b"pin 1234567"), b"pin 1234567");
        let eight = granted(&[("PIN", "12345678")], &["PIN"]).unwrap();
        assert!(eight.iter().next().unwrap().is_masked());
        let mask = masking(&[("PIN", "12345678")]);
        assert_eq!(mask.text("pin 12345678"), "pin [PIN]");
    }

    #[test]
    fn a_value_that_holds_another_is_replaced_whole() {
        assert_eq!(
            two_values("made-up-key", "made-up-key-and-more")
                .text("a made-up-key-and-more b made-up-key"),
            "a [LONG] b [SHORT]"
        );
    }

    fn two_values(short: &str, long: &str) -> Mask {
        masking(&[("SHORT", short), ("LONG", long)])
    }

    #[test]
    fn a_value_that_starts_with_another_is_replaced_whole_across_reads() {
        let mut mask = two_values("made-up-key", "made-up-key-and-more");
        let mut out = mask.push(b"a made-up-key-an");
        out.extend(mask.push(b"d-more b made-up-key c"));
        out.extend(mask.end());
        assert_eq!(out, b"a [LONG] b [SHORT] c");
    }

    #[test]
    fn overlapping_values_are_replaced_as_one_run() {
        let mask = two_values("abcdefgh", "efgh12345678");
        assert_eq!(mask.text("x abcdefgh12345678 y"), "x [SHORT][LONG] y");
        let mut streamed = two_values("abcdefgh", "efgh12345678");
        let mut out = streamed.push(b"x abcdefgh1234");
        out.extend(streamed.push(b"5678 y"));
        out.extend(streamed.end());
        assert_eq!(out, b"x [SHORT][LONG] y");
    }

    #[test]
    fn a_fresh_mask_holds_nothing_of_the_last_stream() {
        let mut mask = masking_token(TOKEN);
        assert_eq!(mask.push(b"made-up"), b"");
        let mut fresh = mask.fresh();
        assert_eq!(fresh.end(), b"");
    }

    #[test]
    fn a_value_in_a_host_is_masked_whatever_its_case() {
        let mask = masking_token("MadeUpToken42");
        assert_eq!(mask.host("madeuptoken42.example"), "[CI_TOKEN].example");
        assert_eq!(mask.host("x.MADEUPTOKEN42.example"), "x.[CI_TOKEN].example");
        assert_eq!(mask.host("pypi.org"), "pypi.org");
    }
}
