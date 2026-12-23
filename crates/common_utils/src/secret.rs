//! Opening of secrets.
//!
//! This module is the one place where a secret is opened. Everything else in the
//! workspace reaches the inner value of a secret through the traits defined here,
//! and never through the `hyperswitch_masking` interfaces directly.
//!
//! Once opened, a secret is plain data that no type describes: it can be copied into a URL, a
//! header or a JSON document. So each opening is reported to the recorder, which then knows
//! the value to look for in what the request records.

use hyperswitch_masking as masking;

/// Reports an opened secret to the recorder. Does nothing unless the request that opened it
/// is being recorded. `I` is the secret's masking strategy: that is what the type says about
/// the kind of secret it is, and the recorder gives a strategy that has a stand-in of its own
/// that one.
#[inline]
fn opened<S: 'static, I>(_secret: &S) {
    #[cfg(feature = "deja")]
    router_env::deja_stand_in::opened(_secret, std::any::type_name::<I>());
}

/// Tells the recorder every secret `value` holds by its type, so that a copy of one that no
/// code opens (a field of a parsed response) is replaced too. Does nothing unless the request
/// it is called in is being recorded.
#[inline]
pub fn learn<T: serde::Serialize + ?Sized>(_value: &T) {
    #[cfg(feature = "deja")]
    router_env::deja_stand_in::learn_secrets(_value);
}

/// Borrow the inner value of a secret.
///
/// The one place where [`masking::PeekInterface::peek`] is called.
pub trait PeekInterface<S> {
    /// Provide a reference to the inner value of the secret.
    fn peek(&self) -> &S;
}

impl<S, T> PeekInterface<S> for T
where
    S: 'static,
    T: masking::PeekInterface<S> + masking::MaskedWith + ?Sized,
{
    #[inline]
    fn peek(&self) -> &S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        let secret = masking::PeekInterface::peek(self);
        opened::<S, T::Strategy>(secret);
        secret
    }
}

/// Consume a secret and take its inner value.
///
/// The one place where [`masking::ExposeInterface::expose`] is called.
pub trait ExposeInterface<S> {
    /// Consume the secret and return the inner value.
    fn expose(self) -> S;
}

impl<S, T> ExposeInterface<S> for T
where
    S: 'static,
    T: masking::ExposeInterface<S> + masking::MaskedWith,
{
    #[inline]
    fn expose(self) -> S {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        let secret = masking::ExposeInterface::expose(self);
        opened::<S, T::Strategy>(&secret);
        secret
    }
}

/// Consume an optional secret and take its inner value.
///
/// The one place where [`masking::ExposeOptionInterface::expose_option`] is called.
pub trait ExposeOptionInterface<S> {
    /// Consume the optional secret and return the inner value.
    fn expose_option(self) -> S;
}

impl<S, I> ExposeOptionInterface<Option<S>> for Option<masking::Secret<S, I>>
where
    S: Clone + 'static,
    I: masking::Strategy<S>,
{
    #[inline]
    fn expose_option(self) -> Option<S> {
        #[allow(clippy::disallowed_methods, reason = "this function IS the seam")]
        let secret = masking::ExposeOptionInterface::expose_option(self);
        opened::<Option<S>, I>(&secret);
        secret
    }
}

/// Whether a caller's `candidate` is the `secret` we hold; replay gets the recorded answer.
#[cfg_attr(
    feature = "deja",
    deja::instrument(
        component = "common_utils::secret",
        operation = "matches",
        codec = SerdeCodec,
        args = serde_json::json!({ "candidate": candidate }),
        on_miss = candidate == secret.peek(),
    )
)]
pub fn matches(candidate: &str, secret: &masking::Secret<String>) -> bool {
    candidate == secret.peek()
}

/// A plain value built from secrets, by name.
///
/// A function that takes a secret and gives plain data makes a value no type describes and
/// nobody opened: the first digits of a card, a year written in full, a name joined from its
/// parts. A recording must not hold it, and replay, which runs on stand-ins, builds a
/// different one. So such a function is written as a closure with a name, and run through
/// [`derive`]: the recording then holds the closure's name and its inputs in place of every
/// copy of the output, and replay builds the output itself.
pub struct Closure {
    /// The name a recording knows the closure by.
    pub name: &'static str,
    build: fn(&[&str]) -> String,
}

impl std::fmt::Debug for Closure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Closure").field("name", &self.name).finish()
    }
}

/// The closures. A recording names them, so a name is never reused for another function.
pub mod closures {
    use super::Closure;

    /// A first and a last name as one.
    pub static FULL_NAME: Closure = Closure {
        name: "full_name",
        build: |parts| parts.join(" "),
    };

    /// A key as it is shown: its first two and last two characters, the rest starred. A key of
    /// four characters or fewer is starred whole.
    pub static MASKED_KEY: Closure = Closure {
        name: "masked_key",
        build: |parts| {
            let key = parts.concat();
            let len = key.chars().count();
            if len <= 4 {
                return "*".repeat(key.len());
            }
            key.chars()
                .enumerate()
                .map(|(at, ch)| if at < 2 || at >= len - 2 { ch } else { '*' })
                .collect()
        },
    };

