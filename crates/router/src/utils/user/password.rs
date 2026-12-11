use argon2::{
    password_hash::{
        rand_core::OsRng, Error as argon2Err, PasswordHash, PasswordHasher, PasswordVerifier,
        SaltString,
    },
    Argon2,
};
use common_utils::{
    crypto::{self, GenerateDigest},
    errors::CustomResult,
    secret::{ExposeSecret, PeekSecret},
};
use error_stack::ResultExt;
use hyperswitch_masking::Secret;
use rand::{seq::SliceRandom, Rng};
use redis_interface::RedisKey;

use crate::{
    consts,
    core::errors::{UserErrors, UserResult},
    routes::SessionState,
    types::domain,
};

pub fn generate_password_hash(
    password: Secret<String>,
) -> CustomResult<Secret<String>, UserErrors> {
    generate_password_hash_inner(password).map(Secret::new)
}

// deja: the Argon2 salt is random (OsRng), so the hash is non-deterministic. On
// replay the recorded user row never matches (the `users` INSERT then executes
// LIVE, collides with the record-phase user, and signup rolls everything back ->
// HE_00). Record/replay the hash string so the user row is reproducible. The
// annotated fn returns a PLAIN String (not Secret) on purpose: masking::Secret
// serializes lossily to "***", which would record/replay a useless masked value;
// the plain String records the real hash losslessly. The `password` arg still
// masks to "***" in the recorded args — that's fine, it's consistent across
// record/replay and avoids leaking the secret.
#[cfg_attr(
    feature = "deja",
    deja::id(
        component = "router::user::password",
        operation = "generate_password_hash",
        // Typed codec so a recorded `UserErrors` replays as the same error.
        codec = deja::codec::ResultCodec::<String, UserErrors>,
        // `is_correct_password` must parse a PHC string, so real Argon2 hashes
        // derived material; a later check then answers `Ok(false)`, not an error.
        on_miss = {
            use common_utils::synth_shape::Synthesize as _;
            let material = __deja_miss.alphanumeric(32);
            match SaltString::encode_b64(&deja::synth::bytes::<16>(&__deja_miss)).and_then(
                |salt| {
                    Argon2::default()
                        .hash_password(material.as_bytes(), &salt)
                        .map(|hash| hash.to_string())
                },
            ) {
                Ok(hash) => Ok(hash),
                // Unreachable for a well-formed 16-byte salt; keeps the arm total.
                Err(_) => Err(UserErrors::InternalServerError.into()),
            }
        },
    )
)]
fn generate_password_hash_inner(password: Secret<String>) -> CustomResult<String, UserErrors> {
    let salt = SaltString::generate(&mut OsRng);

    let argon2 = Argon2::default();
    let password_hash = argon2
        .hash_password(password.expose_secret().as_bytes(), &salt)
        .change_context(UserErrors::InternalServerError)?;
    Ok(password_hash.to_string())
}

// deja: a recording holds the password and its hash as stand-ins, and Argon2 cannot verify
// one stand-in against another. Replay is given the answer the real values gave. A check the
// recording has no answer for says the password is wrong.
#[cfg_attr(
    feature = "deja",
    deja::instrument(
        component = "router::user::password",
        operation = "is_correct_password",
        codec = deja::codec::ResultCodec::<bool, UserErrors>,
        args = serde_json::json!({
            "candidate": router_env::deja_stand_in::capture(candidate),
            "password": router_env::deja_stand_in::capture(password),
        }),
        on_miss = Ok(false),
    )
)]
pub fn is_correct_password(
    candidate: &Secret<String>,
    password: &Secret<String>,
) -> CustomResult<bool, UserErrors> {
    let password = password.peek_secret();
    let parsed_hash =
        PasswordHash::new(password).change_context(UserErrors::InternalServerError)?;
    let result =
        Argon2::default().verify_password(candidate.peek_secret().as_bytes(), &parsed_hash);
    match result {
        Ok(_) => Ok(true),
        Err(argon2Err::Password) => Ok(false),
        Err(e) => Err(e),
    }
    .change_context(UserErrors::InternalServerError)
}

