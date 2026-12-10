use diesel_models::{errors::DatabaseError, StorageResult};

use super::{
    alert_action::AlertActionError, alert_occurrence::AlertOccurrenceError,
    alert_rules::AlertRulesError,
};

pub trait StorageErrorExt<T, E> {
    #[track_caller]
    fn to_not_found_response(self, not_found_response: E) -> error_stack::Result<T, E>;

    #[track_caller]
    fn to_duplicate_response(self, duplicate_response: E) -> error_stack::Result<T, E>;
}

impl<T> StorageErrorExt<T, AlertRulesError> for StorageResult<T> {
    fn to_not_found_response(
        self,
        not_found_response: AlertRulesError,
    ) -> error_stack::Result<T, AlertRulesError> {
        self.map_err(|error| match error.current_context() {
            DatabaseError::NotFound => error.change_context(not_found_response),
            _ => error.change_context(AlertRulesError::InternalServerError),
        })
    }

    fn to_duplicate_response(
        self,
        duplicate_response: AlertRulesError,
    ) -> error_stack::Result<T, AlertRulesError> {
        self.map_err(|error| match error.current_context() {
            DatabaseError::UniqueViolation => error.change_context(duplicate_response),
            _ => error.change_context(AlertRulesError::InternalServerError),
        })
    }
}

impl<T> StorageErrorExt<T, AlertOccurrenceError> for StorageResult<T> {
    fn to_not_found_response(
        self,
        not_found_response: AlertOccurrenceError,
    ) -> error_stack::Result<T, AlertOccurrenceError> {
        self.map_err(|error| match error.current_context() {
            DatabaseError::NotFound => error.change_context(not_found_response),
            _ => error.change_context(AlertOccurrenceError::InternalServerError),
        })
    }

    fn to_duplicate_response(
        self,
        duplicate_response: AlertOccurrenceError,
    ) -> error_stack::Result<T, AlertOccurrenceError> {
        self.map_err(|error| match error.current_context() {
            DatabaseError::UniqueViolation => error.change_context(duplicate_response),
            _ => error.change_context(AlertOccurrenceError::InternalServerError),
        })
    }
}

impl<T> StorageErrorExt<T, AlertActionError> for StorageResult<T> {
    fn to_not_found_response(
        self,
        not_found_response: AlertActionError,
    ) -> error_stack::Result<T, AlertActionError> {
        self.map_err(|error| match error.current_context() {
            DatabaseError::NotFound => error.change_context(not_found_response),
            _ => error.change_context(AlertActionError::InternalServerError),
        })
    }

    fn to_duplicate_response(
        self,
        duplicate_response: AlertActionError,
    ) -> error_stack::Result<T, AlertActionError> {
        self.map_err(|error| match error.current_context() {
            DatabaseError::UniqueViolation => error.change_context(duplicate_response),
            _ => error.change_context(AlertActionError::InternalServerError),
        })
    }
}
