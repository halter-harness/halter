//! What git and a server say to each other in a push over HTTPS: the branches that the server has, the
//! order to move one, and the server's report.

use std::collections::BTreeMap;

use halter_core::push::push_server::{PushOrder, Pushed};

/// The id that stands for no commit.
const NOTHING: &str = "0000000000000000000000000000000000000000";

/// What a server that takes pushes says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    /// The commit that each branch is at.
    pub(crate) branches: BTreeMap<String, String>,
    /// Whether it says how a push ended, in the form that [`read_report`] takes.
    pub(crate) reports: bool,
}

/// The next line of `bytes`, or none for the mark between two parts, and what comes after it.
fn next_line(bytes: &[u8]) -> Option<(Option<&[u8]>, &[u8])> {
    let (digits, rest) = bytes.split_at_checked(4)?;
    let digits = str::from_utf8(digits).ok()?;
    let length = usize::from_str_radix(digits, 16).ok()?;
    // 1 and 2 are marks of a later version, which is not asked for.
    match length {
        0 => Some((None, rest)),
        1..4 => None,
        _ => {
            let (line, rest) = rest.split_at_checked(length - 4)?;
            Some((Some(line), rest))
        }
    }
}

/// The lines of `bytes` with the marks left out, or none when they don't end with a whole one.
fn lines(mut bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let mut lines = Vec::new();
    while !bytes.is_empty() {
        let (line, rest) = next_line(bytes)?;
        lines.extend(line);
        bytes = rest;
    }
    Some(lines)
}

/// Reads the answer to a request for the server's branches. None when it is not one.
pub(crate) fn read_offer(bytes: &[u8]) -> Option<Offer> {
    let lines = lines(bytes)?;
    let mut lines = lines.into_iter();
    (lines.next()?.trim_ascii_end() == b"# service=git-receive-pack").then_some(())?;
    let mut branches = BTreeMap::new();
    let mut reports = false;
    for (at, line) in lines.enumerate() {
        let mut parts = line.splitn(2, |byte| *byte == 0);
        let reference = str::from_utf8(parts.next()?.trim_ascii_end());
        if at == 0 {
            let offered = String::from_utf8_lossy(parts.next()?);
            let offers = |what: &str| offered.split_ascii_whitespace().any(|word| word == what);
            reports = offers("report-status") && offers("side-band-64k");
        }
        // A name in another encoding is none that the push can be about.
        let Ok(reference) = reference else {
            continue;
        };
        let (id, name) = reference.split_once(' ')?;
        if let Some(branch) = name.strip_prefix("refs/heads/") {
            branches.insert(branch.to_owned(), id.to_owned());
        }
    }
    Some(Offer { branches, reports })
}

/// The bytes that ask a server to do what `order` says.
pub(crate) fn order_bytes(order: &PushOrder) -> Vec<u8> {
    let PushOrder {
        branch,
        from,
        to,
        pack,
        ..
    } = order;
    let from = from.as_deref().unwrap_or(NOTHING);
    let version = env!("CARGO_PKG_VERSION");
    let line = format!(
        "{from} {to} refs/heads/{branch}\0report-status side-band-64k agent=halter/{version}\n"
    );
    let mut bytes = format!("{:04x}{line}0000", line.len() + 4).into_bytes();
    bytes.extend_from_slice(pack);
    bytes
}

/// How the push of `branch` ended, from the server's report in `bytes`. A report that is cut off or
/// can't be read says nothing, so the branch may have moved.
pub(crate) fn read_report(bytes: &[u8], branch: &str) -> Pushed {
    let unclear = || Pushed::NoAnswer {
        why: "GitHub's answer to the push can't be read.".to_owned(),
    };
    let Some(parts) = lines(bytes) else {
        return unclear();
    };
    let mut report = Vec::new();
    let mut told = Vec::new();
    for part in parts {
        match part.split_first() {
            Some((1, said)) => report.extend_from_slice(said),
            // For a person who watches: progress, and why a check of the server's says no.
            Some((2, said)) => told.extend_from_slice(said),
            // The server gave up part way.
            Some(_) | None => return unclear(),
        }
    }
    let Some(report) = lines(&report) else {
        return unclear();
    };
    let report: Vec<_> = report.into_iter().map(String::from_utf8_lossy).collect();
    let refused = |why: &str| Pushed::Refused {
        why: format!("It said: {}.{}", shortened(why), told_besides(&told)),
    };
    let reference = format!("refs/heads/{branch}");
    for line in &report {
        let line = line.trim_ascii_end();
        if let Some(problem) = line.strip_prefix("unpack ")
            && problem != "ok"
        {
            return refused(problem);
        }
        if line.strip_prefix("ok ") == Some(&*reference) {
            return Pushed::Done;
        }
        if let Some(why) = line
            .strip_prefix("ng ")
            .and_then(|line| line.strip_prefix(&*reference))
        {
            return refused(why.trim_ascii_start());
        }
    }
    unclear()
}

