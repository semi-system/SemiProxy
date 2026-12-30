//! The authority that vouches for every site towards the browser, and the certificates it makes.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use openssl::asn1::Asn1Time;
use openssl::bn::{BigNum, MsbOption};
use openssl::ec::{EcGroup, EcKey};
use openssl::error::ErrorStack;
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{PKey, Private};
use openssl::ssl::{AlpnError, SslAcceptor, SslMethod, SslOptions, SslVersion, select_next_proto};
use openssl::x509::extension::{
    AuthorityKeyIdentifier, BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName, SubjectKeyIdentifier,
};
use openssl::x509::{X509, X509Builder, X509Name, X509NameBuilder};

const FILE: &str = "ca.pem";
const NAME: &str = "SemiProxy CA";
const DAY: i64 = 86_400;
/// Browsers refuse certificates that are valid for longer.
const LEAF_DAYS: i64 = 397;
const CA_DAYS: i64 = 3650;
const CACHED_HOSTS: usize = 1000;

pub struct CertAuthority {
    certificate: X509,
    key: PKey<Private>,
    /// One for all sites: making a key for each would only take time.
    leaf_key: PKey<Private>,
    acceptors: Mutex<HashMap<(String, bool), SslAcceptor>>,
}

impl CertAuthority {
    /// The authority that lives in this folder. It is made the first time.
    pub fn load_or_create(folder: &Path) -> io::Result<CertAuthority> {
        let path = folder.join(FILE);
        let (certificate, key) = match std::fs::read(&path) {
            Ok(pem) => {
                let damaged = |_| io::Error::new(io::ErrorKind::InvalidData, format!("{} is damaged", path.display()));
                (X509::from_pem(&pem).map_err(damaged)?, PKey::private_key_from_pem(&pem).map_err(damaged)?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (certificate, key) = make_authority()?;
                std::fs::create_dir_all(folder)?;
                write_private(&path, &[certificate.to_pem()?, key.private_key_to_pem_pkcs8()?].concat())?;
                (certificate, key)
            }
            Err(error) => return Err(error),
        };
        Ok(CertAuthority { certificate, key, leaf_key: new_key()?, acceptors: Mutex::default() })
    }

    /// By this a browser recognizes the authority, without it being installed anywhere.
    pub fn spki_hash(&self) -> String {
        let key = self.key.public_key_to_der().unwrap_or_default();
        openssl::base64::encode_block(&openssl::sha::sha256(&key))
    }

    pub fn certificate_pem(&self) -> Vec<u8> {
        self.certificate.to_pem().unwrap_or_default()
    }

    pub fn certificate_der(&self) -> Vec<u8> {
        self.certificate.to_der().unwrap_or_default()
    }

    /// What answers the browser in place of `host`, which is a name or an address without brackets.
    /// It speaks HTTP/2 if that is wanted and the client can.
    pub fn acceptor(&self, host: &str, http2: bool) -> Result<SslAcceptor, ErrorStack> {
        let mut acceptors = self.acceptors.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(acceptor) = acceptors.get(&(host.to_owned(), http2)) {
            return Ok(acceptor.clone());
        }
        let acceptor = self.make_acceptor(host, http2)?;
        if acceptors.len() >= CACHED_HOSTS {
            acceptors.clear();
        }
        acceptors.insert((host.to_owned(), http2), acceptor.clone());
        Ok(acceptor)
    }

    fn make_acceptor(&self, host: &str, http2: bool) -> Result<SslAcceptor, ErrorStack> {
        let mut builder = SslAcceptor::mozilla_intermediate(SslMethod::tls_server())?;
        // Old programs are looked into as well, and those that only know the newest version.
        builder.clear_options(SslOptions::NO_TLSV1 | SslOptions::NO_TLSV1_1 | SslOptions::NO_TLSV1_3);
        builder.set_min_proto_version(Some(SslVersion::TLS1))?;
        builder.set_cipher_list("ALL:!aNULL:!eNULL:@SECLEVEL=0")?;
        builder.set_private_key(&self.leaf_key)?;
        let leaf = self.make_leaf(host)?;
        builder.set_certificate(&leaf)?;
        // Browsers look for the authority in what they are shown.
        builder.add_extra_chain_cert(self.certificate.clone())?;
        let known: &'static [u8] = if http2 { b"\x02h2\x08http/1.1" } else { b"\x08http/1.1" };
        builder.set_alpn_select_callback(move |_, offered| select_next_proto(known, offered).ok_or(AlpnError::NOACK));
        Ok(builder.build())
    }

    fn make_leaf(&self, host: &str) -> Result<X509, ErrorStack> {
        // The common name has room for 64 characters. What counts are the names below. It must not be the name of the authority, or
        // the certificate would seem to have signed itself.
        let mut builder = start(&name(if host.len() <= 64 && host != NAME { host } else { "SemiProxy site" })?, LEAF_DAYS)?;
        builder.set_issuer_name(self.certificate.subject_name())?;
        builder.set_pubkey(&self.leaf_key)?;
        builder.append_extension(BasicConstraints::new().critical().build()?)?;
        builder.append_extension(KeyUsage::new().critical().digital_signature().build()?)?;
        builder.append_extension(ExtendedKeyUsage::new().server_auth().build()?)?;
        let mut names = SubjectAlternativeName::new();
        if host.parse::<std::net::IpAddr>().is_ok() {
            names.ip(host)
        } else {
            names.dns(host)
        };
        let names = names.build(&builder.x509v3_context(Some(&self.certificate), None))?;
        builder.append_extension(names)?;
        let issuer = AuthorityKeyIdentifier::new().keyid(true).build(&builder.x509v3_context(Some(&self.certificate), None))?;
        builder.append_extension(issuer)?;
        builder.sign(&self.key, MessageDigest::sha256())?;
        Ok(builder.build())
    }
}

fn make_authority() -> Result<(X509, PKey<Private>), ErrorStack> {
    let key = new_key()?;
    let name = name(NAME)?;
    let mut builder = start(&name, CA_DAYS)?;
    builder.set_issuer_name(&name)?;
    builder.set_pubkey(&key)?;
    builder.append_extension(BasicConstraints::new().critical().ca().pathlen(0).build()?)?;
    builder.append_extension(KeyUsage::new().critical().key_cert_sign().crl_sign().build()?)?;
    let identifier = SubjectKeyIdentifier::new().build(&builder.x509v3_context(None, None))?;
    builder.append_extension(identifier)?;
    builder.sign(&key, MessageDigest::sha256())?;
    Ok((builder.build(), key))
}

fn new_key() -> Result<PKey<Private>, ErrorStack> {
    PKey::from_ec_key(EcKey::generate(EcGroup::from_curve_name(Nid::X9_62_PRIME256V1)?.as_ref())?)
}

fn name(common: &str) -> Result<X509Name, ErrorStack> {
    let mut name = X509NameBuilder::new()?;
    name.append_entry_by_text("O", "SemiProxy")?;
    name.append_entry_by_text("CN", common)?;
    Ok(name.build())
}

/// Everything that both kinds have in common. They are valid since yesterday, for clocks that are slow.
fn start(subject: &X509Name, days: i64) -> Result<X509Builder, ErrorStack> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs().cast_signed());
    let mut serial = BigNum::new()?;
    serial.rand(127, MsbOption::ONE, false)?;
    let mut builder = X509::builder()?;
    builder.set_version(2)?;
    builder.set_serial_number(serial.to_asn1_integer()?.as_ref())?;
    builder.set_subject_name(subject)?;
    builder.set_not_before(Asn1Time::from_unix(now - DAY)?.as_ref())?;
    builder.set_not_after(Asn1Time::from_unix(now - DAY + days * DAY)?.as_ref())?;
    Ok(builder)
}

/// Whole or not at all, and from the first moment only for the owner. On Windows the folder of the user takes care of that.
fn write_private(path: &Path, content: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("new");
    let _ = std::fs::remove_file(&temporary);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(content)?;
    file.sync_all()?;
    std::fs::rename(temporary, path)
}
