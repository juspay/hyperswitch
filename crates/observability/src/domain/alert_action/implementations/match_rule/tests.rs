use std::collections::BTreeMap;

use common_types::observability::alert_match_rule::{MatchOperator, MatchRule};

use super::{MatchRuleExt, MAX_PATTERN_LENGTH};
use crate::errors::alert_action::AlertActionError;

fn rule(op: MatchOperator, value: &str) -> MatchRule {
    MatchRule {
        key: "env".to_owned(),
        op,
        value: value.to_owned(),
    }
}

fn regex_matches(pattern: &str, label_value: &str) -> bool {
    rule(MatchOperator::Regex, pattern).matches(&BTreeMap::from([("env", label_value)]))
}

#[test]
fn a_regex_rule_matches_the_whole_label_value() {
    assert!(regex_matches("prod", "prod"));
    assert!(!regex_matches("prod", "nonprod"));
    assert!(!regex_matches("prod", "production"));
    assert!(regex_matches("prod.*", "production"));
}

#[test]
fn every_alternative_of_a_regex_rule_matches_the_whole_label_value() {
    assert!(regex_matches("stripe|adyen", "adyen"));
    assert!(!regex_matches("stripe|adyen", "stripe_test"));
    assert!(!regex_matches("stripe|adyen", "my_adyen"));
}

#[test]
fn a_regex_rule_does_not_match_an_absent_label() {
    assert!(!rule(MatchOperator::Regex, ".*").matches(&BTreeMap::new()));
}

#[test]
fn a_pattern_that_does_not_compile_is_rejected_and_matches_nothing() {
    let unclosed_group = rule(MatchOperator::Regex, "stripe(");
    assert!(unclosed_group.validate().is_err_and(|error| matches!(
        error.current_context(),
        AlertActionError::InvalidMatchPattern { .. }
    )));
    assert!(!regex_matches("stripe(", "stripe("));
}

#[test]
fn a_pattern_that_would_escape_the_anchors_is_rejected_and_matches_nothing() {
    let unbalanced = rule(MatchOperator::Regex, "prod)|(.*");
    assert!(unbalanced.validate().is_err_and(|error| matches!(
        error.current_context(),
        AlertActionError::InvalidMatchPattern { .. }
    )));
    assert!(!regex_matches("prod)|(.*", "nonprod"));
}

#[test]
fn a_pattern_longer_than_the_limit_is_rejected() {
    let longest_allowed = "a".repeat(MAX_PATTERN_LENGTH);
    let too_long = format!("{longest_allowed}a");
    assert!(rule(MatchOperator::Regex, &longest_allowed)
        .validate()
        .is_ok());
    assert!(rule(MatchOperator::Regex, &too_long)
        .validate()
        .is_err_and(|error| matches!(
            error.current_context(),
            AlertActionError::MatchPatternTooLong { .. }
        )));
}

#[test]
fn a_pattern_that_compiles_to_more_than_the_size_limit_is_rejected() {
    let huge_when_compiled = rule(MatchOperator::Regex, r"(\w{50}){200}");
    assert!(huge_when_compiled.validate().is_err_and(|error| matches!(
        error.current_context(),
        AlertActionError::MatchPatternTooComplex { .. }
    )));
}

#[test]
fn everyday_patterns_fit_within_the_size_limit() {
    assert!(rule(MatchOperator::Regex, r"\w+").validate().is_ok());
    assert!(rule(MatchOperator::Regex, r"[\w-]+\.prod\..*")
        .validate()
        .is_ok());
    assert!(rule(MatchOperator::Regex, "stripe|adyen|checkout")
        .validate()
        .is_ok());
}

#[test]
fn the_value_of_an_eq_or_ne_rule_is_not_treated_as_a_pattern() {
    assert!(rule(MatchOperator::Eq, "stripe(").validate().is_ok());
    assert!(rule(MatchOperator::Ne, "stripe(").validate().is_ok());
}
