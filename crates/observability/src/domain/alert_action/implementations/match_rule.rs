use std::collections::BTreeMap;

use common_types::observability::alert_match_rule::{MatchOperator, MatchRule};
use error_stack::report;
use regex::{Regex, RegexBuilder};

use crate::errors::alert_action::{AlertActionError, AlertActionResult};

const MAX_PATTERN_LENGTH: usize = 256;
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
                    Err(report!(AlertActionError::InvalidMatchPattern(format!(
                        "match_rules: the pattern for `{}` must be at most {MAX_PATTERN_LENGTH} characters",
                        self.key
                    ))))
                } else if !compiles_on_its_own_and_anchored(&self.value) {
                    Err(report!(AlertActionError::InvalidMatchPattern(format!(
                        "match_rules: the pattern for `{}` is not a valid regular expression or is too complex",
                        self.key
                    ))))
                } else {
                    Ok(())
                }
            }
        }
    }

    fn matches(&self, labels: &BTreeMap<&str, &str>) -> bool;
}

impl MatchRuleExt for MatchRule {
    fn validate(&self) -> AlertActionResult<()> {
        match self.op {
            MatchOperator::Eq | MatchOperator::Ne => Ok(()),
            MatchOperator::Regex => {
                let rejection = |reason: &str| {
                    AlertActionError::InvalidMatchPattern(format!(
                        "match_rules: the pattern for `{}` {reason}",
                        self.key
                    ))
                };
                if self.value.chars().count() > MAX_PATTERN_LENGTH {
                    return Err(report!(rejection(&format!(
                        "must be at most {MAX_PATTERN_LENGTH} characters"
                    ))));
                }
                compile_within_size_limit(&self.value)
                    .and_then(|_| whole_value_pattern(&self.value))
                    .map(|_| ())
                    .map_err(|failure| {
                        let reason = match &failure {
                            regex::Error::CompiledTooBig(_) => "is too complex",
                            _ => "is not a valid regular expression",
                        };
                        report!(failure).change_context(rejection(reason))
                    })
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
// matches outside the anchors, so it has to compile on its own as well.
fn compiles_on_its_own_and_anchored(pattern: &str) -> bool {
    compile_within_size_limit(pattern).is_ok() && whole_value_pattern(pattern).is_ok()
}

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
