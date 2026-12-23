//! The password a server's proxy asks for, so that nothing but that server gets out through it.

use std::fmt::{self, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::sha256::sha256_hex;

/// The user name that goes with the password. A proxy's address has room for both, and some
/// clients leave out a password that comes without a name.
const USER: &str = "halter";

/// The password of one server's proxy. Its `Debug` output leaves it out.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxyPassword(String);

impl ProxyPassword {
    /// The password made of `random`, which the caller draws from a source that nobody can guess.
    pub fn new(random: [u8; 16]) -> ProxyPassword {
        let text = random.iter().fold(String::new(), |mut text, byte| {
            // Writing to a string never fails.
            let _ = write!(text, "{byte:02x}");
            text
        });
        ProxyPassword(text)
    }

    /// The address of the proxy at `port` of the loopback address, as a client takes it from the
    /// proxy variables, with the name and the password in it.
    pub(crate) fn proxy_url(&self, port: u16) -> String {
        format!("http://{USER}:{}@127.0.0.1:{port}", self.0)
    }

    /// The forms the password has in what a client says of its requests: as it is in the proxy's
    /// address, and as it is in a header.
    pub(crate) fn forms(&self) -> [String; 2] {
        [self.0.clone(), self.in_header()]
    }

    fn in_header(&self) -> String {
        STANDARD.encode(format!("{USER}:{}", self.0))
    }

    /// Whether `header`, the value of a `Proxy-Authorization` header, gives this password.
    pub(crate) fn is_given_by(&self, header: &[u8]) -> bool {
        let Some((scheme, given)) = std::str::from_utf8(header)
            .ok()
            .and_then(|header| header.trim().split_once(' '))
        else {
            return false;
        };
        let expected = self.in_header();
        // Hashes take the same time to compare wherever a guess goes wrong.
        scheme.eq_ignore_ascii_case("basic")
            && sha256_hex(given.trim().as_bytes()) == sha256_hex(expected.as_bytes())
    }
}

impl fmt::Debug for ProxyPassword {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ProxyPassword(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password() -> ProxyPassword {
        ProxyPassword::new([0xab; 16])
    }

    #[test]
    fn the_password_in_the_address_is_the_one_the_header_must_give() {
        let url = url::Url::parse(&password().proxy_url(3128)).unwrap();
        assert_eq!(url.host_str(), Some("127.0.0.1"));
        assert_eq!(url.port(), Some(3128));
        let given = format!("{}:{}", url.username(), url.password().unwrap());
        for scheme in ["Basic", "basic"] {
            let header = format!("{scheme} {}", STANDARD.encode(&given));
            assert!(password().is_given_by(header.as_bytes()), "{header}");
        }
    }

    #[test]
    fn any_other_header_is_turned_down() {
        let right = STANDARD.encode(format!("{USER}:{}", "ab".repeat(16)));
        let another = STANDARD.encode(format!("{USER}:{}", "ac".repeat(16)));
        for header in [
            String::new(),
            "Basic".to_owned(),
            "Basic ".to_owned(),
            right.clone(),
            format!("Bearer {right}"),
            format!("Basic {another}"),
            format!("Basic {right}x"),
        ] {
            assert!(!password().is_given_by(header.as_bytes()), "{header}");
        }
        assert!(!password().is_given_by(&[0xff, b' ', 0xff]));
    }

    #[test]
    fn debug_output_leaves_the_password_out() {
        assert_eq!(format!("{:?}", password()), "ProxyPassword(..)");
    }
}
