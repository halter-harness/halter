//! Stand-ins: the random text a command holds in place of a real key.

use std::io;

/// The fewest characters a key has after its known start. With fewer, a guess or ordinary text could
/// match its stand-in.
pub const FEWEST_CHARACTERS: usize = 20;

/// How many of those characters must be letters and digits, the ones a stand-in draws. Some services
/// make keys of [`FEWEST_CHARACTERS`] that hold a dash or two, and those are long enough.
pub const FEWEST_DRAWN: usize = 16;

/// How keys of well-known services start. Some programs check for that before they send a key, and
/// the start is no secret, so a stand-in keeps it. Where one start begins with another, the longer
/// one comes first.
pub(crate) const KNOWN_STARTS: [&str; 26] = [
    "github_pat_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "glpat-",
    "npm_",
    "pypi-",
    "hf_",
    "dckr_pat_",
    "sk-ant-api03-",
    "sk-ant-admin01-",
    "sk-ant-oat01-",
    "sk-ant-",
    "sk-proj-",
    "sk-svcacct-",
    "sk-admin-",
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "rk_test_",
    "xoxb-",
    "xoxp-",
    "xapp-",
];

/// Why a key can have no stand-in. No case holds any part of the key.
#[derive(Debug, thiserror::Error)]
pub enum NoStandIn {
    /// It is so short that somebody could guess a stand-in for it.
    #[error(
        "it is too short for a stand-in that nobody can guess: after a known start it needs \
         {FEWEST_CHARACTERS} characters, {FEWEST_DRAWN} of them letters or digits"
    )]
    TooShort,
    /// It holds a space, a control character or a character outside ASCII, which a login header
    /// can't carry as one word.
    #[error("it is not one word of plain characters, as a key in a login header is")]
    NotOneWord,
    /// The random source failed.
    #[error("no random numbers could be had: {0}")]
    NoRandom(#[from] io::Error),
}

/// Draws a stand-in for `key`: a text of the same length, with the same known start, a small letter
/// for each small letter, a capital for each capital, a digit for each digit, and every other
/// character as it is. It is never `key` itself.
///
/// `random` fills what it is given with bytes that nobody can guess. A stand-in is as hard to guess
/// as those bytes are, and two draws give two stand-ins.
///
/// # Errors
///
/// Fails when `key` can have no stand-in or `random` fails.
pub fn draw_stand_in(
    key: &str,
    mut random: impl FnMut(&mut [u8]) -> io::Result<()>,
) -> Result<String, NoStandIn> {
    let (start, rest) = can_have_stand_in(key)?;
    loop {
        let mut stand_in = String::with_capacity(key.len());
        stand_in.push_str(start);
        for character in rest.chars() {
            stand_in.push(draw_like(character, &mut random)?);
        }
        // Only a whole match is drawn again. A generator that kept the key's own character out of
        // each place would give the key away to a program that collects enough stand-ins.
        if stand_in != key {
            return Ok(stand_in);
        }
    }
}

/// The known start of `key`, which its stand-in keeps, and the rest, which is drawn.
///
/// # Errors
///
/// Fails when no stand-in can be drawn for `key`, as [`draw_stand_in`] does.
pub(crate) fn can_have_stand_in(key: &str) -> Result<(&str, &str), NoStandIn> {
    if !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(NoStandIn::NotOneWord);
    }
    let start = KNOWN_STARTS
        .into_iter()
        .find(|start| key.starts_with(start))
        .unwrap_or_default();
    let rest = &key[start.len()..];
    let drawn = rest.bytes().filter(u8::is_ascii_alphanumeric).count();
    if rest.len() < FEWEST_CHARACTERS || drawn < FEWEST_DRAWN {
        return Err(NoStandIn::TooShort);
    }
    Ok((start, rest))
}

/// A random character of the same kind as `character`, each with the same chance.
fn draw_like(
    character: char,
    random: &mut impl FnMut(&mut [u8]) -> io::Result<()>,
) -> io::Result<char> {
    let (first, count) = match character {
        'a'..='z' => (b'a', 26),
        'A'..='Z' => (b'A', 26),
        '0'..='9' => (b'0', 10),
        other => return Ok(other),
    };
    // A byte has 256 values, which 26 and 10 don't divide. The values past the last whole round
    // are drawn again, or the first characters of a kind would come up more often.
    let whole_rounds = u8::MAX - u8::MAX % count;
    loop {
        let mut byte = [0_u8; 1];
        random(&mut byte)?;
        if byte[0] < whole_rounds {
            return Ok(char::from(first + byte[0] % count));
        }
    }
}
