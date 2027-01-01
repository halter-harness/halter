//! Takes keys out of what a server sends back, and puts their stand-ins there.

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;

use crate::held_key::HeldKey;

/// The most bytes that one character of a key takes where it is escaped, once or twice over, as in
/// `%2B`, `\\\\u002b`, `%252B` or `&amp;#43;`.
const LONGEST_ESCAPE: usize = 12;

/// The characters that an escape starts with.
const ESCAPES: [u8; 4] = *b"\\%&=";

/// Finds keys in a server's answer: as they are, in small letters, in UTF-16 and UTF-32, and in the
/// base64 of a `Basic` login. A character that is no letter or digit may be escaped as in JSON, a URL,
/// HTML or mail. A key that a server cuts short or encodes in another way is not found.
///
/// What the cleaner puts in a key's place is as long, so a length given before stays true. What a
/// client sees of it, the size of each piece among it, depends on a key only where the whole key
/// stands. A client that could tell when a piece holds the start of a key would find the key out one
/// character at a time, with guesses that a server sends back.
pub(crate) struct KeyCleaner {
    forms: Vec<Form>,
    /// Which bytes some form can start with. Most bytes of an answer are none of them.
    starts: [bool; 256],
    /// No form takes more bytes than this, however it is written.
    longest: usize,
}

/// One form of a key: its characters, each with the stand-in's in the same place.
struct Form(Vec<(u8, u8)>);

/// Where a form of a key starts, and what belongs in its place.
struct Found {
    start: usize,
    cleaned: Vec<u8>,
}

impl Found {
    fn end(&self) -> usize {
        self.start + self.cleaned.len()
    }
}

impl KeyCleaner {
    pub(crate) fn new(keys: &[HeldKey]) -> KeyCleaner {
        let forms: Vec<_> = keys.iter().flat_map(forms_of).collect();
        let mut starts = [false; 256];
        for (first, _) in forms.iter().filter_map(|form| form.0.first()) {
            starts[usize::from(*first)] = true;
            if first.is_ascii_punctuation() {
                for escape in ESCAPES {
                    starts[usize::from(escape)] = true;
                }
            }
        }
        // The base64 of a login is the longest form that can be escaped, and longer that way than the
        // key is in UTF-32. This counts each of its characters as escaped, since how many really are
        // would tell something of the key.
        let in_logins = keys
            .iter()
            .flat_map(|held| in_basic_logins(held.stand_in()));
        let longest = in_logins.map(|login| login.len()).max();
        KeyCleaner {
            forms,
            starts,
            longest: longest.unwrap_or_default() * LONGEST_ESCAPE,
        }
    }

    /// `bytes`, which are whole, with the stand-ins in them.
    pub(crate) fn whole(&self, bytes: &[u8]) -> Vec<u8> {
        cleaned(bytes, &self.find(bytes), bytes.len())
    }

    /// The keys in `bytes`, in order. One that lies inside another is part of it.
    fn find(&self, bytes: &[u8]) -> Vec<Found> {
        let mut found: Vec<Found> = Vec::new();
        for (start, &byte) in bytes.iter().enumerate() {
            if !self.starts[usize::from(byte)] {
                continue;
            }
            let forms = self.forms.iter();
            let longest = forms
                .filter_map(|form| form.see(&bytes[start..]))
                .max_by_key(Vec::len);
            let Some(cleaned) = longest else {
                continue;
            };
            let here = Found { start, cleaned };
            if found.last().is_none_or(|last| last.end() < here.end()) {
                found.push(here);
            }
        }
        found
    }

    /// How many of `bytes`, in which `found` stand, can be passed on before more have come.
    ///
    /// Any last word could be the start of a key and is held back, whether it looks like one or not.
    fn settled(&self, bytes: &[u8], found: &[Found]) -> usize {
        let word = bytes
            .iter()
            .rev()
            .take(self.longest)
            // A zero byte is a part of each letter in UTF-16.
            .take_while(|&&byte| byte.is_ascii_graphic() || byte == 0)
            .count();
        let settled = bytes.len() - word;
        // A key is passed on whole, and so are two that overlap.
        found.iter().rev().fold(settled, |settled, one| {
            if one.end() > settled {
                settled.min(one.start)
            } else {
                settled
            }
        })
    }
}

