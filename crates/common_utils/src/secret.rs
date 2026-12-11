//! Opening of secrets.
//!
//! This module is the one place where a secret is opened. Everything else in the
//! workspace reaches the inner value of a secret through the traits defined here,
//! and never through the `hyperswitch_masking` interfaces directly.

use hyperswitch_masking::{ExposeInterface, ExposeOptionInterface, PeekInterface};

/// Borrow the inner value of a secret.
///
/// The one place where [`PeekInterface::peek`] is called.
pub trait PeekSecret<S> {
    /// Provide a reference to the inner value of the secret.
    fn peek_secret(&self) -> &S;
}

impl<S, T> PeekSecret<S> for T
where
    T: PeekInterface<S> + ?Sized,
{
    #[inline]
    fn peek_secret(&self) -> &S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        self.peek()
    }
}

/// Consume a secret and take its inner value.
///
/// The one place where [`ExposeInterface::expose`] is called.
pub trait ExposeSecret<S> {
    /// Consume the secret and return the inner value.
    fn expose_secret(self) -> S;
}

impl<S, T> ExposeSecret<S> for T
where
    T: ExposeInterface<S>,
{
    #[inline]
    fn expose_secret(self) -> S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        self.expose()
    }
}

/// Consume an optional secret and take its inner value.
///
/// The one place where [`ExposeOptionInterface::expose_option`] is called.
pub trait ExposeSecretOption<S> {
    /// Consume the optional secret and return the inner value.
    fn expose_secret_option(self) -> S;
}

impl<S, T> ExposeSecretOption<S> for T
where
    T: ExposeOptionInterface<S>,
{
    #[inline]
    fn expose_secret_option(self) -> S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        self.expose_option()
    }
}

#[cfg(test)]
mod tests {
    use hyperswitch_masking::{ExposeInterface, ExposeOptionInterface, PeekInterface, Secret};

    use super::{ExposeSecret, ExposeSecretOption, PeekSecret};

    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "compares each seam method against the raw call it wraps"
    )]
    fn seam_methods_return_what_the_raw_ones_do() {
        let secret: Secret<String> = Secret::new("s3cr3t".to_string());

        assert_eq!(secret.peek_secret(), secret.peek());
        assert_eq!(secret.clone().expose_secret(), secret.clone().expose());

        let some_secret = Some(secret);
        assert_eq!(
            some_secret.clone().expose_secret_option(),
            some_secret.expose_option()
        );

        let no_secret: Option<Secret<String>> = None;
        assert_eq!(
            no_secret.clone().expose_secret_option(),
            no_secret.expose_option()
        );
    }
}