    /// A card's expiry year in four digits.
    pub static YEAR_4_DIGIT: Closure = Closure {
        name: "year_4_digit",
        build: |parts| {
            let year = parts.concat();
            if year.len() == 2 {
                format!("20{year}")
            } else {
                year
            }
        },
    };

    /// The first eight digits of a card number.
    pub static CARD_PREFIX_8: Closure = Closure {
        name: "card_prefix_8",
        build: |parts| parts.concat().chars().take(8).collect(),
    };

    /// A phone number with its country code, which is plain, in front.
    pub static PHONE_WITH_COUNTRY_CODE: Closure = Closure {
        name: "phone_with_country_code",
        build: |parts| parts.concat(),
    };

    /// A phone number after its country code, which is plain, and a `#`.
    pub static PHONE_WITH_HASH_COUNTRY_CODE: Closure = Closure {
        name: "phone_with_hash_country_code",
        build: |parts| parts.join("#"),
    };

    /// An API key: the environment's prefix, which is plain, a `_` and the random text.
    pub static API_KEY: Closure = Closure {
        name: "api_key",
        build: |parts| parts.join("_"),
    };

    /// The first twelve characters of an API key, joined as [`API_KEY`] joins it.
    pub static API_KEY_PREFIX_12: Closure = Closure {
        name: "api_key_prefix_12",
        build: |parts| parts.join("_").chars().take(12).collect(),
    };

    /// The length [`KEY_PREFIX_4`] is named by.
    pub const KEY_PREFIX_4_LEN: usize = 4;

    /// The first four characters of a key, shown where the key itself is not.
    pub static KEY_PREFIX_4: Closure = Closure {
        name: "key_prefix_4",
        build: |parts| parts.concat().chars().take(KEY_PREFIX_4_LEN).collect(),
    };

    #[cfg(feature = "deja")]
    pub(super) static ALL: [&Closure; 9] = [
        &FULL_NAME,
        &MASKED_KEY,
        &YEAR_4_DIGIT,
        &CARD_PREFIX_8,
        &PHONE_WITH_COUNTRY_CODE,
        &PHONE_WITH_HASH_COUNTRY_CODE,
        &API_KEY,
        &API_KEY_PREFIX_12,
        &KEY_PREFIX_4,
    ];
}

/// One input of a [`Closure`].
#[derive(Debug, Clone, Copy)]
pub enum Part<'a> {
    /// An opened secret.
    Secret(&'a str),
    /// Text no type calls a secret, joined with one: a recording holds it as it is.
    Plain(&'a str),
}

impl<'a> Part<'a> {
    fn text(self) -> &'a str {
        match self {
            Self::Secret(text) | Self::Plain(text) => text,
        }
    }
}

/// What `closure` builds from `inputs`, which are opened secrets.
///
/// The one way a plain value is built from a secret. See [`Closure`].
pub fn derive(closure: &'static Closure, inputs: &[&str]) -> String {
    let parts: Vec<Part<'_>> = inputs.iter().copied().map(Part::Secret).collect();
    derive_parts(closure, &parts)
}

/// [`derive`], for a value joined from secrets and plain text.
pub fn derive_parts(closure: &'static Closure, parts: &[Part<'_>]) -> String {
    let inputs: Vec<&str> = parts.iter().map(|part| part.text()).collect();
    let built = (closure.build)(&inputs);
    #[cfg(feature = "deja")]
    {
        use router_env::deja_stand_in::Part as Input;
        defined(closure.name, &inputs);
        let parts: Vec<Input<'_>> = parts
            .iter()
            .map(|part| match *part {
                Part::Secret(text) => Input::Secret(text),
                Part::Plain(text) => Input::Plain(text),
            })
            .collect();
        router_env::deja_stand_in::derived(closure.name, &parts, &built);
    }
    built
}

/// A recording's note that `closure` ran on `inputs`. It holds no output: replay runs the
/// closure itself.
#[cfg(feature = "deja")]
#[deja::instrument(
    component = "common_utils::secret",
    operation = "derive",
    replay = Execute,
    args = serde_json::json!({ "closure": closure, "inputs": inputs }),
)]
fn defined(closure: &str, inputs: &[&str]) {}

/// `text`, a recorded answer, with every hole in it replaced by what its closure builds from
/// the inputs the hole carries. `None` when it holds no hole. Replay runs this over the
/// recorded answers before the application is given any of them.
#[cfg(feature = "deja")]
pub fn resolve_recorded(text: &str) -> Option<String> {
    router_env::deja_stand_in::resolve_holes(text, &|name, inputs| {
        let closure = closures::ALL.iter().find(|closure| closure.name == name)?;
        let inputs: Vec<&str> = inputs.iter().map(String::as_str).collect();
        Some((closure.build)(&inputs))
    })
}

