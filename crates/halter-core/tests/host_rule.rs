//! The proxy's host rule: reading request targets, the allowed and refused hosts, and the
//! address check.

use std::cell::Cell;
use std::io;
use std::net::{IpAddr, SocketAddr};

use halter_core::host_rule::{BadHost, HostProblem, HostReach, HostRule};
use halter_core::network_use::HostRefusal;
use halter_core::public_address::{is_on_a_private_network, is_public};
use halter_core::request_target::{
    CONNECT_PORT, PLAIN_PORT, Target, TargetError, TargetHost, connect_target, plain_target,
};

const PUBLIC: &str = "203.0.113.7";

fn address(text: &str) -> IpAddr {
    text.parse().expect("the test address is valid")
}

fn rule(allowed: &[&str], refused: &[&str]) -> HostRule {
    let owned = |list: &[&str]| list.iter().map(|&host| host.to_owned()).collect::<Vec<_>>();
    HostRule::new(&owned(allowed), &owned(refused)).expect("the test hosts are valid")
}

/// Checks `target` with a lookup that answers `addresses`, and says whether it was called.
async fn check(
    rule: &HostRule,
    target: &Target,
    addresses: &[&str],
) -> (Result<Vec<SocketAddr>, HostRefusal>, bool) {
    let called = Cell::new(false);
    let answer: Vec<IpAddr> = addresses.iter().map(|&text| address(text)).collect();
    let result = rule
        .check(target, |_, _| {
            called.set(true);
            async move { Ok::<_, io::Error>(answer) }
        })
        .await;
    (result, called.get())
}

fn connect(authority: &str) -> Target {
    connect_target(authority).expect("the test target reads")
}

#[tokio::test]
async fn an_allowed_name_on_the_usual_port_reaches_the_address_the_lookup_gave() {
    let (result, called) = check(
        &rule(&["pypi.org"], &[]),
        &connect("pypi.org:443"),
        &[PUBLIC],
    )
    .await;

    assert_eq!(result, Ok(vec![SocketAddr::new(address(PUBLIC), 443)]));
    assert!(called);
}

#[tokio::test]
async fn a_name_on_no_list_is_refused_without_a_lookup() {
    let (result, called) = check(
        &rule(&["pypi.org"], &[]),
        &connect("evil.example:443"),
        &[PUBLIC],
    )
    .await;

    assert_eq!(result, Err(HostRefusal::NotAllowed));
    assert!(!called);
}

#[tokio::test]
async fn a_star_entry_allows_names_under_the_domain_and_not_the_domain_or_a_lookalike() {
    let rule = rule(&["*.pythonhosted.org"], &[]);
    for (target, allowed) in [
        ("files.pythonhosted.org:443", true),
        ("a.b.pythonhosted.org:443", true),
        ("pythonhosted.org:443", false),
        ("evilpythonhosted.org:443", false),
        ("pythonhosted.org.evil.example:443", false),
    ] {
        let (result, _) = check(&rule, &connect(target), &[PUBLIC]).await;
        assert_eq!(result.is_ok(), allowed, "{target}: {result:?}");
    }
}

#[tokio::test]
async fn a_refused_host_wins_over_an_allowed_one() {
    let rule = rule(&["*.example.com"], &["secrets.example.com"]);

    let (result, called) = check(&rule, &connect("secrets.example.com:443"), &[PUBLIC]).await;
    let (other, _) = check(&rule, &connect("docs.example.com:443"), &[PUBLIC]).await;

    assert_eq!(result, Err(HostRefusal::Rule));
    assert!(!called);
    assert!(other.is_ok());
}

#[tokio::test]
async fn a_refused_host_with_a_port_refuses_that_port_only() {
    let rule = rule(&["example.com", "example.com:8443"], &["example.com:8443"]);

    let (on_port, _) = check(&rule, &connect("example.com:8443"), &[PUBLIC]).await;
    let (usual, _) = check(&rule, &connect("example.com:443"), &[PUBLIC]).await;

    assert_eq!(on_port, Err(HostRefusal::Rule));
    assert!(usual.is_ok());
}

