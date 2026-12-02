#![cfg(all(feature = "v1", feature = "payouts"))]
#![allow(clippy::expect_used, clippy::panic)]

// These integration tests require Redis at the RedisSettings::default() address
// (127.0.0.1:6379), matching the existing MockDb tests. No database is required.
use std::sync::Arc;

use api_models::payouts::{PayoutActionRequest, PayoutRetrieveRequest};
use common_utils::{
    id_type::{self, GenerateId},
    types::keymanager::KeyManagerState,
};
use router::{
    configs::{settings::LockSettings, Settings},
    core::api_locking::GetLockingInput,
    db::{GlobalStorageInterface, StorageInterface},
    events::EventsHandler,
    routes::{app::SessionStateInfo, SessionState},
};
use router_env::{Flow, RequestId};
use storage_impl::MockDb;

#[derive(Clone)]
struct LockTestState {
    db: MockDb,
    request_id: String,
}

impl SessionStateInfo for LockTestState {
    fn conf(&self) -> Settings {
        Settings {
            lock_settings: LockSettings {
                redis_lock_expiry_seconds: 30,
                delay_between_retries_in_milliseconds: 1,
                lock_retries: 1,
            },
            ..Settings::default()
        }
    }

    fn store(&self) -> Box<dyn StorageInterface> {
        Box::new(self.db.clone())
    }

    fn get_request_id(&self) -> Option<String> {
        Some(self.request_id.clone())
    }

    fn add_request_id(&mut self, request_id: RequestId) {
        self.request_id = request_id.to_string();
    }

    fn event_handler(&self) -> EventsHandler {
        EventsHandler::default()
    }

    fn start_read_ledger(&mut self, _flow: String) {}

    fn get_read_ledger(&self) -> Option<Arc<common_utils::read_ledger::ReadLedger>> {
        None
    }

    #[cfg(feature = "partial-auth")]
    fn get_detached_auth(
        &self,
    ) -> router::core::errors::RouterResult<(common_utils::crypto::Blake3, &[u8])> {
        panic!("lock operations do not authenticate requests")
    }

    fn session_state(&self) -> SessionState {
        panic!("lock operations do not require a full session")
    }

    fn global_store(&self) -> Box<dyn GlobalStorageInterface> {
        Box::new(self.db.clone())
    }

    fn superposition_service(&self) -> Arc<external_services::superposition::SuperpositionClient> {
        panic!("lock operations do not access configuration services")
    }
}

async fn request_states() -> (LockTestState, LockTestState) {
    let db = MockDb::new(
        &redis_interface::RedisSettings::default(),
        KeyManagerState::mock(),
    )
    .await
    .expect("Redis must be available at 127.0.0.1:6379");
    let state = LockTestState {
        db,
        request_id: common_utils::generate_uuid_v4().to_string(),
    };
    let mut other = state.clone();
    other.request_id = common_utils::generate_uuid_v4().to_string();
    (state, other)
}

#[actix_web::test]
async fn forced_retrieve_contends_with_payout_mutation_and_succeeds_after_release() {
    let (mutation_state, retrieve_state) = request_states().await;
    let merchant_id = id_type::MerchantId::default();
    let payout_id = id_type::PayoutId::generate();
    let mutation_lock = PayoutActionRequest {
        payout_id: payout_id.clone(),
    }
    .get_locking_input(Flow::PayoutsCancel);
    let retrieve_lock = PayoutRetrieveRequest {
        payout_id,
        force_sync: Some(true),
        merchant_id: Some(merchant_id.clone()),
        expand_attempts: None,
    }
    .get_locking_input(Flow::PayoutsRetrieve);

    mutation_lock
        .clone()
        .perform_locking_action(&mutation_state, merchant_id.clone())
        .await
        .expect("mutation acquires the payout lock");
    let contention = retrieve_lock
        .clone()
        .perform_locking_action(&retrieve_state, merchant_id.clone())
        .await;
    mutation_lock
        .free_lock_action(&mutation_state, merchant_id.clone())
        .await
        .expect("mutation releases the payout lock");
    if contention.is_ok() {
        retrieve_lock
            .clone()
            .free_lock_action(&retrieve_state, merchant_id.clone())
            .await
            .expect("clean up any incorrectly acquired retrieve lock");
    }
    assert!(matches!(
        contention,
        Err(error) if matches!(error.current_context(), router::core::errors::ApiErrorResponse::ResourceBusy)
    ));

    retrieve_lock
        .clone()
        .perform_locking_action(&retrieve_state, merchant_id.clone())
        .await
        .expect("retrieve acquires the released payout lock");
    retrieve_lock
        .free_lock_action(&retrieve_state, merchant_id)
        .await
        .expect("retrieve releases its lock");
}

#[actix_web::test]
async fn regular_retrieve_bypasses_a_held_payout_lock() {
    let (mutation_state, retrieve_state) = request_states().await;
    let merchant_id = id_type::MerchantId::default();
    let payout_id = id_type::PayoutId::generate();
    let mutation_lock = PayoutActionRequest {
        payout_id: payout_id.clone(),
    }
    .get_locking_input(Flow::PayoutsCancel);
    mutation_lock
        .clone()
        .perform_locking_action(&mutation_state, merchant_id.clone())
        .await
        .expect("mutation acquires the payout lock");

    for force_sync in [None, Some(false)] {
        let result = PayoutRetrieveRequest {
            payout_id: payout_id.clone(),
            force_sync,
            merchant_id: Some(merchant_id.clone()),
            expand_attempts: None,
        }
        .get_locking_input(Flow::PayoutsRetrieve)
        .perform_locking_action(&retrieve_state, merchant_id.clone())
        .await;
        assert!(result.is_ok(), "regular retrieve bypasses the payout lock");
    }

    mutation_lock
        .free_lock_action(&mutation_state, merchant_id)
        .await
        .expect("regular retrieves leave the mutation lock owned by its request");
}
