//! Which requests are those of `git push`.

/// What Git calls the program that takes a push, in the address of each request of one.
const TAKES_A_PUSH: &[u8] = b"git-receive-pack";

/// How often an address may be percent-encoded on top of itself. One that is encoded more often counts
/// as that of a push, since no real one is and each more costs the proxy a pass over the address.
const MOST_ENCODINGS: usize = 8;

/// Whether the request for `target`, a path with its query, is one that `git push` sends. It is found
/// in every way to write an address that a server could take for the same.
pub(crate) fn is_of_a_push(target: &str) -> bool {
    let mut target = target.as_bytes().to_vec();
    for _ in 0..MOST_ENCODINGS {
        let decoded = percent_decoded(&target);
        if decoded == target {
            return names_the_program(&target);
        }
        target = decoded;
    }
    true
}

fn names_the_program(target: &[u8]) -> bool {
    target
        .split(|byte| b"/\\?&=;#".contains(byte))
        .any(|part| part.trim_ascii().eq_ignore_ascii_case(TAKES_A_PUSH))
}

/// `text` with each `%XX` turned into its byte. A `%` with no two hex digits behind it stays.
fn percent_decoded(text: &[u8]) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&first, after)) = rest.split_first() {
        let byte = after
            .get(..2)
            .filter(|digits| first == b'%' && digits.iter().all(u8::is_ascii_hexdigit))
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        decoded.push(byte.unwrap_or(first));
        rest = if byte.is_some() { &after[2..] } else { after };
    }
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_requests_of_a_push_are_found_however_they_are_written() {
        for target in [
            "/you/app.git/info/refs?service=git-receive-pack",
            "/you/app.git/git-receive-pack",
            "/you/app/git-receive-pack/",
            "/you/app.git/git%2Dreceive%2dpack",
            "/you/app.git/git%252Dreceive-pack",
            "/you/app.git%2Fgit-receive-pack",
            "/you/app.git\\git-receive-pack",
            "/you/app.git/GIT-RECEIVE-PACK?x=1",
            "/you/app.git/git-receive-pack;x",
            "/you/app.git/git-receive-pack%20",
            "/you/app/%2525252525252525",
            "/you/app.git/info/refs?x=%zz&service=git-receive-pack&y=2",
        ] {
            assert!(is_of_a_push(target), "{target}");
        }
    }

    #[test]
    fn a_fetch_and_a_file_about_pushes_are_no_push() {
        for target in [
            "/",
            "/you/app.git/info/refs?service=git-upload-pack",
            "/you/app.git/git-upload-pack",
            "/repos/git/git/contents/Documentation/git-receive-pack.adoc",
            "/search?q=about-git-receive-pack",
            "/you/app/%",
            "/you/app/%252525252525",
            "/you/app/%2",
        ] {
            assert!(!is_of_a_push(target), "{target}");
        }
    }
}
