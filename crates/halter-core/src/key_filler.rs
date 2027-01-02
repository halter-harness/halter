//! Gives a command stand-ins for its credentials, and has the session's proxy fill in the
//! credentials themselves for as long as the command runs.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, mem};

use crate::clock::Clock;
use crate::grant::Mask;
use crate::held_key::HeldKey;
use crate::key_reach::KeyReach;
use crate::proxy::certificates::{
    CertificateAuthority, CertificateError, TrustedServers, UsualCertificates, certificates_in,
    random_bytes, trusted_certificates,
};
use crate::proxy::keys_in_use::{KeyInUse, KeysInUse, Pushes, TurnedDown};
use crate::sha256::sha256_hex;
use crate::stand_in::NoStandIn;

/// What the name of the file with the certificates that commands trust has after that of the
/// session's temporary folder, which it lies beside. A part of the certificate's hash follows.
pub const CERTIFICATES_FILE_ENDING: &str = ".certificates-";

/// The variables by which programs are told of a file with the certificates to trust: programs that
/// use OpenSSL or are written in Go, curl, Python, Node, Git, the AWS tools, Cargo, pip, npm and
/// Deno.
pub(crate) const CERTIFICATE_VARIABLES: [&str; 10] = [
    "SSL_CERT_FILE",
    "CURL_CA_BUNDLE",
    "REQUESTS_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "GIT_SSL_CAINFO",
    "AWS_CA_BUNDLE",
    "CARGO_HTTP_CAINFO",
    "PIP_CERT",
    "npm_config_cafile",
    "DENO_CERT",
];

/// Fills a buffer with bytes that nobody can guess.
pub type RandomBytes = Arc<dyn Fn(&mut [u8]) -> io::Result<()> + Send + Sync>;

/// What a session's proxy fills in credentials with.
pub struct KeyFilling {
    /// Signs the certificates that the proxy shows to commands.
    pub authority: CertificateAuthority,
    /// Says which servers may receive a credential.
    pub trusted: TrustedServers,
    /// The certificates that a command trusts besides that of `authority`.
    pub usual_certificates: UsualCertificates,
    /// What stand-ins are drawn from.
    pub random: RandomBytes,
}

impl KeyFilling {
    /// An authority for one session that starts now by `clock`, with the servers that this machine
    /// trusts.
    ///
    /// # Errors
    ///
    /// Fails when no key can be made or this machine's certificates cannot be read.
    pub fn of_this_machine(
        clock: impl Clock + Clone + 'static,
    ) -> Result<KeyFilling, CertificateError> {
        Ok(KeyFilling {
            authority: CertificateAuthority::new(clock.now())?,
            trusted: TrustedServers::of_this_machine(clock)?,
            usual_certificates: trusted_certificates()?,
            random: Arc::new(random_bytes),
        })
    }

    /// The file with the certificates that commands trust, `more` among them, which lies beside
    /// `temp`, the session's temporary folder. It holds no private key, and it is not written yet.
    pub(crate) fn certificates_file(&self, temp: &Path, more: &str) -> CertificatesFile {
        let own = self.authority.certificate();
        // Another Halter that opens the same session by mistake has another name here.
        let hash = &sha256_hex(own.as_bytes())[..12];
        let mut name = temp.as_os_str().to_owned();
        name.push(format!("{CERTIFICATES_FILE_ENDING}{hash}.pem"));
        CertificatesFile {
            path: PathBuf::from(name),
            text: format!("{}{more}{own}", self.usual_certificates.pem),
        }
    }
}

/// The file with the certificates that the commands of one session trust.
#[derive(Clone)]
pub(crate) struct CertificatesFile {
    pub(crate) path: PathBuf,
    text: String,
}

