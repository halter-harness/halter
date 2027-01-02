//! The certificates on both sides of a connection that the proxy opens: the ones it shows a command,
//! and the ones it takes from the real server.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, date_time_ymd,
};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use rustls_platform_verifier::BuilderVerifierExt;

use crate::clock::Clock;

/// The protocol both sides may speak. The proxy reads no other.
const HTTP_1_1: &[u8] = b"http/1.1";

/// Certificates can't be made or read. The text holds no secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the certificates for commands that use a key could not be set up: {0}")]
pub struct CertificateError(String);

/// Turns a library's error into Halter's own.
fn failed(error: impl fmt::Display) -> CertificateError {
    CertificateError(error.to_string())
}

/// A certificate authority of one session. Only a command that was given its certificate trusts
/// what it signs. Its private keys stay in this process's memory and are gone with it.
pub struct CertificateAuthority {
    issuer: Issuer<'static, KeyPair>,
    certificate: String,
    first_day: Date,
    /// What it has signed, by the server's name. Some programs refuse a second certificate for a
    /// name when its number is the first one's.
    signed: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

// The private keys are secrets.
impl fmt::Debug for CertificateAuthority {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CertificateAuthority")
            .finish_non_exhaustive()
    }
}

impl CertificateAuthority {
    /// A new authority whose certificates are good for a year from `now`. Its keys come from the
    /// encryption library's own random source.
    ///
    /// # Errors
    ///
    /// Fails when the library can make no key.
    pub fn new(now: Timestamp) -> Result<CertificateAuthority, CertificateError> {
        // A day earlier, so a clock that is a little behind takes them too.
        let first_day = now
            .to_zoned_datetime(TimeZone::UTC)
            .date()
            .checked_sub(1.day())
            .map_err(failed)?;
        let mut params = params_from(first_day)?;
        params
            .distinguished_name
            .push(DnType::CommonName, "Halter, for this session only");
        // It signs certificates of servers and none of another authority.
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let key = KeyPair::generate().map_err(failed)?;
        let certificate = params.self_signed(&key).map_err(failed)?.pem();
        Ok(CertificateAuthority {
            issuer: Issuer::new(params, key),
            certificate,
            first_day,
            signed: Mutex::default(),
        })
    }

    /// The certificate that a command must trust, as text (PEM).
    pub fn certificate(&self) -> &str {
        &self.certificate
    }

    /// How the proxy answers a command that connects to `name`, with a certificate for that name. It
    /// is the same one each time.
    pub(crate) fn answering_as(&self, name: &str) -> Result<Arc<ServerConfig>, CertificateError> {
        // A panic elsewhere leaves the map whole, since each entry goes in at once.
        let mut signed = self.signed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(config) = signed.get(name) {
            return Ok(Arc::clone(config));
        }
        let config = self.sign_for(name)?;
        signed.insert(name.to_owned(), Arc::clone(&config));
        Ok(config)
    }

    fn sign_for(&self, name: &str) -> Result<Arc<ServerConfig>, CertificateError> {
        let mut params = params_from(self.first_day)?;
        params.subject_alt_names = vec![rcgen::SanType::DnsName(name.try_into().map_err(failed)?)];
        params.use_authority_key_identifier_extension = true;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        // The certificate's number comes from its key, so a key of its own gives it its own number.
        let key = KeyPair::generate().map_err(failed)?;
        let certificate = params.signed_by(&key, &self.issuer).map_err(failed)?;
        let key = PrivateKeyDer::try_from(key.serialize_der()).map_err(failed)?;
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(failed)?
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)
            .map_err(failed)?;
        config.alpn_protocols = vec![HTTP_1_1.to_vec()];
        Ok(Arc::new(config))
    }
}

/// A certificate with no name yet, good for a year from `first_day`. Apple's programs refuse one
/// that is good for much longer.
fn params_from(first_day: Date) -> Result<CertificateParams, CertificateError> {
    let last_day = first_day.checked_add(1.year()).map_err(failed)?;
    let mut params = CertificateParams::default();
    // Without this the library writes its own name in.
    params.distinguished_name = rcgen::DistinguishedName::new();
    let (year, month, day) = year_month_day(first_day);
    params.not_before = date_time_ymd(year, month, day);
    let (year, month, day) = year_month_day(last_day);
    params.not_after = date_time_ymd(year, month, day);
    Ok(params)
}

fn year_month_day(day: Date) -> (i32, u8, u8) {
    let (month, of_month) = (day.month().unsigned_abs(), day.day().unsigned_abs());
    (i32::from(day.year()), month, of_month)
}