/// The first `count` of `bytes`, with a stand-in over each of `found` that ends there. Where two
/// overlap, each byte still comes from one of the two stand-ins.
fn cleaned(bytes: &[u8], found: &[Found], count: usize) -> Vec<u8> {
    let mut cleaned = bytes[..count].to_vec();
    for one in found.iter().filter(|one| one.end() <= count) {
        cleaned[one.start..one.end()].copy_from_slice(&one.cleaned);
    }
    cleaned
}

impl Form {
    fn new(key: &[u8], stand_in: &[u8]) -> Form {
        Form(key.iter().copied().zip(stand_in.iter().copied()).collect())
    }

    /// What belongs in this form's place where `bytes` start with it, or none where they don't.
    fn see(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        // An escape may end in more than one place, so each way to read on is followed. Two that have
        // come equally far are one.
        let mut ways = vec![Vec::new()];
        for &(real, instead) in &self.0 {
            let mut further: Vec<Vec<u8>> = Vec::new();
            for way in ways {
                let rest = &bytes[way.len()..];
                for length in lengths_of(real, rest) {
                    let mut way = way.clone();
                    if length == 1 {
                        way.push(instead);
                    } else {
                        // Only punctuation is escaped, and there the stand-in is the same. That holds
                        // for the plus and the slash of base64 too: with a key in ASCII, each comes
                        // from the last bits of one character, `>`, `?` or `~`.
                        way.extend_from_slice(&rest[..length]);
                    }
                    if further.iter().all(|other| other.len() != way.len()) {
                        further.push(way);
                    }
                }
            }
            if further.is_empty() {
                return None;
            }
            ways = further;
        }
        ways.into_iter().min_by_key(Vec::len)
    }
}

/// In how many of `bytes` `character` may stand at their start: in one where it stands as it is, and
/// in more where it may be escaped.
///
/// What an escape says is not read. The letters and digits of a key around it are proof enough.
fn lengths_of(character: u8, bytes: &[u8]) -> impl Iterator<Item = usize> {
    let as_it_is = bytes.first() == Some(&character);
    let escaped = character.is_ascii_punctuation()
        && bytes.first().is_some_and(|first| ESCAPES.contains(first));
    let most = if escaped { LONGEST_ESCAPE } else { 0 };
    let graphic = bytes
        .iter()
        .take(most)
        .take_while(|byte| byte.is_ascii_graphic())
        .count();
    as_it_is.then_some(1).into_iter().chain(2..=graphic)
}

/// An answer's body being cleaned as it arrives.
pub(crate) struct CleanedStream<'a> {
    cleaner: &'a KeyCleaner,
    held: Vec<u8>,
}

impl<'a> CleanedStream<'a> {
    pub(crate) fn new(cleaner: &'a KeyCleaner) -> CleanedStream<'a> {
        CleanedStream {
            cleaner,
            held: Vec::new(),
        }
    }

    /// Takes the next bytes and gives those that can be passed on. The last word is held back until
    /// it has ended, so a key that arrives in two pieces is found.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.held.extend_from_slice(bytes);
        let found = self.cleaner.find(&self.held);
        let settled = self.cleaner.settled(&self.held, &found);
        let cleaned = cleaned(&self.held, &found, settled);
        self.held.drain(..settled);
        cleaned
    }

    /// Ends the stream and gives what was held back.
    pub(crate) fn end(self) -> Vec<u8> {
        self.cleaner.whole(&self.held)
    }
}