impl CertificatesFile {
    /// Writes the file, unless it is there already.
    pub(crate) fn write_if_missing(&self) -> io::Result<()> {
        let made = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&self.path);
        match made {
            Ok(mut file) => file.write_all(self.text.as_bytes()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// The certificates in the files that `passed`, the variables every command starts with, name for
/// the programs of a command. Each such variable names another file once the command gets a
/// stand-in, and those of a company would be gone. A relative path starts at `workspace`.
///
/// Halter reads a file with its own rights, and commands can read what this returns. A path can lead
/// through a link that a command put there, so nothing but certificates is taken from the file.
///
/// Fails with the variable and why when one of the files can't be read or holds no certificate.
pub(crate) fn certificates_named_in(
    passed: &[(OsString, OsString)],
    workspace: &Path,
) -> Result<String, (String, String)> {
    let mut read = BTreeSet::new();
    let mut pem = String::new();
    for name in CERTIFICATE_VARIABLES {
        let Some((_, file)) = passed.iter().find(|(variable, _)| variable == name) else {
            continue;
        };
        if file.is_empty() || !read.insert(file) {
            continue;
        }
        let found = fs::read(workspace.join(file))
            .map_err(|error| error.to_string())
            .and_then(|text| certificates_in(&text));
        pem.push_str(&found.map_err(|why| (name.to_owned(), why))?);
    }
    Ok(pem)
}

/// Gives the commands of one session their stand-ins.
#[derive(Clone)]
pub(crate) struct KeyFiller {
    keys: Arc<KeysInUse>,
    random: RandomBytes,
    certificates: CertificatesFile,
    /// What was missing when the certificates were gathered.
    unread: Vec<String>,
}

impl fmt::Debug for KeyFiller {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeyFiller")
            .field("keys", &self.keys)
            .field("certificates", &self.certificates.path)
            .finish_non_exhaustive()
    }
}

impl KeyFiller {
    /// Gives stand-ins drawn from `random`, which the proxy that looks at `keys` replaces. The
    /// commands trust the certificates in the file `certificates`, and `unread` says what kept any
    /// from it.
    pub(crate) fn new(
        keys: Arc<KeysInUse>,
        random: RandomBytes,
        certificates: CertificatesFile,
        unread: Vec<String>,
    ) -> KeyFiller {
        KeyFiller {
            keys,
            random,
            certificates,
            unread,
        }
    }

    pub(crate) fn unread(&self) -> &[String] {
        &self.unread
    }
}

/// What one command gets for the credentials that its call lists.
#[derive(Clone, Default)]
pub(crate) struct GivenKeys {
    variables: Vec<(OsString, OsString)>,
    filled_in: Vec<KeyInUse>,
    filler: Option<(KeyFiller, Pushes)>,
    problem: Option<String>,
}

// The values are secrets, so `Debug` names the variables and leaves the values out.
impl fmt::Debug for GivenKeys {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let variables: Vec<&OsString> = self.variables.iter().map(|(name, _)| name).collect();
        formatter
            .debug_struct("GivenKeys")
            .field("variables", &variables)
            .field("filled_in", &self.filled_in)
            .finish_non_exhaustive()
    }
}

impl GivenKeys {
    /// Gives the variable `name` with the credential `value` itself.
    pub(crate) fn add_itself(&mut self, name: &str, value: &OsStr) {
        self.variables.push((name.into(), value.to_owned()));
    }

    /// Gives the variable `name` with a new stand-in for the credential `value`, which `filler` has
    /// replaced on the way to the servers of `reach`. A push to a Git server with it is treated as
    /// `pushes` says. When no stand-in can be drawn, or the command would have no certificates to
    /// trust, [`GivenKeys::problem`] says so.
    pub(crate) fn add_stand_in(
        &mut self,
        name: &str,
        value: &OsStr,
        reach: KeyReach,
        filler: &KeyFiller,
        pushes: Pushes,
    ) {
        let drawn = value
            .to_str()
            .ok_or(NoStandIn::NotOneWord)
            .and_then(|value| {
                HeldKey::new(name, value, reach.header, |bytes| (filler.random)(bytes))
            });
        let key = match drawn {
            Ok(key) => key,
            Err(why) => {
                self.keep_from_starting(format!("there is no stand-in for {name}: {why}"));
                return;
            }
        };
        self.variables.push((name.into(), key.stand_in().into()));
        if self.filler.is_none() {
            // Another Halter that closed the session while this one opened it removed the file.
            if let Err(error) = filler.certificates.write_if_missing() {
                self.keep_from_starting(format!(
                    "the certificates that it must trust could not be written: {error}"
                ));
                return;
            }
            let trusted = filler.certificates.path.as_os_str();
            let variables = CERTIFICATE_VARIABLES
                .iter()
                .map(|name| (OsString::from(name), trusted.to_owned()));
            self.variables.extend(variables);
        }
        self.filler = Some((filler.clone(), pushes));
        self.filled_in.push(KeyInUse {
            key,
            servers: reach.servers,
            named_by: reach.named_by,
        });
    }

