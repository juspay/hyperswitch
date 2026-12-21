//! Opening of secrets.
//!
//! This module is the one place where a secret is opened. It offers the interfaces of
//! `hyperswitch_masking` that open a secret, under the same names and with the same methods,
//! and everything else in the workspace imports them from here.

/// Borrow the inner value of a secret.
///
/// The one place where [`hyperswitch_masking::PeekInterface::peek`] is called.
pub trait PeekInterface<S> {
    /// Provide a reference to the inner value of the secret.
    fn peek(&self) -> &S;
}

impl<S, T> PeekInterface<S> for T
where
    T: hyperswitch_masking::PeekInterface<S> + ?Sized,
{
    #[inline]
    fn peek(&self) -> &S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        hyperswitch_masking::PeekInterface::peek(self)
    }
}

/// Consume a secret and take its inner value.
///
/// The one place where [`hyperswitch_masking::ExposeInterface::expose`] is called.
pub trait ExposeInterface<S> {
    /// Consume the secret and return the inner value.
    fn expose(self) -> S;
}

impl<S, T> ExposeInterface<S> for T
where
    T: hyperswitch_masking::ExposeInterface<S>,
{
    #[inline]
    fn expose(self) -> S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        hyperswitch_masking::ExposeInterface::expose(self)
    }
}

/// Consume an optional secret and take its inner value.
///
/// The one place where [`hyperswitch_masking::ExposeOptionInterface::expose_option`] is
/// called.
pub trait ExposeOptionInterface<S> {
    /// Consume the optional secret and return the inner value.
    fn expose_option(self) -> S;
}

impl<S, T> ExposeOptionInterface<S> for T
where
    T: hyperswitch_masking::ExposeOptionInterface<S>,
{
    #[inline]
    fn expose_option(self) -> S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        hyperswitch_masking::ExposeOptionInterface::expose_option(self)
    }
}

#[cfg(test)]
mod tests {
    use hyperswitch_masking::Secret;

    use super::{ExposeInterface, ExposeOptionInterface, PeekInterface};

    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "compares each seam method against the library's method it wraps"
    )]
    fn seam_methods_return_what_the_library_ones_do() {
        let secret: Secret<String> = Secret::new("s3cr3t".to_string());

        assert_eq!(
            secret.peek(),
            hyperswitch_masking::PeekInterface::peek(&secret)
        );
        assert_eq!(
            secret.clone().expose(),
            hyperswitch_masking::ExposeInterface::expose(secret.clone())
        );

        let some_secret = Some(secret);
        assert_eq!(
            some_secret.clone().expose_option(),
            hyperswitch_masking::ExposeOptionInterface::expose_option(some_secret)
        );

        let no_secret: Option<Secret<String>> = None;
        assert_eq!(
            no_secret.clone().expose_option(),
            hyperswitch_masking::ExposeOptionInterface::expose_option(no_secret)
        );
    }
}
