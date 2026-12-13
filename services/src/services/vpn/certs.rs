//! TLS for the control channel: the server's certificate checked against the profile's certificate authority (as
//! OpenVPN checks it: by chain, not by host name), its name checked as `verify-x509-name` says, and the client's own
//! certificate and key when the profile has them.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use std::sync::Arc;

/// A DER element: its tag, and its contents; what follows it.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *der.first()?;
    let first = *der.get(1)? as usize;
    let (len, head) = if first < 0x80 {
        (first, 2)
    } else {
        let n = first & 0x7f;
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for b in der.get(2..2 + n)? {
            len = (len << 8) | *b as usize;
        }
        (len, 2 + n)
    };
    let end = head.checked_add(len)?;
    let body = der.get(head..end)?;
    Some((tag, body, &der[end..]))
}

/// The common names (2.5.4.3) of a certificate's subject.
pub fn subject_common_names(cert: &[u8]) -> Vec<String> {
    let names = || -> Option<Vec<String>> {
        let (_, certificate, _) = element(cert)?;
        let (_, tbs, _) = element(certificate)?;
        let mut rest = tbs;
        // version [0] (optional), serial, signature, issuer, validity, subject
        let (tag, _, after) = element(rest)?;
        if tag == 0xa0 {
            rest = after;
        }
        for _ in 0..4 {
            rest = element(rest)?.2;
        }
        let (_, subject, _) = element(rest)?;
        let mut found = Vec::new();
        let mut sets = subject;
        while let Some((_, set, after)) = element(sets) {
            let mut items = set;
            while let Some((_, pair, next)) = element(items) {
                if let Some((_, oid, value)) = element(pair)
                    && oid == [0x55, 0x04, 0x03]
                    && let Some((_, text, _)) = element(value)
                {
                    found.push(String::from_utf8_lossy(text).into_owned());
                }
                items = next;
            }
            sets = after;
        }
        Some(found)
    };
    names().unwrap_or_default()
}

/// Checks the server's certificate by chain against the profile's authority, and its name as the profile says.
#[derive(Debug)]
struct Verifier {
    chain: Arc<rustls::client::WebPkiServerVerifier>,
    /// The name, and how it's compared (`name`, `name-prefix`, `subject`).
    name: Option<(String, String)>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(&self, end: &CertificateDer<'_>, intermediates: &[CertificateDer<'_>], server: &ServerName<'_>, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        // The chain and the server's purpose are checked; OpenVPN doesn't check host names, so a name refused alone
        // passes here, and the profile's verify-x509-name is checked instead.
        match self.chain.verify_server_cert(end, intermediates, server, ocsp, now) {
            Ok(_) => {}
            Err(rustls::Error::InvalidCertificate(rustls::CertificateError::NotValidForName | rustls::CertificateError::NotValidForNameContext { .. })) => {}
            Err(err) => return Err(err),
        }
        if let Some((name, kind)) = &self.name {
            let names = subject_common_names(end.as_ref());
            let fits = |cn: &String| match kind.as_str() {
                "name-prefix" => cn.starts_with(name.as_str()),
                "name" => cn == name,
                // (subject: "CN=server" or the like; the common name is compared)
                _ => name.split(',').filter_map(|p| p.trim().strip_prefix("CN=")).any(|n| n == cn),
            };
            if !names.iter().any(fits) {
                return Err(rustls::Error::General(format!("The server's certificate is for {}, not {name} as the profile says.", names.join(", "))));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.chain.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.chain.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.chain.supported_verify_schemes()
    }
}

/// Certificates in PEM.
pub fn certificates(pem: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(pem.as_bytes()).collect::<Result<_, _>>().map_err(|e| format!("A certificate can't be read: {e}"))?;
    if certs.is_empty() {
        return Err(String::from("No certificate in PEM."));
    }
    Ok(certs)
}

/// The check of the server's certificate a profile asks for.
fn verifier(profile: &super::profile::Profile, provider: &Arc<rustls::crypto::CryptoProvider>) -> Result<Arc<Verifier>, String> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in certificates(&profile.ca).map_err(|e| format!("The profile's <ca>: {e}"))? {
        roots.add(cert).map_err(|e| format!("The profile's <ca> can't be used: {e}"))?;
    }
    let chain = rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build().map_err(|e| e.to_string())?;
    Ok(Arc::new(Verifier { chain, name: profile.verify_name.clone() }))
}

