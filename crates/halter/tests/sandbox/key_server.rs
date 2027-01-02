//! Commands that log in with a stand-in at a real encrypted server on this machine: what the
//! command holds, what the server gets, and what is refused.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::net::Ipv4Addr;
use std::sync::Arc;

use halter_core::clock::{Clock, SystemClock};
use halter_core::event::{EndReason, Entry};
use halter_core::grant_use::GrantUse;
use halter_core::held_key::LoginHeader;
use halter_core::key_filler::KeyFilling;
use halter_core::key_reach::KeyRule;
use halter_core::key_server::KeyServer;
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::network_use::KeyRequests;
use halter_core::policy::Policy;
use halter_core::proxy::certificates::{
    CertificateAuthority, TrustedServers, UsualCertificates, random_bytes,
};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, open};
use halter_core::when_asked::WhenAsked;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::PrivateKeyDer;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;

use crate::failed_snapshot::TOKEN;
use crate::host_question::{Scratch, done, prompt_end, reply, send};
use crate::support::while_it_goes_on;

const KEY: &str = "SHOP_KEY";

/// What a session fills in keys with that trusts servers signed by `certificate`, or none when that
/// is empty.
pub(crate) fn filling(certificate: &str) -> KeyFilling {
    let authority = CertificateAuthority::new(SystemClock.now()).expect("an authority can be made");
    let trusted = if certificate.is_empty() {
        authority.certificate()
    } else {
        certificate
    };
    KeyFilling {
        trusted: TrustedServers::signed_by(trusted, SystemClock).expect("the certificate is valid"),
        authority,
        usual_certificates: UsualCertificates::default(),
        random: Arc::new(random_bytes),
    }
}

/// A server called `localhost` with a certificate of its own, that answers each request and tells
/// its first lines. It stops when this is dropped.
struct Server {
    name: String,
    certificate: String,
    requests: mpsc::UnboundedReceiver<String>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start() -> Server {
        let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
            .expect("a certificate can be made");
        let key = PrivateKeyDer::try_from(made.signing_key.serialize_der())
            .expect("the library reads its own key");
        let config =
            rustls::ServerConfig::builder_with_provider(aws_lc_rs::default_provider().into())
                .with_safe_default_protocol_versions()
                .expect("the versions are known")
                .with_no_client_auth()
                .with_single_cert(vec![made.cert.der().clone()], key)
                .expect("the key is the certificate's");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("a loopback port is free");
        let port = listener
            .local_addr()
            .expect("the listener has an address")
            .port();
        let (told, requests) = mpsc::unbounded_channel();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Ok(mut stream) = acceptor.accept(stream).await else {
                    continue;
                };
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    match stream.read_u8().await {
                        Ok(byte) => request.push(byte),
                        Err(_) => break,
                    }
                }
                // Nobody may be listening any more.
                let _ = told.send(String::from_utf8_lossy(&request).into_owned());
                let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nserved";
                let _ = stream.write_all(answer).await;
                let _ = stream.shutdown().await;
            }
        });
        Server {
            name: format!("localhost:{port}"),
            certificate: made.cert.pem(),
            requests,
            task,
        }
    }

    /// The requests that have come so far.
    fn requests(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.requests.try_recv().ok()).collect()
    }
}

/// A call of `command` that lists the key as `entry` says.
fn call(command: &str, entry: &str) -> Result<ModelReply, ModelFailure> {
    let input = json!({"command": command, "grants": [entry]});
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input,
    };
    reply(StopReason::ToolUse, vec![call])
}

/// What the model is told of `command`, with the key listed as `entry`, in a session in which the
/// user's policy gives the key the servers `named`.
async fn told_of(
    scratch: &Scratch,
    server: &Server,
    (command, entry): (&str, &str),
    when_asked: WhenAsked,
    named: &[&str],
) -> String {
    let rules: BTreeMap<String, KeyRule> = if named.is_empty() {
        BTreeMap::new()
    } else {
        let servers = named
            .iter()
            .map(|name| KeyServer::read(name).expect("the server is valid"));
        let rule = KeyRule {
            servers: servers.collect(),
            header: LoginHeader::AnyUsual,
        };
        BTreeMap::from([(KEY.to_owned(), rule)])
    };
    let mut setup = scratch.setup(Policy::default());
    setup.when_asked = when_asked;
    setup.os_sandbox = setup.os_sandbox.map(|sandbox| {
        sandbox
            .granting(
                &[KEY.to_owned()],
                [(OsString::from(KEY), OsString::from(TOKEN))],
                &BTreeMap::from([(KEY.to_owned(), GrantUse::Free)]),
                &[],
            )
            .and_then(|sandbox| {
                sandbox.giving_stand_ins(&rules, &[], || Ok(filling(&server.certificate)))
            })
            .expect("the key can have a stand-in")
    });
    let model = ScriptedModel::new(vec![call(command, entry), done()]);
    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("look at the orders".to_owned())).await;
    assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    let results = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { output, .. } => Some(output),
            _ => None,
        });
    results.collect()
}