/// Every form of `held`'s key. Programs write a host name that they were given in small letters, so
/// a key that was taken for one comes back that way.
fn forms_of(held: &HeldKey) -> Vec<Form> {
    let (key, stand_in) = (held.key(), held.stand_in());
    let mut forms = vec![
        Form::new(key.as_bytes(), stand_in.as_bytes()),
        Form::new(
            key.to_ascii_lowercase().as_bytes(),
            stand_in.to_ascii_lowercase().as_bytes(),
        ),
    ];
    // UTF-16 puts one zero byte between two of these characters, and UTF-32 puts three.
    for zeros in [1, 3] {
        let spread = |text: &str| {
            let spread: Vec<_> = text
                .bytes()
                .flat_map(|byte| [&[byte][..], &[0; 3][..zeros]].concat())
                .collect();
            spread[..spread.len() - zeros].to_vec()
        };
        forms.push(Form::new(&spread(key), &spread(stand_in)));
    }
    let in_logins = in_basic_logins(key)
        .into_iter()
        .zip(in_basic_logins(stand_in));
    forms.extend(in_logins.map(|(key, stand_in)| Form::new(&key, &stand_in)));
    forms
}

/// The parts of a `Basic` login's base64 that `key` alone decides, as its user name and as its
/// password.
///
/// Base64 writes three bytes as four characters. So the same password looks different behind user
/// names of different lengths, in three ways that repeat.
fn in_basic_logins(key: &str) -> Vec<Vec<u8>> {
    let as_user = STANDARD_NO_PAD.encode(format!("{key}:"));
    // The last character also holds bits of the password unless the bytes come out even.
    let whole = (key.len() + 1) * 8 / 6;
    let mut forms = vec![as_user.as_bytes()[..whole].to_vec()];
    // The first characters also hold bits of the user name.
    for (before, mixed) in [("", 0), ("u", 2), ("us", 3)] {
        let as_password = STANDARD_NO_PAD.encode(format!("{before}:{key}"));
        forms.push(as_password.as_bytes()[mixed..].to_vec());
    }
    forms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::held_key::LoginHeader;
    use base64::engine::general_purpose::STANDARD;

    /// A made-up key with characters that JSON, URLs and base64 each write in their own way.
    const KEY: &str = "npm_aB3dE5fG7h/J9kL+mN0pQ2rS4tU6vW==";

    fn held(name: &str, key: &str, byte: u8) -> HeldKey {
        let same = |wanted: &mut [u8]| {
            wanted.fill(byte);
            Ok(())
        };
        HeldKey::new(name, key, LoginHeader::AnyUsual, same).expect("the key can have a stand-in")
    }

    fn held_key() -> HeldKey {
        held("NPM_TOKEN", KEY, 7)
    }

    /// `text` after it came through a cleaner of `keys` in pieces of `size` bytes.
    fn streamed(keys: &[HeldKey], text: &str, size: usize) -> String {
        let cleaner = KeyCleaner::new(keys);
        let mut stream = CleanedStream::new(&cleaner);
        let mut passed = Vec::new();
        for piece in text.as_bytes().chunks(size) {
            passed.extend(stream.push(piece));
        }
        passed.extend(stream.end());
        String::from_utf8(passed).expect("the text stays text")
    }

    fn cleaned(text: &str) -> String {
        let cleaner = KeyCleaner::new(&[held_key()]);
        String::from_utf8(cleaner.whole(text.as_bytes())).expect("the text stays text")
    }

    #[test]
    fn a_key_becomes_its_stand_in_in_every_spelling() {
        let stand_in = held_key().stand_in().to_owned();
        let spelled = |key: &str| {
            [
                key.to_owned(),
                key.to_lowercase(),
                key.replace('/', "\\/"),
                key.replace('/', "%2F")
                    .replace('+', "%2B")
                    .replace('=', "%3D"),
                key.replace('+', "%2b").replace('=', "%3d"),
                key.replace('/', "%2F"),
                key.replace('+', "\\u002B").replace('=', "\\u003d"),
                key.replace('+', "&#43;").replace('=', "&#x03D;"),
                key.replace('/', "%252F").replace('=', "%253D"),
                key.replace('/', "\\\\\\/").replace('+', "\\\\u002B"),
                key.replace('+', "&amp;#43;").replace('=', "=3D"),
            ]
        };
        for (real, expected) in spelled(KEY).iter().zip(spelled(&stand_in)) {
            assert_eq!(
                cleaned(&format!("a {real}, {real} z")),
                format!("a {expected}, {expected} z")
            );
        }
    }

    #[test]
    fn a_key_in_wide_characters_becomes_its_stand_in() {
        let keys = [held_key()];
        for zeros in [1, 3] {
            let wide = |text: &str| text.replace("", &"\0".repeat(zeros));
            let expected = wide(&format!("a {} z", keys[0].stand_in()));
            let real = wide(&format!("a {KEY} z"));
            for size in [1, 7, real.len()] {
                assert_eq!(streamed(&keys, &real, size), expected, "{zeros} {size}");
            }
        }
    }

    #[test]
    fn characters_that_start_an_escape_are_found_as_they_are_and_escaped() {
        let key = "\\abcdefghi\"jklmnopqrs&\\%";
        let keys = [held("ODD", key, 25)];
        let stand_in = keys[0].stand_in().to_owned();
        let in_html = |key: &str| key.replace('&', "&amp;").replace('"', "&quot;");
        let in_json = |key: &str| key.replace('\\', "\\\\").replace('"', "\\\"");
        let in_url = |key: &str| {
            key.replace('%', "%25")
                .replace('\\', "%5C")
                .replace('&', "%26")
                .replace('"', "%22")
        };
        for (real, expected) in [
            (key.to_owned(), stand_in.clone()),
            (in_html(key), in_html(&stand_in)),
            (in_json(key), in_json(&stand_in)),
            (in_url(key), in_url(&stand_in)),
        ] {
            for size in 1..=real.len() {
                assert_eq!(streamed(&keys, &real, size), expected, "{size}");
            }
        }
    }

    #[test]
    fn a_login_whose_base64_is_escaped_becomes_the_stand_ins() {
        // In base64 these give a plus or a slash, depending on what stands before them.
        let key = "~~>aB3dE5fG7hJ9kLmN0pQ?~?2rS4tU";
        let keys = [held("ODD", key, 3)];
        for before in [":", "u:", "us:"] {
            let login = |key: &str| STANDARD.encode(format!("{before}{key}"));
            assert!(login(key).contains(['+', '/']), "{}", login(key));
            let escaped = |key: &str| login(key).replace('+', "%2B").replace('/', "%2F");
            assert_eq!(
                streamed(&keys, &escaped(key), 7),
                escaped(keys[0].stand_in())
            );
        }
    }

    #[test]
    fn a_key_in_a_basic_login_becomes_its_stand_in_behind_any_user_name() {
        let stand_in = held_key().stand_in().to_owned();
        for (before, after) in [
            ("", ":"),
            ("", ":x"),
            ("", ":a-password"),
            (":", ""),
            ("u:", ""),
            ("us:", ""),
            ("use:", ""),
            ("x-access-token:", ""),
        ] {
            let login = |key: &str| STANDARD.encode(format!("{before}{key}{after}"));
            assert_eq!(
                cleaned(&format!("Basic {}", login(KEY))),
                format!("Basic {}", login(&stand_in)),
                "{before}{after}"
            );
        }
    }

    #[test]
    fn the_last_letter_of_a_key_leaves_a_basic_login_at_every_length() {
        let letters = KEY.trim_end_matches('=');
        for left_out in 0..3 {
            let key = &letters[..letters.len() - left_out];
            let keys = [held("NPM_TOKEN", key, 7)];
            for (before, after) in [("", ":a-password"), ("us:", "")] {
                let login = |key: &str| STANDARD.encode(format!("{before}{key}{after}"));
                assert_eq!(
                    streamed(&keys, &login(key), 7),
                    login(keys[0].stand_in()),
                    "{key}"
                );
            }
        }
    }

    #[test]
    fn a_key_in_pieces_is_found_and_the_length_stays() {
        let stand_in = held_key().stand_in().to_owned();
        let text = format!("before {KEY}{KEY} npm_aB3 after npm_");
        let expected = format!("before {stand_in}{stand_in} npm_aB3 after npm_");
        for size in 1..=text.len() {
            assert_eq!(streamed(&[held_key()], &text, size), expected, "{size}");
        }
    }

    #[test]
    fn a_word_is_held_back_until_it_ends_and_no_longer_than_a_key_can_be() {
        let cleaner = KeyCleaner::new(&[held_key()]);
        let mut stream = CleanedStream::new(&cleaner);
        assert_eq!(stream.push(b"data: made-up\n\n"), b"data: made-up\n\n");
        assert_eq!(stream.push(b"data: made"), b"data: ");
        assert_eq!(stream.push(b"-up "), b"made-up ");
        let whole = format!("data: {KEY}\n");
        let expected = format!("data: {}\n", held_key().stand_in());
        assert_eq!(stream.push(whole.as_bytes()), expected.as_bytes());
        assert_eq!(stream.push(&vec![b'z'; cleaner.longest + 1]), b"z");
        assert_eq!(stream.end().len(), cleaner.longest);
    }

    #[test]
    fn a_key_in_a_word_longer_than_what_is_held_back_is_passed_on_as_a_whole() {
        let longest = KeyCleaner::new(&[held_key()]).longest;
        let stand_in = held_key().stand_in().to_owned();
        for after in longest - KEY.len()..=longest {
            let word = |key: &str| format!("zz{key}{}", "z".repeat(after));
            let text = word(KEY);
            assert_eq!(
                streamed(&[held_key()], &text, text.len()),
                word(&stand_in),
                "{after}"
            );
        }
    }

    #[test]
    fn a_right_guess_at_the_start_of_a_key_looks_like_a_wrong_one() {
        let cleaner = KeyCleaner::new(&[held_key()]);
        for count in 1..KEY.len() {
            let right = format!("not found: {}", &KEY[..count]);
            let wrong = format!("{}~", &right[..right.len() - 1]);
            for size in 1..=right.len() {
                let sizes = |text: &str| {
                    let mut stream = CleanedStream::new(&cleaner);
                    let pieces = text.as_bytes().chunks(size);
                    let mut sizes: Vec<_> = pieces.map(|piece| stream.push(piece).len()).collect();
                    sizes.push(stream.end().len());
                    sizes
                };
                assert_eq!(sizes(&right), sizes(&wrong), "{right} by {size}");
            }
        }
    }

    #[test]
    fn a_key_that_holds_an_escape_is_found_as_it_is() {
        for key in [
            "abcdefgh%25ijklmnopqrst",
            "abcdefgh\\\\ijklmnopqrst",
            "abcdefgh&amp;ijklmnopqrst",
        ] {
            let keys = [held("ODD", key, 25)];
            assert_eq!(streamed(&keys, key, 5), keys[0].stand_in());
        }
    }

    #[test]
    fn no_byte_of_keys_that_overlap_gets_through() {
        // The second key starts with the last half of the first.
        let (one, other) = ("abcdefghijklmnopqrstuvwx", "mnopqrstuvwxabcdefghijkl");
        let keys = [held("ONE", one, 25), held("OTHER", other, 24)];
        let text = "- abcdefghijklmnopqrstuvwxabcdefghijkl -";
        for size in 1..=text.len() {
            let cleaned = streamed(&keys, text, size);
            assert_eq!(
                cleaned,
                format!("- {}{} -", "z".repeat(12), "y".repeat(24)),
                "{size}"
            );
        }
    }

    #[test]
    fn a_key_that_holds_another_becomes_its_own_stand_in() {
        let (short, long) = ("abcdefghijklmnopqrst", "abcdefghijklmnopqrstuvwx");
        let inside = "xabcdefghijklmnopqrstx";
        let keys = [
            held("SHORT", short, 25),
            held("LONG", long, 24),
            held("AROUND", inside, 23),
            held("END", &long[4..], 22),
        ];
        let text = format!("{long} {short} {inside} {}", &long[4..]);
        let expected = [("y", 24), ("z", 20), ("x", 22), ("w", 20)]
            .map(|(letter, count)| letter.repeat(count))
            .join(" ");
        for size in 1..=text.len() {
            assert_eq!(streamed(&keys, &text, size), expected, "{size}");
        }
    }

    #[test]
    fn without_keys_everything_passes_at_once() {
        let cleaner = KeyCleaner::new(&[]);
        assert_eq!(CleanedStream::new(&cleaner).push(b"made-up"), b"made-up");
    }
}