#[tokio::test]
async fn another_port_needs_an_entry_that_names_it() {
    let plain = rule(&["example.com"], &[]);
    let with_port = rule(&["example.com:8443"], &[]);

    let (refused, called) = check(&plain, &connect("example.com:8443"), &[PUBLIC]).await;
    let (allowed, _) = check(&with_port, &connect("example.com:8443"), &[PUBLIC]).await;
    let (usual_on_port_entry, _) = check(&with_port, &connect("example.com:443"), &[PUBLIC]).await;

    assert_eq!(refused, Err(HostRefusal::BadForm));
    assert!(!called);
    assert_eq!(allowed, Ok(vec![SocketAddr::new(address(PUBLIC), 8443)]));
    assert_eq!(usual_on_port_entry, Err(HostRefusal::BadForm));
}

#[tokio::test]
async fn a_plain_request_uses_port_80_as_its_usual_port() {
    let rule = rule(&["example.com"], &[]);
    let target = plain_target("http://example.com/simple/").expect("the URL reads");

    let (result, _) = check(&rule, &target, &[PUBLIC]).await;

    assert_eq!(target.usual_port, PLAIN_PORT);
    assert_eq!(
        result,
        Ok(vec![SocketAddr::new(address(PUBLIC), PLAIN_PORT)])
    );
}

#[tokio::test]
async fn a_bare_address_is_refused_unless_an_entry_names_it_and_then_skips_the_check() {
    let named = rule(&["10.0.0.5"], &[]);
    let by_name = rule(&["*.example.com", "intranet.example"], &[]);

    let (refused, _) = check(&by_name, &connect("10.0.0.5:443"), &[]).await;
    let (allowed, called) = check(&named, &connect("10.0.0.5:443"), &[]).await;
    let (other_port, _) = check(&named, &connect("10.0.0.5:22"), &[]).await;

    assert_eq!(refused, Err(HostRefusal::BadForm));
    assert_eq!(allowed, Ok(vec![SocketAddr::new(address("10.0.0.5"), 443)]));
    assert!(!called);
    assert_eq!(other_port, Err(HostRefusal::BadForm));
}

#[tokio::test]
async fn an_address_in_an_odd_form_is_still_an_address() {
    let rule = rule(&["example.com"], &[]);

    let (result, called) = check(&rule, &connect("127.1:443"), &[]).await;

    assert_eq!(
        connect("127.1:443").host,
        TargetHost::Address(address("127.0.0.1"))
    );
    assert_eq!(result, Err(HostRefusal::BadForm));
    assert!(!called);
}

#[tokio::test]
async fn a_name_under_an_allowed_domain_with_any_address_that_is_not_public_is_refused() {
    let rule = rule(&["*.example.com"], &[]);
    for answer in [
        &["127.0.0.1"][..],
        &[PUBLIC, "10.1.2.3"],
        &["::ffff:169.254.169.254"],
    ] {
        let (result, _) = check(&rule, &connect("api.example.com:443"), answer).await;
        assert_eq!(result, Err(HostRefusal::PrivateAddress), "{answer:?}");
    }
}

#[tokio::test]
async fn a_name_allowed_exactly_may_lead_to_this_machine_or_a_private_network() {
    let rule = rule(&["registry.internal:8080", "localhost:3000"], &[]);
    for (target, answer) in [
        ("registry.internal:8080", &["172.18.0.3"][..]),
        ("registry.internal:8080", &["10.1.2.3", PUBLIC]),
        ("registry.internal:8080", &["100.64.0.9"]),
        ("registry.internal:8080", &["fd12:3456::7"]),
        ("registry.internal:8080", &["::ffff:192.168.1.5"]),
        ("localhost:3000", &["127.0.0.1", "::1"]),
    ] {
        let (result, _) = check(&rule, &connect(target), answer).await;
        let port = connect(target).port;
        let all = answer
            .iter()
            .map(|&text| SocketAddr::new(address(text), port));
        assert_eq!(result, Ok(all.collect()), "{target} {answer:?}");
    }
}

