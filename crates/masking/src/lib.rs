//! The masking library as hyperswitch uses it.
//!
//! Everything is re-exported from the masking library unchanged, except the three traits that
//! open a secret: [`PeekInterface`], [`ExposeInterface`] and [`ExposeOptionInterface`]. They
//! have the same names and methods here, so no call site changes, but every opening passes
//! through [`opening`] first. That is the one place that knows a secret is about to be used.
//!
//! Nothing here records anything. A recorder installs an [`opening::Hook`]; with none
//! installed an opening costs one atomic load.

use std::panic::Location;

pub use upstream::*;

pub mod unobserved {
    //! The masking library's own opening traits, which report nothing. For code that uses
    //! these wrappers only to keep a value out of logs, such as a recorder holding a request
    //! it is about to record: opening those is not a use of a secret.
    pub use upstream::{ExposeInterface, ExposeOptionInterface, PeekInterface};
}

pub mod opening {
    //! Where the openings of secrets are reported.

    use std::{any::Any, panic::Location, sync::OnceLock};

    /// Told of every secret that is opened, as it is opened.
    pub trait Hook: Send + Sync {
        /// `value` is the secret's content, `type_name` its type, `at` the place that opened
        /// it.
        fn opened(&self, value: &dyn Any, type_name: &'static str, at: &'static Location<'static>);
    }

    static HOOK: OnceLock<&'static dyn Hook> = OnceLock::new();

    /// Installs the process's hook. Returns `false` when one is installed already.
    pub fn install(hook: &'static dyn Hook) -> bool {
        HOOK.set(hook).is_ok()
    }

    #[inline]
    pub(crate) fn report<S: 'static>(value: &S, at: &'static Location<'static>) {
        if let Some(hook) = HOOK.get() {
            hook.opened(value, std::any::type_name::<S>(), at);
        }
    }
}

/// Interface to expose a reference to an inner secret.
pub trait PeekInterface<S> {
    /// Only method providing access to the secret value.
    fn peek(&self) -> &S;

    /// Provide a mutable reference to the inner value.
    fn peek_mut(&mut self) -> &mut S;
}

/// Interface that consumes a secret and returns the inner value.
pub trait ExposeInterface<S> {
    /// Consume the secret and return the inner value.
    fn expose(self) -> S;
}

/// Interface that consumes an optional secret and returns the value.
pub trait ExposeOptionInterface<S> {
    /// Expose option.
    fn expose_option(self) -> S;
}

impl<S: 'static, I: Strategy<S>> PeekInterface<S> for Secret<S, I> {
    #[track_caller]
    fn peek(&self) -> &S {
        let value = upstream::PeekInterface::peek(self);
        opening::report(value, Location::caller());
        value
    }

    fn peek_mut(&mut self) -> &mut S {
        upstream::PeekInterface::peek_mut(self)
    }
}

impl<S: ZeroizableSecret + 'static, I> PeekInterface<S> for StrongSecret<S, I> {
    #[track_caller]
    fn peek(&self) -> &S {
        let value = upstream::PeekInterface::peek(self);
        opening::report(value, Location::caller());
        value
    }

    fn peek_mut(&mut self) -> &mut S {
        upstream::PeekInterface::peek_mut(self)
    }
}

impl<S: 'static, I: Strategy<S>> ExposeInterface<S> for Secret<S, I> {
    #[track_caller]
    fn expose(self) -> S {
        let value = upstream::ExposeInterface::expose(self);
        opening::report(&value, Location::caller());
        value
    }
}

impl<S: Clone + 'static, I: Strategy<S>> ExposeOptionInterface<Option<S>> for Option<Secret<S, I>> {
    #[track_caller]
    fn expose_option(self) -> Option<S> {
        let at = Location::caller();
        self.map(|secret| {
            let value = upstream::ExposeInterface::expose(secret);
            opening::report(&value, at);
            value
        })
    }
}