/// A request to `path` at `server` that logs in with what the variable holds.
fn log_in(server: &Server, path: &str) -> String {
    // Programs leave the proxy out for `localhost`, so curl is told to use it for that too.
    format!(
        "curl -sS --noproxy '' -H \"Authorization: Bearer $SHOP_KEY\" https://{}{path}",
        server.name
    )
}

#[tokio::test]
async fn a_command_logs_in_with_its_key_and_never_holds_it() {
    while_it_goes_on(async {
        let mut server = Server::start().await;
        let scratch = Scratch::new();
        let command = format!(
            "env > environment; (echo mine > \"$SSL_CERT_FILE\") 2>/dev/null && echo changed it; {}",
            log_in(&server, "/orders")
        );
        let named = server.name.clone();
        let told = told_of(
            &scratch,
            &server,
            (&command, KEY),
            WhenAsked::Ask,
            &[&named],
        )
        .await;

        assert!(told.contains("served"), "{told}");
        assert!(!told.contains("changed it"), "{told}");
        let requests = server.requests();
        assert_eq!(requests.len(), 1, "{requests:?}");
        let login = format!("bearer {TOKEN}\r\n");
        assert!(requests[0].to_lowercase().contains(&login), "{requests:?}");

        let environment = fs::read_to_string(scratch.0.join("work/environment"))
            .expect("the command wrote its environment");
        assert!(environment.contains("\nSHOP_KEY="), "{environment}");
        assert!(!environment.contains(TOKEN), "{environment}");
    })
    .await;
}

#[tokio::test]
async fn the_record_says_what_a_command_asked_of_its_keys_server_and_holds_no_secret_of_the_address()
 {
    while_it_goes_on(async {
        let server = Server::start().await;
        let scratch = Scratch::new();
        let long = "a".repeat(300);
        let command = [
            log_in(&server, "/orders?card=made-up-card-4930"),
            log_in(&server, "/orders"),
            // The key itself stands in an address only when a program had it from somewhere else.
            log_in(&server, &format!("/{TOKEN}/{long}")),
            log_in(&server, "/bot$SHOP_KEY"),
            format!("{} --data paid", log_in(&server, "/orders")),
        ]
        .join("; ");
        let named = server.name.clone();
        let asked = (command.as_str(), KEY);
        told_of(&scratch, &server, asked, WhenAsked::Ask, &[&named]).await;

        let network = scratch
            .lines()
            .into_iter()
            .find_map(|line| match line.entry {
                Entry::ToolCallFinished { network, .. } => network,
                _ => None,
            });
        let asked_with = |method: &str, requests, paths: &[&str]| KeyRequests {
            server: named.clone(),
            method: method.to_owned(),
            requests,
            statuses: vec![200],
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        };
        let cut: String = format!("/[{KEY}]/{long}").chars().take(200).collect();
        assert_eq!(
            network.expect("the proxy saw requests").with_keys,
            [
                asked_with("GET", 4, &["/orders", &cut, "/bot[SHOP_KEY]"]),
                asked_with("POST", 1, &["/orders"])
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn a_command_pushes_with_its_key_in_bypass_alone() {
    while_it_goes_on(async {
        for (when_asked, passes) in [(WhenAsked::Ask, false), (WhenAsked::Bypass, true)] {
            let mut server = Server::start().await;
            let scratch = Scratch::new();
            let command = log_in(&server, "/shop.git/info/refs?service=git-receive-pack");
            let named = server.name.clone();
            let told = told_of(&scratch, &server, (&command, KEY), when_asked, &[&named]).await;
            assert_eq!(told.contains("served"), passes, "{when_asked:?}: {told}");
            assert_eq!(server.requests().len(), usize::from(passes), "{told}");
        }
    })
    .await;
}

#[tokio::test]
async fn in_bypass_a_server_that_only_the_model_named_gets_nothing() {
    while_it_goes_on(async {
        let mut server = Server::start().await;
        let scratch = Scratch::new();
        let (command, entry) = (log_in(&server, "/orders"), format!("{KEY}@{}", server.name));
        let asked = (command.as_str(), entry.as_str());
        let told = told_of(&scratch, &server, asked, WhenAsked::Bypass, &[]).await;
        assert!(told.contains("Halter did not run this command"), "{told}");
        assert_eq!(server.requests(), [] as [String; 0]);
    })
    .await;
}