#[tokio::test]
async fn a_name_allowed_exactly_never_leads_to_a_link_local_metadata_or_odd_address() {
    let rule = rule(&["registry.internal"], &[]);
    for answer in [
        &["169.254.169.254"][..],
        &["172.18.0.3", "100.100.100.200"],
        &["fd00:ec2::254"],
        &["fd00:ec2::23"],
        &["fd20:ce::254"],
        &["::ffff:100.100.100.200"],
        &["fe80::1"],
        &["0.0.0.0"],
        &["224.0.0.1"],
        &["168.63.129.16"],
    ] {
        let (result, _) = check(&rule, &connect("registry.internal:443"), answer).await;
        assert_eq!(result, Err(HostRefusal::PrivateAddress), "{answer:?}");
    }
}

#[tokio::test]
async fn a_name_allowed_exactly_on_one_port_reaches_a_private_address_only_there() {
    let rule = rule(&["registry.internal:8080", "*.internal"], &[]);

    let (other_port, _) = check(&rule, &connect("registry.internal:443"), &["10.0.0.5"]).await;
    let (named_port, _) = check(&rule, &connect("registry.internal:8080"), &["10.0.0.5"]).await;

    assert_eq!(other_port, Err(HostRefusal::PrivateAddress));
    assert_eq!(
        named_port,
        Ok(vec![SocketAddr::new(address("10.0.0.5"), 8080)])
    );
}

#[tokio::test]
async fn a_lookup_that_fails_or_finds_nothing_refuses_the_name() {
    let rule = rule(&["example.com"], &[]);
    let target = connect("example.com:443");

    let (empty, _) = check(&rule, &target, &[]).await;
    let failed = rule
        .check(&target, |_, _| async {
            Err::<Vec<IpAddr>, _>(io::Error::other("no such host"))
        })
        .await;

    assert_eq!(empty, Err(HostRefusal::LookupFailed));
    assert_eq!(failed, Err(HostRefusal::LookupFailed));
}

#[tokio::test]
async fn the_lookup_gets_the_name_in_its_compared_form_and_the_port() {
    let rule = rule(&["bücher.example"], &[]);
    let asked = Cell::new(None);

    let result = rule
        .check(&connect("BÜCHER.Example.:443"), |name, port| {
            asked.set(Some((name, port)));
            async { Ok::<_, io::Error>(vec![address(PUBLIC)]) }
        })
        .await;

    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        asked.take(),
        Some(("xn--bcher-kva.example".to_owned(), 443))
    );
}

#[tokio::test]
async fn a_name_that_resolves_to_a_refused_address_is_refused() {
    let rule = rule(&["*.example.com"], &[PUBLIC]);

    let (result, _) = check(
        &rule,
        &connect("api.example.com:443"),
        &["198.51.100.1", PUBLIC],
    )
    .await;
    let (other, _) = check(&rule, &connect("api.example.com:443"), &["198.51.100.1"]).await;

    let (mapped, _) = check(
        &rule,
        &connect("api.example.com:443"),
        &["::ffff:203.0.113.7"],
    )
    .await;

    assert_eq!(result, Err(HostRefusal::Rule));
    assert_eq!(mapped, Err(HostRefusal::Rule));
    assert!(other.is_ok());
}

#[test]
fn an_address_is_refused_in_the_ipv6_form_that_reaches_it_too() {
    let rule = rule(&["[::ffff:203.0.113.7]"], &["203.0.113.7"]);
    assert!(rule.refuses(&connect("[::ffff:203.0.113.7]:443")));
    assert!(!rule.refuses(&connect("[::ffff:203.0.113.8]:443")));
}

#[test]
fn a_name_with_an_empty_label_does_not_read() {
    for target in [
        "secrets..example.com:443",
        "..example.com:443",
        ".example.com:443",
        "example.com..:443",
    ] {
        assert_eq!(
            connect_target(target),
            Err(TargetError::NotAHost),
            "{target}"
        );
    }
    assert_eq!(
        plain_target("http://secrets..example.com/"),
        Err(TargetError::NotAHost)
    );
    assert!(HostRule::new(&["a..example.com".to_owned()], &[]).is_err());
}

#[tokio::test]
async fn an_ipv6_entry_in_brackets_allows_that_address() {
    let rule = rule(&["[2001:db8::1]"], &[]);

    let (result, _) = check(&rule, &connect("[2001:db8::1]:443"), &[]).await;

    assert_eq!(
        result,
        Ok(vec![SocketAddr::new(address("2001:db8::1"), 443)])
    );
}