/// The lines of `told`, the text beside a report, that tell of an error, as a sentence. It is empty when
/// there is none.
fn told_besides(told: &[u8]) -> String {
    let told = String::from_utf8_lossy(told);
    // A line of progress is written over, so its end is no line's end.
    let lines = told.split(['\n', '\r']).map(str::trim);
    let errors: Vec<&str> = lines.filter(|line| line.starts_with("error")).collect();
    if errors.is_empty() {
        return String::new();
    }
    let errors: String = errors.join(" ").chars().take(600).collect();
    format!(" It also said: {errors}")
}

/// The start of what a server said, on one line.
fn shortened(said: &str) -> String {
    let plain = said.chars().filter(|character| !character.is_control());
    plain.take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "1111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222";

    fn line(text: &str) -> String {
        format!("{:04x}{text}", text.len() + 4)
    }

    fn offer(lines: &[&str]) -> Option<Offer> {
        let lines: String = lines.iter().map(|text| line(text)).collect();
        let first = line("# service=git-receive-pack\n");
        read_offer(format!("{first}0000{lines}0000").as_bytes())
    }

    /// A report whose lines are `said`, as the server sends it.
    fn report(said: &[&str]) -> Vec<u8> {
        let inside: String = said.iter().map(|text| line(text)).collect();
        format!("{}0000", line(&format!("\u{1}{inside}0000"))).into_bytes()
    }

    #[test]
    fn an_offer_names_the_branches_and_nothing_else() {
        let first = format!("{OLD} refs/heads/main\0report-status side-band-64k ofs-delta\n");
        let offered = offer(&[
            &first,
            &format!("{NEW} refs/heads/sam/fix\n"),
            &format!("{NEW} refs/tags/v1\n"),
        ]);
        let offered = offered.unwrap();
        let branches = [("main", OLD), ("sam/fix", NEW)];
        let branches = branches.map(|(name, id)| (name.to_owned(), id.to_owned()));
        assert_eq!(offered.branches, BTreeMap::from(branches));
        assert!(offered.reports);
    }

    #[test]
    fn an_empty_repository_offers_no_branch() {
        let offered = offer(&[&format!("{NOTHING} capabilities^{{}}\0report-status\n")]);
        let offered = offered.unwrap();
        assert_eq!(offered.branches.len(), 0);
        assert!(!offered.reports);
        let others = offer(&[&format!("{OLD} refs/heads/main\0ofs-delta delete-refs\n")]);
        assert!(!others.unwrap().reports);
    }

    #[test]
    fn what_is_no_offer_is_not_read_as_one() {
        for bytes in [
            "",
            "<html>",
            "0000",
            "0003",
            "00ff# service=git-receive-pack\n",
        ] {
            assert_eq!(read_offer(bytes.as_bytes()), None, "{bytes}");
        }
    }

    #[test]
    fn a_report_says_how_the_push_ended() {
        let ended = |said: &[&str]| read_report(&report(said), "sam/fix");
        assert_eq!(
            ended(&["unpack ok\n", "ok refs/heads/sam/fix\n"]),
            Pushed::Done
        );
        let refused = |why: &str| Pushed::Refused {
            why: format!("It said: {why}."),
        };
        let locked = "ng refs/heads/sam/fix protected branch\u{7} hook declined\n";
        assert_eq!(
            ended(&["unpack ok\n", locked]),
            refused("protected branch hook declined")
        );
        assert_eq!(
            ended(&[
                "unpack index-pack failed\n",
                "ng refs/heads/sam/fix unpacker error\n"
            ]),
            refused("index-pack failed")
        );
    }

    #[test]
    fn a_refusal_brings_the_errors_that_stand_beside_the_report() {
        let beside = line("\u{2}Resolving deltas: 100%\rdone.\nerror: GH008: Your push names ");
        let more = line("\u{2}unknown Git LFS objects\n\nhint: see the docs\n");
        let said = report(&[
            "unpack ok\n",
            "ng refs/heads/fix pre-receive hook declined\n",
        ]);
        let bytes = [beside.into_bytes(), more.into_bytes(), said].concat();
        let Pushed::Refused { why } = read_report(&bytes, "fix") else {
            panic!("it was refused");
        };
        assert_eq!(
            why,
            "It said: pre-receive hook declined. It also said: error: GH008: Your push names \
             unknown Git LFS objects"
        );
    }

    #[test]
    fn a_report_that_is_no_whole_one_leaves_it_open() {
        let whole = report(&["unpack ok\n", "ok refs/heads/sam/fix\n"]);
        let cut_off = &whole[..whole.len() - 8];
        let gave_up = line("\u{3}out of memory");
        let of_another = report(&["unpack ok\n", "ok refs/heads/sam/fix-2\n"]);
        for bytes in [cut_off, b"", gave_up.as_bytes(), &of_another] {
            let ended = read_report(bytes, "sam/fix");
            assert!(matches!(ended, Pushed::NoAnswer { .. }), "{ended:?}");
        }
    }
}
