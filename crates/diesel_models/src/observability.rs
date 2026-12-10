pub mod alert_action;
pub mod alert_action_data;
pub mod alert_label;
pub mod alert_manager;
pub mod alert_occurrence;
pub mod alert_rules;
pub mod query;
pub mod schema;

#[derive(Clone, Debug)]
pub struct CursorPage<T> {
    pub rows: Vec<T>,
    pub has_more: bool,
}