#[test]
fn a_connect_target_needs_a_port_and_no_user_name() {
    assert_eq!(connect_target("example.com"), Err(TargetError::NotAHost));
    assert_eq!(connect_target("example.com:"), Err(TargetError::NotAHost));
    assert_eq!(connect_target("example.com:0"), Err(TargetError::NotAHost));
    assert_eq!(
        connect_target("example.com:+443"),
        Err(TargetError::NotAHost)
    );
    assert_eq!(
        connect_target("example.com:65536"),
        Err(TargetError::NotAHost)
    );
    assert_eq!(
        connect_target("user:pass@example.com:443"),
        Err(TargetError::UserName)
    );
    assert_eq!(connect_target("::1:443"), Err(TargetError::NotAHost));
    assert_eq!(
        connect_target("[::1]:443"),
        Ok(Target {
            host: TargetHost::Address(address("::1")),
            port: 443,
            usual_port: CONNECT_PORT,
        })
    );
}

#[test]
fn a_plain_target_must_be_an_http_url_with_no_user_name() {
    assert_eq!(
        plain_target("https://example.com/"),
        Err(TargetError::NotAHost)
    );
    assert_eq!(plain_target("/simple/"), Err(TargetError::NotAHost));
    assert_eq!(
        plain_target("http://user@example.com/"),
        Err(TargetError::UserName)
    );
    assert_eq!(
        plain_target("http://Example.COM:8080/x"),
        Ok(Target {
            host: TargetHost::Name("example.com".to_owned()),
            port: 8080,
            usual_port: PLAIN_PORT,
        })
    );
}

#[test]
fn a_bad_entry_is_named_by_its_list_and_place() {
    let error = HostRule::new(
        &["pypi.org".to_owned()],
        &["pypi.org".to_owned(), "*.".to_owned()],
    )
    .unwrap_err();

    assert_eq!(
        error,
        BadHost {
            key: "refused_hosts[1]".to_owned()
        }
    );
}

#[test]
fn addresses_off_the_public_internet_are_not_public() {
    for text in [
        "0.1.2.3",
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "100.64.0.1",
        "100.127.255.255",
        "169.254.169.254",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "168.63.129.16",
        "192.0.0.192",
        "::",
        "::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:0:127.0.0.1",
        "::10.0.0.1",
        "64:ff9b::a00:1",
        "64:ff9b:1::1",
        "2002:a00:1::",
        "2001::1",
        "fc00::1",
        "fd00:ec2::254",
        "fe80::1",
        "fec0::1",
        "ff02::1",
    ] {
        assert!(!is_public(address(text)), "{text}");
    }
}

#[test]
fn addresses_on_the_public_internet_are_public() {
    for text in [
        "8.8.8.8",
        "100.63.255.255",
        "100.128.0.1",
        "172.32.0.1",
        "192.0.1.1",
        "203.0.113.7",
        "168.63.129.17",
        "2606:4700::1111",
        "::ffff:8.8.8.8",
        "64:ff9b::808:808",
        "2002:808:808::",
        "2001:4860:4860::8888",
        "2400::1",
        "64::1",
        "2600:ff9b::1",
        "2600:1:1::1",
    ] {
        assert!(is_public(address(text)), "{text}");
    }
}

#[tokio::test]
async fn a_host_allowed_later_is_let_through_unless_a_refused_host_names_it() {
    let mut rule = rule(&[], &["blocked.example"]);
    rule.allow("files.example").unwrap();
    rule.allow("blocked.example").unwrap();

    let (allowed, _) = check(&rule, &connect("files.example:443"), &[PUBLIC]).await;
    let (blocked, _) = check(&rule, &connect("blocked.example:443"), &[PUBLIC]).await;

    assert_eq!(allowed, Ok(vec![SocketAddr::new(address(PUBLIC), 443)]));
    assert_eq!(blocked, Err(HostRefusal::Rule));
}

#[tokio::test]
async fn forgetting_the_hosts_allowed_later_keeps_those_the_lists_allow() {
    let mut rule = rule(&["listed.example"], &[]);
    rule.allow("listed.example").unwrap();
    rule.allow("files.example").unwrap();
    rule.allow_only(&[]);

    let (listed, _) = check(&rule, &connect("listed.example:443"), &[PUBLIC]).await;
    let (later, _) = check(&rule, &connect("files.example:443"), &[PUBLIC]).await;

    assert_eq!(listed, Ok(vec![SocketAddr::new(address(PUBLIC), 443)]));
    assert_eq!(later, Err(HostRefusal::NotAllowed));
}

