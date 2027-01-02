//! Stand-ins for keys, and the one place of a request where a stand-in becomes the key.

use std::io;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use halter_core::held_key::{HeldKey, LoginHeader};
use halter_core::proxy::certificates::random_bytes;
use halter_core::stand_in::{FEWEST_CHARACTERS, FEWEST_DRAWN, NoStandIn, draw_stand_in};

/// A made-up key with a known start, all three kinds of characters and two that are none of them.
const KEY: &str = "npm_aB3dE5fG7hJ9kL-mN0pQ_2rS4tU";

/// A random source that gives `bytes` one after another, over and over.
fn giving(bytes: impl IntoIterator<Item = u8>) -> impl FnMut(&mut [u8]) -> io::Result<()> {
    let mut bytes = bytes.into_iter().collect::<Vec<_>>().into_iter().cycle();
    move |wanted| {
        wanted.fill_with(|| bytes.next().expect("a source has bytes"));
        Ok(())
    }
}

fn held(header: LoginHeader) -> HeldKey {
    HeldKey::new("NPM_TOKEN", KEY, header, giving(0..=255)).expect("the key can have a stand-in")
}

fn basic(login: &str) -> String {
    format!("Basic {}", STANDARD.encode(login))
}

/// What `held` makes of a request's headers, with whether it filled the key in.
fn after_filling(held: &HeldKey, headers: &[(&str, &str)]) -> (bool, Vec<(String, String)>) {
    let mut headers: Vec<_> = headers
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.as_bytes().to_vec()))
        .collect();
    let filled = held.fill_in(&mut headers);
    let as_text = |value| String::from_utf8(value).expect("the headers are text");
    let headers = headers
        .into_iter()
        .map(|(name, value)| (name, as_text(value)));
    (filled, headers.collect())
}

/// What becomes of `value` in an `Authorization` header, or none when the key isn't filled in.
fn filled(held: &HeldKey, value: &str) -> Option<String> {
    let (filled, mut headers) = after_filling(held, &[("Authorization", value)]);
    let (_, after) = headers.remove(0);
    if !filled {
        assert_eq!(after, value);
    }
    filled.then_some(after)
}

#[test]
fn a_stand_in_has_the_length_the_start_and_the_kinds_of_characters_of_the_key() {
    let stand_in = draw_stand_in(KEY, giving((0..=255).rev())).unwrap();
    assert_ne!(stand_in, KEY);
    assert_eq!(stand_in.len(), KEY.len());
    assert!(stand_in.starts_with("npm_"), "{stand_in}");
    for (drawn, real) in stand_in.chars().zip(KEY.chars()) {
        let same_kind = if real.is_ascii_alphanumeric() {
            drawn.is_ascii_lowercase() == real.is_ascii_lowercase()
                && drawn.is_ascii_uppercase() == real.is_ascii_uppercase()
                && drawn.is_ascii_digit() == real.is_ascii_digit()
        } else {
            drawn == real
        };
        assert!(same_kind, "{real} became {drawn}");
    }
}

#[test]
fn each_character_comes_from_its_own_random_byte_and_may_be_the_keys_own() {
    let stand_in = draw_stand_in("aaaaaaaaaaBBBBBBBBBB0000000000", giving(0..=255)).unwrap();
    assert_eq!(stand_in, "abcdefghijKLMNOPQRST0123456789");
}

#[test]
fn a_random_byte_past_the_last_whole_round_is_drawn_again() {
    let letters = "a".repeat(FEWEST_CHARACTERS);
    let last_letter = draw_stand_in(&letters, giving([234, 255, 233])).unwrap();
    assert_eq!(last_letter, "z".repeat(FEWEST_CHARACTERS));
    let digits = "0".repeat(FEWEST_CHARACTERS);
    let last_digit = draw_stand_in(&digits, giving([250, 255, 249])).unwrap();
    assert_eq!(last_digit, "9".repeat(FEWEST_CHARACTERS));
}

#[test]
fn a_stand_in_that_equals_the_key_is_drawn_again() {
    let key = "a".repeat(FEWEST_CHARACTERS);
    let own_bytes = vec![0_u8; FEWEST_CHARACTERS];
    let next_bytes = vec![1_u8; FEWEST_CHARACTERS];
    let stand_in = draw_stand_in(&key, giving([own_bytes, next_bytes].concat())).unwrap();
    assert_eq!(stand_in, "b".repeat(FEWEST_CHARACTERS));
}

#[test]
fn the_random_source_of_the_system_gives_another_stand_in_each_time() {
    let drawn = || draw_stand_in(KEY, random_bytes).unwrap();
    assert_ne!(drawn(), drawn());
}

#[test]
fn a_key_needs_enough_characters_after_its_known_start_and_enough_that_are_drawn() {
    let letters = |count| "a".repeat(count);
    let dashes = "-".repeat(FEWEST_CHARACTERS - FEWEST_DRAWN);
    for key in [
        letters(FEWEST_CHARACTERS),
        format!("glpat-{}{dashes}", letters(FEWEST_DRAWN)),
    ] {
        assert!(draw_stand_in(&key, giving(0..=255)).is_ok(), "{key}");
    }
    for key in [
        letters(FEWEST_CHARACTERS - 1),
        format!("npm_{}", letters(FEWEST_CHARACTERS - 1)),
        format!("sk-ant-api03-{}", letters(FEWEST_CHARACTERS - 1)),
        format!("{}{dashes}-", letters(FEWEST_DRAWN - 1)),
    ] {
        let refused = draw_stand_in(&key, giving(0..=255));
        assert!(matches!(refused, Err(NoStandIn::TooShort)), "{key}");
    }
}

