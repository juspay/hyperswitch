use std::collections::BTreeMap;

use common_types::observability::alert_match_rule::{MatchOperator, MatchRule};
use error_stack::report;
use regex::{Regex, RegexBuilder};

use crate::errors::alert_action::{AlertActionError, AlertActionResult};

pub const MAX_PATTERN_LENGTH: usize = 256;
const COMPILED_PATTERN_SIZE_LIMIT_BYTES: usize = 256 * 1024;

pub trait MatchRuleExt {
    fn validate(&self) -> AlertActionResult<()>;

    fn matches(&self, labels: &BTreeMap<&str, &str>) -> bool;
}

impl MatchRuleExt for MatchRule {
    fn validate(&self) -> AlertActionResult<()> {
        match self.op {
            MatchOperator::Eq | MatchOperator::Ne => Ok(()),
            MatchOperator::Regex => {
                if self.value.chars().count() > MAX_PATTERN_LENGTH {
                    return Err(report!(AlertActionError::MatchPatternTooLong {
                        key: self.key.clone(),
                    }));
                }
                let compiled = compile_within_size_limit(&self.value)
                    .and_then(|_| whole_value_pattern(&self.value));
                match compiled {
                    Ok(_) => Ok(()),
                    Err(regex::Error::CompiledTooBig(_)) => {
                        Err(report!(AlertActionError::MatchPatternTooComplex {
                            key: self.key.clone(),
                        }))
                    }
                    Err(not_a_pattern) => Err(report!(AlertActionError::InvalidMatchPattern {
                        key: self.key.clone(),
                    })
                    .attach_printable(not_a_pattern.to_string())),
                }
            }
        }
    }

    fn matches(&self, labels: &BTreeMap<&str, &str>) -> bool {
        match self.op {
            MatchOperator::Eq => labels.get(self.key.as_str()) == Some(&self.value.as_str()),
            MatchOperator::Ne => labels.get(self.key.as_str()) != Some(&self.value.as_str()),
            MatchOperator::Regex => labels.get(self.key.as_str()).is_some_and(|value| {
                whole_value_pattern(&self.value).is_ok_and(|pattern| pattern.is_match(value))
            }),
        }
    }
}

// A pattern with unbalanced parentheses, such as `a)|(b`, compiles once it is wrapped and then
// matches outside the anchors, so `validate` compiles a pattern on its own first.
fn whole_value_pattern(pattern: &str) -> Result<Regex, regex::Error> {
    compile_within_size_limit(&format!("^(?:{pattern})$"))
}

fn compile_within_size_limit(pattern: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(pattern)
        .size_limit(COMPILED_PATTERN_SIZE_LIMIT_BYTES)
        .build()
}

#[cfg(test)]
mod tests;