pub fn get_index_for_correct_recovery_code(
    candidate: &Secret<String>,
    recovery_codes: &[Secret<String>],
) -> CustomResult<Option<usize>, UserErrors> {
    for (index, recovery_code) in recovery_codes.iter().enumerate() {
        let is_match = is_correct_password(candidate, recovery_code)?;
        if is_match {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

pub fn get_temp_password() -> Secret<String> {
    Secret::new(get_temp_password_inner())
}

// deja: the temporary password is emailed to the user, so it reaches an outbound
// request and must be reproducible on replay. Returns a plain `String` because
// masking::Secret serializes lossily to "***" -- see
// `generate_password_hash_inner`. The caller re-wraps immediately.
#[cfg_attr(feature = "deja", track_caller)]
#[cfg_attr(
    feature = "deja",
    deja::id(
        component = "router::user::password",
        operation = "get_temp_password",
        on_miss = { use common_utils::synth_shape::Synthesize as _; __deja_miss.uuid().to_string() },
        codec = SerdeCodec,
    )
)]
fn get_temp_password_inner() -> String {
    let uuid_pass = common_utils::generate_uuid_v4().to_string();

    #[allow(
        clippy::disallowed_methods,
        reason = "this function IS the seam: the whole password is recorded as one value"
    )]
    let mut rng = rand::thread_rng();

    let special_chars: Vec<char> = "!@#$%^&*()-_=+[]{}|;:,.<>?".chars().collect();
    let special_char = special_chars.choose(&mut rng).unwrap_or(&'@');

    format!(
        "{}{}{}{}{}",
        uuid_pass,
        rng.gen_range('A'..='Z'),
        special_char,
        rng.gen_range('a'..='z'),
        rng.gen_range('0'..='9'),
    )
}

fn get_email_key(prefix: &str, email: &domain::UserEmail) -> UserResult<RedisKey> {
    let email_hash = crypto::Sha256
        .generate_digest(email.clone().get_secret().expose_secret().as_bytes())
        .change_context(UserErrors::InternalServerError)?;
    Ok(format!("{prefix}{}", hex::encode(email_hash)).into())
}

fn get_signin_attempts_key(email: &domain::UserEmail) -> UserResult<RedisKey> {
    get_email_key(consts::user::REDIS_PASSWORD_ATTEMPTS_PREFIX, email)
}

fn get_forgot_password_attempts_key(email: &domain::UserEmail) -> UserResult<RedisKey> {
    get_email_key(consts::user::REDIS_FORGOT_PASSWORD_ATTEMPTS_PREFIX, email)
}

pub async fn get_signin_attempts_from_redis(
    state: &SessionState,
    email: &domain::UserEmail,
) -> UserResult<i64> {
    let redis_conn = super::get_redis_connection_for_global_tenant(state)?;
    redis_conn
        .get_key::<Option<i64>>(&get_signin_attempts_key(email)?)
        .await
        .change_context(UserErrors::InternalServerError)
        .map(|v| v.unwrap_or(0))
}

pub async fn increment_signin_attempts_in_redis(
    state: &SessionState,
    email: &domain::UserEmail,
) -> UserResult<i64> {
    let redis_conn = super::get_redis_connection_for_global_tenant(state)?;
    let key = get_signin_attempts_key(email)?;
    let lock_duration_in_secs = state.conf.user.password_lock_duration_in_secs;

    let attempts = redis_conn
        .increment_key_with_expiry(&key, lock_duration_in_secs)
        .await
        .change_context(UserErrors::InternalServerError)?;
    redis_conn
        .set_expiry(&key, lock_duration_in_secs)
        .await
        .change_context(UserErrors::InternalServerError)?;

    Ok(attempts)
}

