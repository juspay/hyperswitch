use hyperswitch_masking::{PeekInterface, Secret};

#[derive(Clone, Debug)]
pub struct EffectiveHashKey(Option<Secret<String>>);

impl From<Option<Secret<String>>> for EffectiveHashKey {
    fn from(key: Option<Secret<String>>) -> Self {
        Self(key)
    }
}

impl EffectiveHashKey {
    pub fn peek(&self) -> Option<&str> {
        self.0.as_ref().map(|key| key.peek().as_str())
    }
}
