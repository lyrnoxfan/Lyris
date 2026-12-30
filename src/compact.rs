//! One-use import without copying the CA, certificate and private key.
//! The link pins the DER of the unique issuer. Only the enrollment TLS
//! endpoint sends this public certificate, alongside its normal leaf.
use crate::{config::Node, identity, wire::Target};
use anyhow::{Context, Result, ensure};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use std::sync::Arc;

pub const PREFIX: &str = "lyris://s/";

pub fn encode(node: &Node, token: &str) -> Result<String> {
    let host = Target::parse(&node.addr)?;
    ensure!(
        host.host == node.server_name && host.authority() == node.addr,
        "host must match the certificate name for compact links"
    );
    Ok(format!(
        "{PREFIX}{}/{}/{}",
        node.addr,
        identity::digest(identity::decode(&node.ca)?),
        token
    ))
}

pub struct Link<'a> {
    pub address: &'a str,
    pub host: String,
    pub pin: &'a str,
    pub token: &'a str,
}

impl<'a> Link<'a> {
    pub fn parse(uri: &'a str) -> Result<Self> {
        let mut parts = uri
            .strip_prefix(PREFIX)
            .or_else(|| uri.strip_prefix("lyris://w/"))
            .context("invalid link")?
            .split('/');
        let address = parts.next().context("missing address")?;
        let host = Target::parse(address)?;
        ensure!(host.authority() == address, "invalid address");
        let pin = parts.next().context("missing issuer")?;
        let token = parts.next().context("missing token")?;
        ensure!(
            parts.next().is_none()
                && [pin, token].iter().all(|x| x.len() == 43
                    && identity::decode(x)
                        .is_ok_and(|v| v.len() == 32 && identity::encode(v) == *x)),
            "invalid compact link"
        );
        Ok(Self {
            address,
            host: host.host,
            pin,
            token,
        })
    }
    pub fn tls(&self) -> Result<rustls::ClientConfig> {
        let mut cfg = rustls::ClientConfig::builder_with_provider(lyris::crypto_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedIssuer(self.pin.to_owned())))
            .with_no_client_auth();
        cfg.alpn_protocols = vec![identity::ENROLL.to_vec()];
        Ok(cfg)
    }
}

// No blind acceptance. Derive the trust store only after checking the full
// SHA-256 pin, then delegate chain, name, time, EKU and signature checks.
#[derive(Debug)]
struct PinnedIssuer(String);
impl ServerCertVerifier for PinnedIssuer {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if chain.len() != 1 || identity::digest(chain[0].as_ref()) != self.0 {
            return Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ));
        }
        let mut roots = rustls::RootCertStore::empty();
        roots.add(chain[0].clone().into_owned())?;
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), lyris::crypto_provider())
            .build()
            .map_err(|_| {
                rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer)
            })?
            .verify_server_cert(leaf, &[], name, ocsp, now)
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            m,
            cert,
            sig,
            &lyris::crypto_provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            m,
            cert,
            sig,
            &lyris::crypto_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        lyris::crypto_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
