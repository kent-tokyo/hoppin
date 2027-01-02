//! The TLS provider for the client libraries that take the process's own.

/// Names the provider, so that rustls does not have to choose: it panics on
/// the first connection when a dependency builds in a second one.
pub(crate) fn install_default_provider() {
    // An error means one is installed already.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}
