use hyperswitch_masking::{PeekInterface, Secret, Strategy};
use serde::{Deserialize, Serialize, Serializer};

#[derive(Clone, PartialEq, Debug, Deserialize)]
/// Represents a hashed string using blake3's hashing strategy.
pub struct HashedString<T: Strategy<String>>(Secret<String, T>);

impl<T: Strategy<String>> Serialize for HashedString<T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        hashed(self.0.peek()).serialize(serializer)
    }
}

/// The BLAKE3 digest of `value`, in hex.
//
// deja: a recorded boundary. A recording replaces `value` with a stand-in, whose digest differs;
// replay is handed the recorded digest. The args hold the value as text so the recording's
// stand-in rewrite swaps it, and a changed value still diverges.
#[cfg_attr(feature = "deja", track_caller)]
#[cfg_attr(
    feature = "deja",
    deja::boundary(
        component = "common_utils::hashing",
        operation = "blake3_hash",
        replay = Substitute,
        effect = Function,
        codec = SerdeCodec,
        args = serde_json::json!({ "value": value }),
        on_miss = blake3::hash(value.as_bytes()).to_hex().to_string(),
    )
)]
fn hashed(value: &str) -> String {
    blake3::hash(value.as_bytes()).to_hex().to_string()
}

impl<T: Strategy<String>> From<Secret<String, T>> for HashedString<T> {
    fn from(value: Secret<String, T>) -> Self {
        Self(value)
    }
}