/// The TLS settings for a profile.
pub fn client_config(profile: &super::profile::Profile) -> Result<Arc<rustls::ClientConfig>, String> {
    crate::common::use_tls();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = verifier(profile, &provider)?;
    let builder = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().map_err(|e| e.to_string())?.dangerous().with_custom_certificate_verifier(verifier);
    let config = match (&profile.cert, &profile.key) {
        (Some(cert), Some(key)) => {
            let chain = certificates(cert).map_err(|e| format!("The profile's <cert>: {e}"))?;
            let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|e| format!("The profile's <key> can't be read: {e}"))?;
            builder.with_client_auth_cert(chain, key).map_err(|e| format!("The profile's certificate and key don't go together: {e}"))?
        }
        _ => builder.with_no_client_auth(),
    };
    Ok(Arc::new(config))
}

/// The name TLS is told it's talking to: the server's host name, or a placeholder (it's never checked as a host name).
pub fn server_name(host: &str) -> ServerName<'static> {
    ServerName::try_from(host.to_string()).unwrap_or_else(|_| ServerName::try_from("openvpn-server").expect("a valid name"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A test certificate authority, and a server and client certificate signed by it.
    pub(crate) struct TestPki {
        pub ca_pem: String,
        pub server_cert: CertificateDer<'static>,
        pub server_key: PrivateKeyDer<'static>,
        pub client_pem: String,
        pub client_key_pem: String,
    }

    pub(crate) fn pki(server_cn: &str) -> TestPki {
        use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair};
        let ca_key = KeyPair::generate().unwrap();
        let mut ca_params = CertificateParams::new(Vec::new()).unwrap();
        ca_params.distinguished_name.push(DnType::CommonName, "Test VPN CA");
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = ca_params.self_signed(&ca_key).unwrap();
        let issuer = rcgen::Issuer::new(ca_params, ca_key);
        let server_key = KeyPair::generate().unwrap();
        // (No host name in it, as AWS's server certificates have none: only a common name)
        let mut server_params = CertificateParams::new(Vec::new()).unwrap();
        server_params.distinguished_name.push(DnType::CommonName, server_cn);
        server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let server = server_params.signed_by(&server_key, &issuer).unwrap();
        let client_key = KeyPair::generate().unwrap();
        let mut client_params = CertificateParams::new(Vec::new()).unwrap();
        client_params.distinguished_name.push(DnType::CommonName, "client");
        client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let client = client_params.signed_by(&client_key, &issuer).unwrap();
        TestPki {
            ca_pem: ca.pem(),
            server_cert: server.der().clone(),
            server_key: PrivateKeyDer::try_from(server_key.serialize_der()).unwrap(),
            client_pem: client.pem(),
            client_key_pem: client_key.serialize_pem(),
        }
    }

    #[test]
    fn a_certificates_common_name_is_read() {
        let pki = pki("server");
        assert_eq!(subject_common_names(pki.server_cert.as_ref()), vec![String::from("server")]);
        assert!(subject_common_names(&[0x30, 0x01]).is_empty());
    }

    fn profile(ca: &str, name: Option<(&str, &str)>) -> super::super::profile::Profile {
        let mut p = super::super::profile::read(&format!("remote a 1\n<ca>\n{ca}\n</ca>\n")).unwrap();
        p.verify_name = name.map(|(n, k)| (n.to_string(), k.to_string()));
        p
    }

    fn verify(profile: &super::super::profile::Profile, cert: &CertificateDer<'static>) -> Result<ServerCertVerified, rustls::Error> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        verifier(profile, &provider).unwrap().verify_server_cert(cert, &[], &server_name("cvpn-endpoint.example.com"), &[], UnixTime::now())
    }

    #[test]
    fn the_servers_certificate_passes_by_chain_and_its_common_name_not_its_host_name() {
        let made = pki("server");
        assert!(verify(&profile(&made.ca_pem, Some(("server", "name"))), &made.server_cert).is_ok());
        assert!(verify(&profile(&made.ca_pem, None), &made.server_cert).is_ok());
        assert!(verify(&profile(&made.ca_pem, Some(("serv", "name-prefix"))), &made.server_cert).is_ok());
        let wrong = verify(&profile(&made.ca_pem, Some(("other", "name"))), &made.server_cert).unwrap_err();
        assert!(wrong.to_string().contains("not other"), "{wrong}");
        // Another authority's server isn't trusted
        let other = pki("server");
        assert!(verify(&profile(&other.ca_pem, None), &made.server_cert).is_err());
    }

    #[test]
    fn a_client_certificate_and_key_are_taken_from_the_profile() {
        let pki = pki("server");
        let mut p = profile(&pki.ca_pem, None);
        p.cert = Some(pki.client_pem.clone());
        p.key = Some(pki.client_key_pem.clone());
        assert!(client_config(&p).unwrap().client_auth_cert_resolver.has_certs());
        p.key = Some(String::from("not a key"));
        assert!(client_config(&p).is_err());
        assert!(client_config(&profile("nothing", None)).is_err());
    }
}