#[test]
fn a_host_taken_back_is_not_let_through_again_by_an_older_record() {
    let mut rule = rule(&[], &[]);
    let reached = |rule: &HostRule| {
        ["back.example", "kept.example", "left.example"]
            .map(|host| rule.reach_of(host) == HostReach::Whole)
    };
    rule.allow("back.example").unwrap();
    rule.allow("left.example").unwrap();
    rule.take_back("back.example");
    assert_eq!(reached(&rule), [false, false, true]);
    let recorded = ["back.example".to_owned(), "kept.example".to_owned()];

    // As often as the record is read.
    for _ in 0..2 {
        rule.allow_only(&recorded);
        assert_eq!(reached(&rule), [false, true, false]);
    }

    // Only another yes brings it back.
    rule.allow("back.example").unwrap();
    rule.allow_only(&recorded);
    assert_eq!(reached(&rule), [true, true, false]);
}

#[tokio::test]
async fn a_host_allowed_later_never_leads_to_a_private_network() {
    let mut rule = rule(&[], &[]);
    rule.allow("registry.internal").unwrap();

    let (result, _) = check(&rule, &connect("registry.internal:443"), &["10.0.0.5"]).await;

    assert_eq!(result, Err(HostRefusal::PrivateAddress));
}

#[tokio::test]
async fn a_public_host_is_reached_only_at_public_addresses() {
    let rule = rule(&["pypi.org"], &["refused.example"])
        .with_public_hosts(
            &["registry.example", "*.cdn.example", "refused.example"].map(str::to_owned),
        )
        .unwrap();
    for (target, address, reached) in [
        ("registry.example:443", PUBLIC, Ok(())),
        ("files.cdn.example:443", PUBLIC, Ok(())),
        ("pypi.org:443", PUBLIC, Ok(())),
        (
            "registry.example:443",
            "10.0.0.7",
            Err(HostRefusal::PrivateAddress),
        ),
        (
            "registry.example:443",
            "127.0.0.1",
            Err(HostRefusal::PrivateAddress),
        ),
        ("refused.example:443", PUBLIC, Err(HostRefusal::Rule)),
        ("other.example:443", PUBLIC, Err(HostRefusal::NotAllowed)),
    ] {
        let (result, _) = check(&rule, &connect(target), &[address]).await;
        assert_eq!(result.map(|_| ()), reached, "{target} at {address}");
    }
}

#[test]
fn a_private_address_is_no_public_host() {
    let with = |host: &str| rule(&[], &[]).with_public_hosts(&[PUBLIC.to_owned(), host.to_owned()]);
    for host in ["10.0.0.7", "127.0.0.1:8080", "[::ffff:10.0.0.7]", "*."] {
        let error = with(host).unwrap_err();
        assert_eq!(error.key, "public_hosts[1]", "{host}");
    }
    assert!(with("[2606:4700::1111]:8443").is_ok());
}

#[test]
fn this_machine_and_private_networks_are_told_apart_from_other_addresses() {
    for text in [
        "127.0.0.1",
        "127.8.8.8",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "100.64.0.1",
        "100.127.255.255",
        "::1",
        "fc00::1",
        "fdff::1",
        "::ffff:10.0.0.1",
        "::ffff:127.0.0.1",
    ] {
        assert!(is_on_a_private_network(address(text)), "{text}");
    }
    for text in [
        "100.100.100.200",
        "::ffff:100.100.100.200",
        "fd00:ec2::254",
        "fd00:ec2::23",
        "fd20:ce::254",
        "169.254.169.254",
        "fe80::1",
        "0.0.0.0",
        "::",
        "0.1.2.3",
        "224.0.0.1",
        "240.0.0.1",
        "100.63.255.255",
        "100.128.0.1",
        "172.32.0.1",
        "168.63.129.16",
        "192.0.0.192",
        "8.8.8.8",
        "fe00::1",
        "ff02::1",
    ] {
        assert!(!is_on_a_private_network(address(text)), "{text}");
    }
}

