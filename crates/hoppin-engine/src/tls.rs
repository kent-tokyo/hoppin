//! The TLS provider for the client libraries that take the process's own.

/// Both `ring` and `aws-lc-rs` are built in (different libraries ask for
/// each), so rustls cannot choose one by itself and panics on the first
/// connection unless one is installed.
pub(crate) fn install_default_provider() {
    // An error means one is installed already.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}
