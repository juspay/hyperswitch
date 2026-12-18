//! Constants for the vault proxy.

/// The caller's Content-Length is dropped, as the body changes; the HTTP client sends the final
/// body's length instead, so that length is what a signed Content-Length covers.
pub const CONTENT_LENGTH: &str = "content-length";

/// The body is sent with a known length, never chunked, so there is no Transfer-Encoding to sign.
pub const TRANSFER_ENCODING: &str = "transfer-encoding";

/// Headers the vault proxy sets itself, as interpolation and transformation change the body.
pub const BODY_HEADERS: [&str; 3] = ["content-type", CONTENT_LENGTH, TRANSFER_ENCODING];

/// The smallest RSA modulus accepted, the minimum PCI DSS treats as strong cryptography.
pub const MIN_RSA_KEY_BITS: usize = 2048;
