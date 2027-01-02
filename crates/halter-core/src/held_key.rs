//! A key that a command may use without holding it: the real key, its stand-in, and the one login
//! header in which the stand-in becomes the key.

use std::fmt;
use std::io;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::stand_in::{NoStandIn, draw_stand_in};

/// The headers that programs usually send a key in.
const USUAL_HEADERS: [&str; 9] = [
    "authorization",
    "x-api-key",
    "api-key",
    "apikey",
    "x-goog-api-key",
    "x-auth-token",
    "x-vault-token",
    "private-token",
    "job-token",
];

/// Which header of a request a key may be filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginHeader {
    /// This one only, whatever the case of its letters.
    Named(String),
    /// Any one of the usual login headers, for a key whose service Halter doesn't know.
    AnyUsual,
}

impl LoginHeader {
    fn is(&self, name: &str) -> bool {
        match self {
            LoginHeader::Named(named) => named.eq_ignore_ascii_case(name),
            LoginHeader::AnyUsual => USUAL_HEADERS
                .iter()
                .any(|usual| usual.eq_ignore_ascii_case(name)),
        }
    }
}

/// One key of one command. The command holds the stand-in, and Halter holds this.
#[derive(Clone)]
pub struct HeldKey {
    name: String,
    key: String,
    stand_in: String,
    header: LoginHeader,
}

// The key is a secret and the stand-in works like one while its command runs.
impl fmt::Debug for HeldKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HeldKey")
            .field("name", &self.name)
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

impl HeldKey {
    /// Holds `key`, the value of the variable `name`, and draws a new stand-in for it from `random`
    /// as [`draw_stand_in`] does.
    ///
    /// # Errors
    ///
    /// Fails when the key can have no stand-in or `random` fails.
    pub fn new(
        name: &str,
        key: &str,
        header: LoginHeader,
        random: impl FnMut(&mut [u8]) -> io::Result<()>,
    ) -> Result<HeldKey, NoStandIn> {
        Ok(HeldKey {
            name: name.to_owned(),
            stand_in: draw_stand_in(key, random)?,
            key: key.to_owned(),
            header,
        })
    }

    /// The variable's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What the command gets as the variable's value.
    pub fn stand_in(&self) -> &str {
        &self.stand_in
    }

    /// The key itself, for the code that takes it out of a server's answer.
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// Puts the key in place of its stand-in in the first of `headers`, names with their values,
    /// where it may stand, and says whether there was one.
    ///
    /// The header must be the key's login header. The stand-in must be its whole value, follow one
    /// word such as `Bearer`, or be the user name or the password of a `Basic` login. Every other
    /// place keeps the stand-in, so a server can't be made to store the key and give it back.
    pub fn fill_in(&self, headers: &mut [(String, Vec<u8>)]) -> bool {
        for (name, value) in headers {
            if let Some(filled) = self.filled_in(name, value) {
                *value = filled;
                return true;
            }
        }
        false
    }

    /// Whether [`HeldKey::fill_in`] would put the key in one of `headers`.
    pub(crate) fn would_fill_in(&self, headers: &[(String, Vec<u8>)]) -> bool {
        headers
            .iter()
            .any(|(name, value)| self.filled_in(name, value).is_some())
    }

    /// The value of the header `name` with the key in it, or none where it may not stand.
    fn filled_in(&self, name: &str, value: &[u8]) -> Option<Vec<u8>> {
        self.header.is(name).then(|| self.filled(value)).flatten()
    }

    /// `value`, a login header's, with the key in it, or none where its stand-in doesn't stand in
    /// one of the allowed ways.
    fn filled(&self, value: &[u8]) -> Option<Vec<u8>> {
        let value = std::str::from_utf8(value).ok()?;
        if value == self.stand_in {
            return Some(self.key.clone().into_bytes());
        }
        let (word, login) = value.split_once(' ')?;
        let login = login.trim_start_matches(' ');
        if login == self.stand_in {
            return Some(format!("{word} {}", self.key).into_bytes());
        }
        if !word.eq_ignore_ascii_case("basic") {
            return None;
        }
        let login = String::from_utf8(STANDARD.decode(login).ok()?).ok()?;
        let (user, password) = login.split_once(':')?;
        let filled = if password == self.stand_in {
            format!("{user}:{}", self.key)
        } else if user == self.stand_in {
            format!("{}:{password}", self.key)
        } else {
            return None;
        };
        Some(format!("{word} {}", STANDARD.encode(filled)).into_bytes())
    }
}
