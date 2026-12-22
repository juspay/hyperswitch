use std::collections::BTreeMap;

use common_types::observability::alert_match_rule::{MatchOperator, MatchRule};

pub trait MatchRuleExt {
    fn matches(&self, labels: &BTreeMap<&str, &str>) -> bool;
}

impl MatchRuleExt for MatchRule {
    fn matches(&self, labels: &BTreeMap<&str, &str>) -> bool {
        match self.op {
            MatchOperator::Eq => labels.get(self.key.as_str()) == Some(&self.value.as_str()),
            MatchOperator::Ne => labels.get(self.key.as_str()) != Some(&self.value.as_str()),
            MatchOperator::Regex => labels.get(self.key.as_str()).is_some_and(|value| {
                regex::Regex::new(&self.value).is_ok_and(|pattern| pattern.is_match(value))
            }),
        }
    }
}
