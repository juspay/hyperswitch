use common_utils::crypto::{GenerateDigest, Sha256};

const GRAFANA_LOGIN_PREFIX: &str = "cc_";
const MAX_EMAIL_LENGTH: usize = 320;

pub fn generate_grafana_login(email: &str) -> Option<String> {
    if email.is_empty() || email.len() > MAX_EMAIL_LENGTH {
        return None;
    }
    let digest = Sha256.generate_digest(email.as_bytes()).ok()?;
    Some(
        digest
            .iter()
            .fold(GRAFANA_LOGIN_PREFIX.to_owned(), |login, byte| {
                format!("{login}{byte:02x}")
            }),
    )
}