#[cfg(test)]
mod tests {
    use hyperswitch_masking::{self as masking, Secret};

    use super::{ExposeInterface, ExposeOptionInterface, PeekInterface};

    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "compares each seam method against the raw call it wraps"
    )]
    fn seam_methods_return_what_the_raw_ones_do() {
        let secret: Secret<String> = Secret::new("s3cr3t".to_string());

        assert_eq!(secret.peek(), masking::PeekInterface::peek(&secret));
        assert_eq!(
            secret.clone().expose(),
            masking::ExposeInterface::expose(secret.clone())
        );

        let some_secret = Some(secret);
        assert_eq!(
            some_secret.clone().expose_option(),
            masking::ExposeOptionInterface::expose_option(some_secret)
        );

        let no_secret: Option<Secret<String>> = None;
        assert_eq!(
            no_secret.clone().expose_option(),
            masking::ExposeOptionInterface::expose_option(no_secret)
        );
    }

    #[test]
    fn learning_outside_a_recorded_request_does_nothing() {
        #[derive(serde::Serialize)]
        struct Response {
            id: String,
            client_secret: Secret<String>,
        }
        let response = Response {
            id: "pi_123".to_string(),
            client_secret: Secret::new("pi_123_secret_Tq9mZk4Lw2".to_string()),
        };
        super::learn(&response);
        assert_eq!(response.client_secret.peek(), "pi_123_secret_Tq9mZk4Lw2");
    }

    #[test]
    fn matches_only_the_secret_we_hold() {
        use super::matches;

        let held: Secret<String> = Secret::new("s3cr3t".to_string());
        assert!(matches("s3cr3t", &held));
        assert!(!matches("s3cr3T", &held));
        assert!(!matches("", &held));

        let empty: Secret<String> = Secret::new(String::new());
        assert!(matches("", &empty));
        assert!(!matches("s3cr3t", &empty));
    }

    #[test]
    fn closures_build_what_the_code_they_replace_built() {
        use super::{closures, derive};

        assert_eq!(
            derive(&closures::FULL_NAME, &["Jane", "Carter"]),
            "Jane Carter"
        );
        assert_eq!(
            derive(&closures::MASKED_KEY, &["abcdefghijklm"]),
            "ab*********lm"
        );
        assert_eq!(derive(&closures::MASKED_KEY, &["abcd"]), "****");
        assert_eq!(derive(&closures::YEAR_4_DIGIT, &["30"]), "2030");
        assert_eq!(derive(&closures::YEAR_4_DIGIT, &["2030"]), "2030");
        assert_eq!(
            derive(&closures::CARD_PREFIX_8, &["4000056655665556"]),
            "40000566"
        );
        assert_eq!(derive(&closures::KEY_PREFIX_4, &["Tq9mZk4Lw2"]), "Tq9m");
        assert_eq!(derive(&closures::KEY_PREFIX_4, &["Tq9"]), "Tq9");
    }

    #[test]
    fn closures_join_a_secret_and_plain_text_as_the_code_they_replace_did() {
        use super::{closures, derive_parts, Part};

        let (code, number) = ("+91", "9876543210");
        assert_eq!(
            derive_parts(
                &closures::PHONE_WITH_COUNTRY_CODE,
                &[Part::Plain(code), Part::Secret(number)]
            ),
            format!("{code}{number}")
        );
        let code = code.trim_start_matches('+');
        assert_eq!(
            derive_parts(
                &closures::PHONE_WITH_HASH_COUNTRY_CODE,
                &[Part::Plain(code), Part::Secret(number)]
            ),
            format!("{}#{}", code, number)
        );
        let (env, key) = ("snd", "Zq8Lm2Xy");
        assert_eq!(
            derive_parts(&closures::API_KEY, &[Part::Plain(env), Part::Secret(key)]),
            format!("{env}_{key}")
        );
        let key = "Zq8Lm2XyTq9mZk4Lw2";
        assert_eq!(
            derive_parts(
                &closures::API_KEY_PREFIX_12,
                &[Part::Plain(env), Part::Secret(key)]
            ),
            format!("{env}_{key}").chars().take(12).collect::<String>()
        );
        assert_eq!(
            derive_parts(&closures::API_KEY_PREFIX_12, &[Part::Secret(key)]),
            "Zq8Lm2XyTq9m"
        );
    }

    #[cfg(feature = "deja")]
    #[test]
    fn a_recorded_hole_is_resolved_by_the_closure_it_names() {
        use super::{closures, resolve_recorded};

        for (closure, built) in [
            (&closures::PHONE_WITH_COUNTRY_CODE, "+918527419630"),
            (&closures::PHONE_WITH_HASH_COUNTRY_CODE, "+91#8527419630"),
            (&closures::API_KEY, "+91_8527419630"),
        ] {
            let hole = router_env::deja_stand_in::hole(closure.name, &["+91", "8527419630"]);
            let resolved = resolve_recorded(&format!("phone {hole}."));
            assert_eq!(resolved, Some(format!("phone {built}.")));
        }
    }
}