pub async fn delete_signin_attempts_from_redis(
    state: &SessionState,
    email: &domain::UserEmail,
) -> UserResult<()> {
    let redis_conn = super::get_redis_connection_for_global_tenant(state)?;
    redis_conn
        .delete_key(&get_signin_attempts_key(email)?)
        .await
        .change_context(UserErrors::InternalServerError)
        .map(|_| ())
}

pub async fn increment_forgot_password_attempts_in_redis(
    state: &SessionState,
    email: &domain::UserEmail,
) -> UserResult<i64> {
    let redis_conn = super::get_redis_connection_for_global_tenant(state)?;
    redis_conn
        .increment_key_with_expiry(
            &get_forgot_password_attempts_key(email)?,
            state.conf.user.forgot_password_attempts_window_in_secs,
        )
        .await
        .change_context(UserErrors::InternalServerError)
}

#[cfg(all(test, feature = "deja"))]
mod deja_tests {
    use super::UserErrors;

    type Seam = deja::codec::ResultCodec<String, UserErrors>;

    fn capture(
        value: &common_utils::errors::CustomResult<String, UserErrors>,
    ) -> (serde_json::Value, bool) {
        <Seam as deja::codec::ReplayCodec>::capture(value)
    }

    fn reconstruct(
        recorded: serde_json::Value,
    ) -> Option<common_utils::errors::CustomResult<String, UserErrors>> {
        <Seam as deja::codec::ReplayCodec>::reconstruct(recorded)
    }

    /// A captured `Err` records its variant as `kind` and reconstructs as it.
    #[test]
    fn a_captured_error_round_trips_as_its_variant() {
        let (recorded, is_error) = capture(&Err(UserErrors::InternalServerError.into()));
        assert!(is_error, "an Err must be captured as an error");
        assert_eq!(
            recorded.get("kind").and_then(serde_json::Value::as_str),
            Some("InternalServerError"),
            "the recorded kind must name the variant: {recorded}"
        );
        let Some(Err(report)) = reconstruct(recorded) else {
            panic!("a captured error must reconstruct as an error");
        };
        assert!(matches!(
            report.current_context(),
            UserErrors::InternalServerError
        ));
    }

    /// A recorded error rebuilds as its variant; a sentinel or unknown `kind` refuses.
    #[test]
    fn a_recorded_error_rebuilds_its_variant() {
        let rebuilt = reconstruct(serde_json::json!({
            "version": 1,
            "result": "Err",
            "kind": "InternalServerError",
            "message": "User InternalServerError",
        }))
        .expect("a typed error must reconstruct");
        let Err(report) = &rebuilt else {
            panic!("a recorded error must rebuild as an error");
        };
        assert!(
            matches!(report.current_context(), UserErrors::InternalServerError),
            "the rebuilt error must carry the recorded variant"
        );

        assert!(
            reconstruct(serde_json::json!({"deja_err": "InternalServerError"})).is_none(),
            "the Ok-only sentinel names no variant and must refuse"
        );
        assert!(
            reconstruct(serde_json::json!({
                "version": 1,
                "result": "Err",
                "kind": "NotAVariant",
                "message": "",
            }))
            .is_none(),
            "a kind naming no variant must refuse rather than fabricate one"
        );
    }

    /// The seam's attribute selects the typed codec; read from source, since the
    /// macro expansion is not observable at run time.
    #[test]
    fn the_seam_selects_the_typed_result_codec() {
        let source = include_str!("password.rs");
        let (_, after_operation) = source
            .split_once("operation = \"generate_password_hash\",")
            .expect("the seam must declare its operation");
        let (declaration, _) = after_operation
            .split_once(")]")
            .expect("the seam's attribute must be closed");
        assert!(
            declaration.contains("codec = deja::codec::ResultCodec::<String, UserErrors>"),
            "the password-hash seam must select the typed result codec, or a \
             recorded failure replays as an unreconstructable sentinel: {declaration}"
        );
    }
}