#[tokio::test]
async fn every_name_under_a_domain_is_never_allowed_later() {
    let mut rule = rule(&[], &[]);

    assert!(rule.allow("*.example").is_err());
    assert!(rule.allow("not a host").is_err());

    let (result, _) = check(&rule, &connect("files.example:443"), &[PUBLIC]).await;
    assert_eq!(result, Err(HostRefusal::NotAllowed));
}

#[test]
fn a_typed_host_comes_back_in_its_one_form_or_with_what_is_wrong() {
    let refused = [
        "uploads.example",
        "*.ads.example",
        "ports.example:8080",
        "9.9.9.9",
    ];
    let rule = rule(&[], &refused);
    for (text, read) in [
        ("PyPI.org", Ok("pypi.org")),
        ("pypi.org.:8443", Ok("pypi.org:8443")),
        ("bücher.example", Ok("xn--bcher-kva.example")),
        (PUBLIC, Ok(PUBLIC)),
        ("[2606:4700:0::1111]:8443", Ok("[2606:4700::1111]:8443")),
        ("ads.example", Ok("ads.example")),
        ("ports.example", Ok("ports.example")),
        ("ports.example:9090", Ok("ports.example:9090")),
        ("", Err(HostProblem::NotAHost)),
        ("https://pypi.org", Err(HostProblem::NotAHost)),
        ("pypi.org:0", Err(HostProblem::NotAHost)),
        ("*.pypi.org", Err(HostProblem::EveryNameUnder)),
        ("%2A.pypi.org", Err(HostProblem::NotAHost)),
        ("%2A.pypi.org:8443", Err(HostProblem::NotAHost)),
        ("\u{ff0a}.pypi.org", Err(HostProblem::NotAHost)),
        ("*\u{3002}pypi.org", Err(HostProblem::NotAHost)),
        ("192.168.1.4", Err(HostProblem::PrivateAddress)),
        ("127.0.0.1:8080", Err(HostProblem::PrivateAddress)),
        ("uploads.example", Err(HostProblem::Refused)),
        ("uploads.example:8443", Err(HostProblem::Refused)),
        ("a.ads.example", Err(HostProblem::Refused)),
        ("ports.example:8080", Err(HostProblem::Refused)),
        ("[64:ff9b::909:909]", Err(HostProblem::Refused)),
    ] {
        let read = read.map(str::to_owned);
        assert_eq!(rule.read_new_host(text), read, "{text:?}");
        if let Ok(host) = read {
            assert_eq!(rule.read_new_host(&host), Ok(host.clone()), "read again");
        }
    }
}

#[test]
fn what_a_rule_lets_through_of_a_host_counts_every_entry_that_covers_it() {
    let mut rule = rule(
        &["*.cdn.example", "tls.example:443", "PyPI.org"],
        &[
            "bad.cdn.example",
            "*.dark.cdn.example",
            "*.part.cdn.example:80",
            "pypi.org:80",
        ],
    )
    .with_public_hosts(&["api.example:8443".to_owned()])
    .unwrap();
    rule.allow("asked.example").unwrap();
    for (host, reach) in [
        ("a.cdn.example", HostReach::Whole),
        ("*.cdn.example", HostReach::Whole),
        ("*.eu.cdn.example", HostReach::Whole),
        ("cdn.example", HostReach::Nothing),
        ("a.cdn.example:8443", HostReach::Nothing),
        ("bad.cdn.example", HostReach::Nothing),
        ("*.dark.cdn.example", HostReach::Nothing),
        ("*.part.cdn.example:80", HostReach::Nothing),
        ("*.part.cdn.example:443", HostReach::Whole),
        ("tls.example", HostReach::SomePorts),
        ("tls.example:443", HostReach::Whole),
        ("*.tls.example", HostReach::Nothing),
        ("pypi.org", HostReach::SomePorts),
        ("api.example:8443", HostReach::Whole),
        ("api.example", HostReach::Nothing),
        ("asked.example", HostReach::Whole),
        ("https://pypi.org", HostReach::Nothing),
    ] {
        assert_eq!(rule.reach_of(host), reach, "{host}");
    }
}