#[test]
fn a_key_that_is_not_one_plain_word_has_no_stand_in() {
    let word = "a".repeat(FEWEST_CHARACTERS);
    for key in [
        format!("{word} {word}"),
        format!("{word}\r\nX-Made-Up: 1"),
        format!("{word}\u{e9}"),
        format!("{word}\u{7f}"),
    ] {
        let refused = draw_stand_in(&key, giving(0..=255));
        assert!(matches!(refused, Err(NoStandIn::NotOneWord)), "{key:?}");
    }
}

#[test]
fn a_random_source_that_fails_gives_no_stand_in() {
    let refused = draw_stand_in(KEY, |_| Err(io::ErrorKind::Other.into()));
    assert!(matches!(refused, Err(NoStandIn::NoRandom(_))));
}

#[test]
fn the_key_is_filled_in_as_a_whole_value_after_one_word_and_in_a_basic_login() {
    let held = held(LoginHeader::AnyUsual);
    let stand_in = held.stand_in();
    assert_eq!(filled(&held, stand_in).unwrap(), KEY);
    for word in ["Bearer", "token", "Basic"] {
        assert_eq!(
            filled(&held, &format!("{word} {stand_in}")).unwrap(),
            format!("{word} {KEY}")
        );
    }
    assert_eq!(
        filled(&held, &format!("Bearer  {stand_in}")).unwrap(),
        format!("Bearer {KEY}")
    );
    assert_eq!(
        filled(&held, &basic(&format!("x-access-token:{stand_in}"))).unwrap(),
        basic(&format!("x-access-token:{KEY}"))
    );
    assert_eq!(
        filled(&held, &basic(&format!("{stand_in}:x"))).unwrap(),
        basic(&format!("{KEY}:x"))
    );
}

#[test]
fn the_key_is_filled_in_nowhere_else_in_a_login_header() {
    let held = held(LoginHeader::AnyUsual);
    let stand_in = held.stand_in();
    for value in [
        format!("Bearer {stand_in}x"),
        format!("Bearer x{stand_in}"),
        format!("{stand_in} x"),
        format!("Digest username=x {stand_in}"),
        format!("token={stand_in}"),
        basic(stand_in),
        basic(&format!("x:y{stand_in}")),
        basic(&format!("x:{stand_in}:y")),
        format!("Bearer {}", STANDARD.encode(format!("x:{stand_in}"))),
        format!("Bearer {KEY}"),
    ] {
        assert_eq!(filled(&held, &value), None, "{value}");
    }
}

#[test]
fn a_key_with_a_named_header_is_filled_in_there_only() {
    let held = held(LoginHeader::Named("X-Shop-Key".to_owned()));
    let stand_in = held.stand_in();
    let (was_filled, headers) = after_filling(
        &held,
        &[("Authorization", stand_in), ("x-shop-key", stand_in)],
    );
    assert!(was_filled);
    assert_eq!(headers[0].1, stand_in);
    assert_eq!(headers[1].1, KEY);
}

#[test]
fn a_key_without_a_named_header_is_filled_in_the_usual_ones_only() {
    let held = held(LoginHeader::AnyUsual);
    for usual in [
        "Authorization",
        "X-Api-Key",
        "Api-Key",
        "apikey",
        "x-goog-api-key",
        "X-Auth-Token",
        "X-Vault-Token",
        "PRIVATE-TOKEN",
        "JOB-TOKEN",
    ] {
        let (was_filled, headers) = after_filling(&held, &[(usual, held.stand_in())]);
        assert!(was_filled, "{usual}");
        assert_eq!(headers[0].1, KEY);
    }
    for other in ["Cookie", "User-Agent", "Referer", "X-Shop-Key"] {
        let (was_filled, headers) = after_filling(&held, &[(other, held.stand_in())]);
        assert!(!was_filled, "{other}");
        assert_eq!(headers[0].1, held.stand_in());
    }
}

#[test]
fn only_the_first_place_of_a_request_gets_the_key() {
    let held = held(LoginHeader::AnyUsual);
    let stand_in = held.stand_in();
    let (was_filled, headers) = after_filling(
        &held,
        &[
            ("Authorization", "Bearer made-up"),
            ("X-Api-Key", stand_in),
            ("Authorization", stand_in),
        ],
    );
    assert!(was_filled);
    assert_eq!(headers[0].1, "Bearer made-up");
    assert_eq!(headers[1].1, KEY);
    assert_eq!(headers[2].1, stand_in);
}

#[test]
fn debug_output_shows_neither_the_key_nor_the_stand_in() {
    let held = held(LoginHeader::AnyUsual);
    let shown = format!("{held:?}");
    assert_eq!(held.name(), "NPM_TOKEN");
    assert!(shown.contains(held.name()), "{shown}");
    assert!(!shown.contains(KEY), "{shown}");
    assert!(!shown.contains(held.stand_in()), "{shown}");
}
