/// Rejected configuration or input. Every variant names the offending value so that a startup
/// failure points directly at the config line to fix.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ValidationError {
    #[error("connector name must not be empty")]
    EmptyConnector,
    #[error("currency `{0}` must be a 3-letter ISO 4217 code")]
    InvalidCurrency(String),
    #[error("card network must not be empty")]
    EmptyCardNetwork,
    #[error("card BIN `{0}` must be 6 to 8 digits")]
    InvalidCardBin(String),
    #[error("BIN prefix `{0}` must be 1 to 8 digits")]
    InvalidBinPrefix(String),
    #[error("fee rule for `{connector}`: bps {bps} exceeds 10000 (100%)")]
    BpsOutOfRange { connector: String, bps: u16 },
    #[error("duplicate fee rule for `{connector}` with match `{matcher}`")]
    DuplicateFeeRule { connector: String, matcher: String },
    #[error("min_success_rate {0} must be a number between 0.0 and 1.0")]
    InvalidMinSuccessRate(f64),
    #[error("min_samples must be at least 1")]
    InvalidMinSamples,
    #[error("success count {success} exceeds total count {total}")]
    InvalidStats { success: u64, total: u64 },
}
