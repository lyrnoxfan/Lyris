pub mod dns;
pub mod fec;
pub mod mainland;
pub mod router;

/// Explicitly select the same audited classical TLS provider on Linux and Android.
/// Ring supports TLS 1.3 but does not offer hybrid post-quantum groups.
#[allow(deprecated)]
pub fn crypto_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    std::sync::Arc::new(rustls::crypto::ring::default_provider())
}