    /// Keeps the command from starting, because of `problem`.
    pub(crate) fn keep_from_starting(&mut self, problem: String) {
        self.problem = Some(problem);
    }

    /// Why the command must not start, if anything keeps it from a stand-in that it should get.
    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// `mask`, which also puts the name of each credential in place of its stand-in.
    pub(crate) fn hidden_by(&self, mask: &Mask) -> Mask {
        self.filled_in.iter().fold(mask.fresh(), |mask, used| {
            let stand_in = used.key.stand_in().to_owned();
            mask.also_hiding(&[stand_in], &format!("[{}]", used.key.name()))
        })
    }

    /// The variables that the command starts with. They are gone from here afterwards.
    pub(crate) fn take_variables(&mut self) -> Vec<(OsString, OsString)> {
        mem::take(&mut self.variables)
    }

    /// Has the proxy fill in the credentials until what this returns is dropped.
    pub(crate) fn start_filling(&mut self) -> Filling {
        let place = self.filler.take().map(|(filler, pushes)| {
            filler
                .keys
                .start_command(mem::take(&mut self.filled_in), pushes);
            filler.keys
        });
        Filling(place)
    }
}

/// The credentials of one command while it runs. Dropping it ends their use: no stand-in of the
/// command is replaced any more, and the connections that it opened with them are closed.
#[derive(Debug)]
pub(crate) struct Filling(Option<Arc<KeysInUse>>);

impl Filling {
    /// Ends the use, and returns the servers where a program of the command turned down Halter's
    /// certificate, as [`EndedCommand::turned_down`] tells them.
    ///
    /// [`EndedCommand::turned_down`]: crate::proxy::keys_in_use::EndedCommand::turned_down
    pub(crate) async fn end(mut self, clock: &impl Clock) -> Vec<TurnedDown> {
        match self.0.take().and_then(|keys| keys.end_command()) {
            Some(ended) => ended.turned_down(clock).await,
            None => Vec::new(),
        }
    }
}

impl Drop for Filling {
    fn drop(&mut self) {
        if let Some(keys) = &self.0 {
            keys.end_command();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::future::pending;
    use std::time::Duration;

    use super::*;
    use crate::approval::{DecidedBy, Decision, Question};
    use crate::clock::ManualClock;
    use crate::earlier_no::RefusedHosts;
    use crate::earlier_no::tests::{answered, recorded};
    use crate::grant::{Grants, mask_for};
    use crate::listed_keys::ListedKeys;
    use crate::request_target::connect_target;
    use crate::tool::live_output::LiveOutput;
    use crate::tool::output_file::{OutputFolder, OutputLimits};
    use crate::tool::shell::{Ending, Shell, ShellRun, TimeLimit};

    const KEY: &str = "sHop-k3Y-aB4cD5eF6gH7iJ8k";
    /// A file that is always there, so none is written.
    const BUNDLE: &str = "/dev/null";

    /// A session's grant of `SHOP_KEY`, whose stand-ins are drawn from `random`.
    fn grants(
        keys: &Arc<KeysInUse>,
        handed_over: &[String],
        random: fn(&mut [u8]) -> io::Result<()>,
    ) -> Grants {
        let certificates = CertificatesFile {
            path: BUNDLE.into(),
            text: String::new(),
        };
        let filler = KeyFiller::new(Arc::clone(keys), Arc::new(random), certificates, Vec::new());
        grants_from(handed_over, filler)
    }

    fn grants_from(handed_over: &[String], filler: KeyFiller) -> Grants {
        let name = "SHOP_KEY".to_owned();
        let current = [(OsString::from(&name), OsString::from(KEY))];
        Grants::new(&[name], current, &BTreeMap::new(), &[], &[])
            .expect("the key can be granted")
            .with_stand_ins(&BTreeMap::new(), handed_over, filler)
    }

    fn given(grants: &Grants) -> GivenKeys {
        let listed = ListedKeys::read(vec!["SHOP_KEY@api.shop.example".to_owned()]);
        let listed = listed.expect("the server is valid");
        grants.given_to(&listed, Pushes::Refused, &RefusedHosts::default())
    }

    const SEVENS: fn(&mut [u8]) -> io::Result<()> = |wanted| {
        wanted.fill(7);
        Ok(())
    };

    /// Whether the proxy fills in a key at the server now.
    fn is_filled_in(keys: &KeysInUse) -> bool {
        let server = connect_target("api.shop.example:443").expect("the target is valid");
        keys.for_server(&server).is_some()
    }

    /// Runs `command` with the key given, until it ends or `stop` does.
    async fn run(command: &str, given: GivenKeys, stop: impl Future<Output = ()>) -> ShellRun {
        let folder = std::env::temp_dir();
        let outputs = OutputFolder::new(Path::new("/nowhere"), OutputLimits::DEFAULT);
        let mut shell = Shell::new(folder, Vec::new(), outputs);
        shell.grant_next(given);
        let clock = ManualClock::new(jiff::Timestamp::UNIX_EPOCH);
        let (live, _pieces) = LiveOutput::channel(1);
        let limit = TimeLimit::Command(Duration::from_secs(60));
        shell.run(command, 1, limit, &clock, stop, live).await
    }

    #[test]
    fn a_command_gets_a_stand_in_and_the_certificates_to_trust() {
        let keys = Arc::default();
        let variables = given(&grants(&keys, &[], SEVENS)).take_variables();
        let of = |name: &str| {
            let found = variables.iter().find(|(variable, _)| variable == name);
            found.map(|(_, value)| value.to_str().expect("the value is text"))
        };
        let stand_in = of("SHOP_KEY").expect("the variable is given");
        assert_eq!(stand_in.len(), KEY.len());
        assert_ne!(stand_in, KEY);
        for name in CERTIFICATE_VARIABLES {
            assert_eq!(of(name), Some(BUNDLE), "{name}");
        }

        let handed_over = grants(&keys, &["SHOP_KEY".to_owned()], SEVENS);
        let mut given = given(&handed_over);
        assert_eq!(given.take_variables(), [("SHOP_KEY".into(), KEY.into())]);
        drop(given.start_filling());
        assert!(!is_filled_in(&keys));
    }

    #[tokio::test]
    async fn a_key_is_filled_in_from_the_start_of_its_command_to_its_end() {
        let keys = Arc::default();
        let grants = grants(&keys, &[], SEVENS);
        let whole = run("echo \"got $SHOP_KEY\"", given(&grants), pending()).await;
        assert!(
            whole.output.contains("got [SHOP_KEY]\n"),
            "{}",
            whole.output
        );
        assert!(!is_filled_in(&keys));

        let stopped = async { assert!(is_filled_in(&keys)) };
        let cut_short = run("exec sleep 60", given(&grants), stopped).await;
        assert_eq!(cut_short.ending, Ending::Cancelled);
        assert!(!is_filled_in(&keys));

        // The whole run is dropped in the middle, as when the session goes.
        let (started, seen) = tokio::sync::oneshot::channel();
        let never_stopped = async {
            let _ = started.send(());
            pending::<()>().await;
        };
        let mut running = Box::pin(run("exec sleep 60", given(&grants), never_stopped));
        tokio::select! {
            _ = &mut running => panic!("it sleeps"),
            _ = seen => {}
        }
        assert!(is_filled_in(&keys));
        drop(running);
        assert!(!is_filled_in(&keys));
    }

    #[test]
    fn a_server_that_the_user_said_no_to_gets_no_key() {
        let no = Question::Hosts {
            hosts: vec!["api.shop.example".to_owned()],
        };
        let refused = RefusedHosts::of(&recorded(
            answered(no, Decision::Refused, DecidedBy::Person).into(),
        ));
        let keys = Arc::default();
        let grants = grants(&keys, &[], SEVENS);
        let given = |servers: &[&str]| {
            let listed = servers.iter().map(|server| format!("SHOP_KEY@{server}"));
            let listed = ListedKeys::read(listed.collect()).expect("the servers are valid");
            grants.given_to(&listed, Pushes::Refused, &refused)
        };
        let nothing = given(&["api.shop.example"]);
        let problem = nothing.problem().expect("no server is left");
        assert!(
            problem.contains("SHOP_KEY goes only to api.shop.example, and the user said no"),
            "{problem}"
        );

        let mut rest = given(&["api.shop.example", "cdn.shop.example"]);
        assert_eq!(rest.problem(), None);
        let _filling = rest.start_filling();
        assert!(!is_filled_in(&keys));
        let other = connect_target("cdn.shop.example:443").expect("the target is valid");
        assert!(keys.for_server(&other).is_some());
    }

    #[tokio::test]
    async fn a_command_does_not_start_without_its_stand_in() {
        let no_random = |_: &mut [u8]| Err(io::Error::other("none left"));
        let grants = grants(&Arc::default(), &[], no_random);
        let run = run("echo it ran", given(&grants), pending()).await;
        let Ending::CouldNotStart(why) = run.ending else {
            panic!("{run:?}");
        };
        assert!(
            why.contains("SHOP_KEY") && why.contains("none left"),
            "{why}"
        );
        assert!(!run.output.contains("it ran"), "{}", run.output);
    }

    #[tokio::test]
    async fn the_model_is_told_when_a_program_turned_the_certificate_down() {
        let keys = Arc::default();
        let grants = grants(&keys, &[], SEVENS);
        let server = connect_target("api.shop.example:443").expect("the target is valid");
        let turned_down = async {
            let used = keys.for_server(&server).expect("the command runs");
            used.note_turned_down("api.shop.example");
            used.note_turned_down("api.shop.example");
        };
        let told = run("exec sleep 60", given(&grants), turned_down).await;
        let line =
            "did not accept Halter's certificate on a connection to api.shop.example, so SHOP_KEY";
        assert_eq!(told.output.matches(line).count(), 1, "{}", told.output);
        let later = run("true", given(&grants), pending()).await;
        assert!(!later.output.contains("certificate"), "{}", later.output);
    }

    #[test]
    fn a_stand_in_and_the_key_are_both_shown_by_name() {
        let key = (OsString::from("SHOP_KEY"), OsString::from(KEY));
        let of_the_key = mask_for(&["SHOP_KEY".to_owned()], &[key]);
        let mut given = given(&grants(&Arc::default(), &[], SEVENS));
        let mask = given.hidden_by(&of_the_key);
        let (_, stand_in) = given.take_variables().swap_remove(0);
        let text = format!("{KEY} {}", stand_in.to_str().expect("the stand-in is text"));
        assert_eq!(mask.text(&text), "[SHOP_KEY] [SHOP_KEY]");
    }

    /// A folder of this test's own, which does not outlive it.
    struct Folder(PathBuf);

    impl Folder {
        fn called(name: &str) -> Folder {
            let path = std::env::temp_dir().join(format!("halter-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).expect("the folder can be made");
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_for_commands_holds_the_usual_certificates_and_no_private_key() {
        let folder = Folder::called("bundle");
        let now = "2027-01-10T09:00:00Z".parse().expect("the time is valid");
        let authority = CertificateAuthority::new(now).expect("an authority can be made");
        let clock = ManualClock::new(now);
        let trusted = TrustedServers::signed_by(authority.certificate(), clock);
        let filling = KeyFilling {
            trusted: trusted.expect("the certificate is valid"),
            usual_certificates: UsualCertificates {
                pem: "usual\n".to_owned(),
                unread: Vec::new(),
            },
            random: Arc::new(SEVENS),
            authority,
        };
        let file = filling.certificates_file(&folder.0.join("session"), "more\n");
        file.write_if_missing().expect("the folder can be written");
        let written = fs::read_to_string(&file.path).expect("the file is text");
        let expected = format!("usual\nmore\n{}", filling.authority.certificate());
        assert_eq!(written, expected);
        assert!(!expected.contains("PRIVATE KEY"));
        let name = file.path.file_name().expect("the path has a name");
        let name = name.to_string_lossy();
        assert!(name.starts_with("session"), "{name}");
        assert!(name.contains(CERTIFICATES_FILE_ENDING), "{name}");
    }

    #[test]
    fn a_command_finds_the_certificates_that_another_halter_removed() {
        let folder = Folder::called("bundle-again");
        let file = |path: PathBuf| CertificatesFile {
            path,
            text: "made up\n".to_owned(),
        };
        let given_with = |certificates| {
            let filler = KeyFiller::new(Arc::default(), Arc::new(SEVENS), certificates, Vec::new());
            given(&grants_from(&[], filler))
        };
        let path = folder.0.join("certificates.pem");
        assert_eq!(given_with(file(path.clone())).problem(), None);
        assert_eq!(fs::read_to_string(&path).expect("it is there"), "made up\n");

        // A command with no certificates to trust would fail in ways that nobody understands.
        let nowhere = given_with(file(folder.0.join("gone/certificates.pem")));
        let problem = nowhere.problem().expect("the file can't be written");
        assert!(
            problem.contains("certificates that it must trust"),
            "{problem}"
        );
    }

    #[test]
    fn the_certificates_of_the_users_own_variables_stay_trusted() {
        let folder = Folder::called("bundle-more");
        let now = "2027-01-10T09:00:00Z".parse().expect("the time is valid");
        let certificate = || {
            let authority = CertificateAuthority::new(now).expect("an authority can be made");
            authority.certificate().to_owned()
        };
        let (of_company, of_node) = (certificate(), certificate());
        // Commands can read what comes of this, so a key beside a certificate stays behind.
        let with_a_key = format!(
            "{of_company}-----BEGIN PRIVATE KEY-----\nbWFkZSB1cA==\n-----END PRIVATE KEY-----\n"
        );
        fs::write(folder.0.join("company.pem"), with_a_key).expect("the folder can be written");
        fs::write(folder.0.join("node.pem"), &of_node).expect("the folder can be written");
        fs::write(folder.0.join("notes.txt"), "made-up secret").expect("the folder can be written");
        let passed = |pairs: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
            let pairs = pairs.iter();
            pairs
                .map(|(name, value)| (name.into(), value.into()))
                .collect()
        };
        let company = folder.0.join("company.pem");
        let company = company.to_str().expect("the path is text");
        let named = passed(&[
            ("NODE_EXTRA_CA_CERTS", "node.pem"),
            ("REQUESTS_CA_BUNDLE", company),
            ("CURL_CA_BUNDLE", company),
            ("PIP_CERT", ""),
            ("SOME_OTHER_FILE", "gone.pem"),
        ]);
        let more = certificates_named_in(&named, &folder.0).expect("the files can be read");
        let without_line_breaks = |pem: &str| pem.replace(['\r', '\n'], "");
        assert_eq!(
            without_line_breaks(&more),
            without_line_breaks(&format!("{of_company}{of_node}"))
        );

        for file in ["gone.pem", "notes.txt"] {
            let wrong = passed(&[("GIT_SSL_CAINFO", file)]);
            let (variable, why) = certificates_named_in(&wrong, &folder.0).expect_err(file);
            assert_eq!(variable, "GIT_SSL_CAINFO");
            assert!(!why.contains("made-up secret"), "{why}");
        }
    }
}