/// Which certificates the proxy takes from a real server.
#[derive(Clone)]
pub struct TrustedServers(Arc<ClientConfig>);

impl fmt::Debug for TrustedServers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TrustedServers")
            .finish_non_exhaustive()
    }
}

impl TrustedServers {
    /// The servers that this machine trusts, a company's own among them, at the time `clock` tells.
    ///
    /// # Errors
    ///
    /// Fails when the machine's certificates can't be read.
    pub fn of_this_machine(
        clock: impl Clock + 'static,
    ) -> Result<TrustedServers, CertificateError> {
        let config = ClientConfig::builder_with_details(provider(), Arc::new(TlsTime(clock)))
            .with_safe_default_protocol_versions()
            .map_err(failed)?
            .with_platform_verifier()
            .map_err(failed)?
            .with_no_client_auth();
        Ok(TrustedServers::speaking_http_1_1(config))
    }

    /// Only the servers whose certificate `certificate` signed, given as text (PEM), and nothing
    /// that the machine trusts.
    ///
    /// # Errors
    ///
    /// Fails when `certificate` is none.
    pub fn signed_by(
        certificate: &str,
        clock: impl Clock + 'static,
    ) -> Result<TrustedServers, CertificateError> {
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(certificate.as_bytes()).map_err(failed)?)
            .map_err(failed)?;
        let config = ClientConfig::builder_with_details(provider(), Arc::new(TlsTime(clock)))
            .with_safe_default_protocol_versions()
            .map_err(failed)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(TrustedServers::speaking_http_1_1(config))
    }

    fn speaking_http_1_1(mut config: ClientConfig) -> TrustedServers {
        config.alpn_protocols = vec![HTTP_1_1.to_vec()];
        TrustedServers(Arc::new(config))
    }

    pub(crate) fn config(&self) -> Arc<ClientConfig> {
        Arc::clone(&self.0)
    }
}

/// The certificates that this machine trusts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsualCertificates {
    /// One after the other, as PEM.
    pub pem: String,
    /// What could not be read, so that a certificate may be missing.
    pub unread: Vec<String>,
}

/// The certificates that this machine trusts, with what stood in the way of reading more of them.
///
/// # Errors
///
/// Fails when none of them can be read.
pub fn trusted_certificates() -> Result<UsualCertificates, CertificateError> {
    let found = rustls_native_certs::load_native_certs();
    if found.certs.is_empty() {
        let why = found.errors.first().map_or_else(
            || "this machine has no certificates that Halter can find".to_owned(),
            ToString::to_string,
        );
        return Err(CertificateError(why));
    }
    Ok(UsualCertificates {
        pem: found.certs.iter().map(as_pem).collect(),
        unread: found.errors.iter().map(ToString::to_string).collect(),
    })
}

/// The certificates in `file`, which is PEM, as PEM. Anything else that it holds, such as a private
/// key, is left out.
///
/// Fails when one of them is broken and when there is none.
pub(crate) fn certificates_in(file: &[u8]) -> Result<String, String> {
    let found: Vec<CertificateDer<'_>> = CertificateDer::pem_slice_iter(file)
        .collect::<Result<_, _>>()
        // The library's own words can quote a line of the file.
        .map_err(|_| "a certificate in it is broken".to_owned())?;
    if found.is_empty() {
        return Err("it holds no certificate as PEM text".to_owned());
    }
    Ok(found.iter().map(as_pem).collect())
}

/// `certificate` in the form that programs read from a file, in lines of 64 characters.
fn as_pem(certificate: &CertificateDer<'_>) -> String {
    let encoded = STANDARD.encode(certificate);
    let mut pem = "-----BEGIN CERTIFICATE-----\n".to_owned();
    for line in encoded.as_bytes().chunks(64) {
        pem.extend(line.iter().copied().map(char::from));
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem
}

/// Fills `bytes` from the secure random source of the library that encrypts.
///
/// # Errors
///
/// Fails when the source has none to give.
pub fn random_bytes(bytes: &mut [u8]) -> io::Result<()> {
    let filled = aws_lc_rs::default_provider().secure_random.fill(bytes);
    filled.map_err(|_| io::Error::other("the system gives no random bytes"))
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

/// Halter's clock, for the library that checks whether a certificate is still good.
struct TlsTime<C>(C);

impl<C> fmt::Debug for TlsTime<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TlsTime")
    }
}

impl<C: Clock> TimeProvider for TlsTime<C> {
    fn current_time(&self) -> Option<UnixTime> {
        let seconds = u64::try_from(self.0.now().as_second()).ok()?;
        Some(UnixTime::since_unix_epoch(Duration::from_secs(seconds)))
    }
}
