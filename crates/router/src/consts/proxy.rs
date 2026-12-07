//! Constants for the vault proxy.

/// The caller's Content-Length is dropped, as the body changes; the HTTP client sends the final
/// body's length instead, so that length is what a signed Content-Length covers.
pub const CONTENT_LENGTH: &str = "content-length";

/// The body is sent with a known length, never chunked, so there is no Transfer-Encoding to sign.
pub const TRANSFER_ENCODING: &str = "transfer-encoding";

/// The proxy adds its own Via to every request, so a caller's Via is not the only one sent and
/// cannot be signed, and a signature cannot be written to it.
pub const VIA: &str = "via";

/// Headers the vault proxy sets itself, as interpolation and transformation change the body.
pub const BODY_HEADERS: [&str; 3] = ["content-type", CONTENT_LENGTH, TRANSFER_ENCODING];

/// The smallest RSA modulus accepted, the minimum PCI DSS treats as strong cryptography.
pub const MIN_RSA_KEY_BITS: usize = 2048;

/// The shortest HMAC key accepted: 112 bits, the same strength as the smallest RSA modulus.
pub const MIN_HMAC_KEY_BYTES: usize = 14;
