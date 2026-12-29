use std::ops::Deref;

use common_utils::types::authentication::AuthInfo;

pub use crate::{merchant_account::MerchantAccount, merchant_key_store::MerchantKeyStore};

impl Deref for ProviderKeyStore {
    type Target = MerchantKeyStore;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for ProviderMerchantId {
    type Target = common_utils::id_type::MerchantId;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for ProviderStorageScheme {
    type Target = common_enums::MerchantStorageScheme;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for ProcessorKeyStore {
    type Target = MerchantKeyStore;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for ProcessorMerchantId {
    type Target = common_utils::id_type::MerchantId;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for ProcessorStorageScheme {
    type Target = common_enums::MerchantStorageScheme;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Clone, Debug)]
pub struct ProviderKeyStore(MerchantKeyStore);

impl ProviderKeyStore {
    pub fn inner(&self) -> &MerchantKeyStore {
        &self.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ProviderStorageScheme(common_enums::MerchantStorageScheme);

impl ProviderStorageScheme {
    pub fn inner(&self) -> common_enums::MerchantStorageScheme {
        self.0
    }
}

#[derive(Clone, Debug)]
pub struct ProviderMerchantAccount(MerchantAccount);

impl ProviderMerchantAccount {
    pub fn get_account(&self) -> &MerchantAccount {
        &self.0
    }

    pub fn get_provider_merchant_id(&self) -> ProviderMerchantId {
        ProviderMerchantId(self.0.get_id().clone())
    }

    pub fn get_storage_scheme(&self) -> ProviderStorageScheme {
        ProviderStorageScheme(self.0.storage_scheme)
    }
}

/// Provider = The business owner or the governing entity in the hierarchy.
/// In a platform-connected setup this is represented by the platform merchant.
/// For a standard merchant, both provider and processor are represented by the same entity.
#[derive(Clone, Debug)]
pub struct Provider {
    account: ProviderMerchantAccount,
    key_store: ProviderKeyStore,
}

impl Provider {
    fn new(account: MerchantAccount, key_store: MerchantKeyStore) -> Self {
        Self {
            account: ProviderMerchantAccount(account),
            key_store: ProviderKeyStore(key_store),
        }
    }

    pub fn get_provider_merchant_account(&self) -> &ProviderMerchantAccount {
        &self.account
    }

    /// Untagged on purpose: interfaces outside payments still take `&MerchantAccount`.
    pub fn get_account(&self) -> &MerchantAccount {
        self.account.get_account()
    }

    pub fn get_key_store(&self) -> &ProviderKeyStore {
        &self.key_store
    }

    pub fn get_provider_merchant_id(&self) -> ProviderMerchantId {
        self.account.get_provider_merchant_id()
    }

    pub fn get_storage_scheme(&self) -> ProviderStorageScheme {
        self.account.get_storage_scheme()
    }
}

#[derive(Debug, Clone)]
pub struct ProviderMerchantId(common_utils::id_type::MerchantId);

impl ProviderMerchantId {
    pub fn inner(&self) -> &common_utils::id_type::MerchantId {
        &self.0
    }

    pub fn new(id: common_utils::id_type::MerchantId) -> Self {
        Self(id)
    }
}

#[derive(Clone, Debug)]
pub struct ProcessorKeyStore(MerchantKeyStore);

impl ProcessorKeyStore {
    pub fn inner(&self) -> &MerchantKeyStore {
        &self.0
    }

    pub fn from_untagged(key_store: MerchantKeyStore) -> Self {
        Self(key_store)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ProcessorStorageScheme(common_enums::MerchantStorageScheme);

impl ProcessorStorageScheme {
    pub fn inner(&self) -> common_enums::MerchantStorageScheme {
        self.0
    }

    pub fn postgres_only() -> Self {
        Self(common_enums::MerchantStorageScheme::PostgresOnly)
    }

    pub fn retag(self, storage_scheme: common_enums::MerchantStorageScheme) -> Self {
        Self(storage_scheme)
    }
}

#[derive(Clone, Debug)]
pub struct ProcessorMerchantAccount(std::sync::Arc<MerchantAccount>);

impl ProcessorMerchantAccount {
    /// Boundary hatch for flows that resolve a merchant account without a [`Platform`].
    pub fn from_untagged(account: MerchantAccount) -> Self {
        Self(std::sync::Arc::new(account))
    }

    pub fn get_account(&self) -> &MerchantAccount {
        &self.0
    }

    pub fn get_account_handle(&self) -> std::sync::Arc<MerchantAccount> {
        std::sync::Arc::clone(&self.0)
    }

    pub fn get_processor_merchant_id(&self) -> ProcessorMerchantId {
        ProcessorMerchantId(self.0.get_id().clone())
    }

    pub fn get_storage_scheme(&self) -> ProcessorStorageScheme {
        ProcessorStorageScheme(self.0.storage_scheme)
    }
}

#[derive(Clone, Debug)]
pub struct Processor {
    account: ProcessorMerchantAccount,
    key_store: ProcessorKeyStore,
}

impl Processor {
    fn new(account: MerchantAccount, key_store: MerchantKeyStore) -> Self {
        Self {
            account: ProcessorMerchantAccount::from_untagged(account),
            key_store: ProcessorKeyStore(key_store),
        }
    }

    pub fn get_processor_merchant_account(&self) -> &ProcessorMerchantAccount {
        &self.account
    }

    /// Untagged on purpose: interfaces outside payments still take `&MerchantAccount`.
    pub fn get_account(&self) -> &MerchantAccount {
        self.account.get_account()
    }

    pub fn get_account_handle(&self) -> std::sync::Arc<MerchantAccount> {
        self.account.get_account_handle()
    }

    pub fn get_key_store(&self) -> &ProcessorKeyStore {
        &self.key_store
    }

    pub fn get_processor_merchant_id(&self) -> ProcessorMerchantId {
        self.account.get_processor_merchant_id()
    }

    pub fn get_storage_scheme(&self) -> ProcessorStorageScheme {
        self.account.get_storage_scheme()
    }
}

#[derive(Debug, Clone)]
pub struct ProcessorMerchantId(common_utils::id_type::MerchantId);

impl ProcessorMerchantId {
    pub fn inner(&self) -> &common_utils::id_type::MerchantId {
        &self.0
    }
}

impl From<common_utils::id_type::MerchantId> for ProcessorMerchantId {
    fn from(id: common_utils::id_type::MerchantId) -> Self {
        Self(id)
    }
}

#[derive(Clone, Debug)]
pub enum Initiator {
    Api {
        merchant_id: common_utils::id_type::MerchantId,
        merchant_account_type: common_enums::MerchantAccountType,
        publishable_key: String,
    },
    Jwt {
        user_id: String,
    },
    EmbeddedToken {
        merchant_id: common_utils::id_type::MerchantId,
    },
    Admin,
}

impl Initiator {
    /// Converts the domain Initiator to CreatedBy for database storage.
    ///
    /// # Returns
    /// - `Some(CreatedBy::Api)` for API initiators
    /// - `Some(CreatedBy::Jwt)` for JWT initiators
    /// - `None` for Admin initiators (CreatedBy doesn't have an Admin variant)
    pub fn to_created_by(&self) -> Option<common_utils::types::CreatedBy> {
        match self {
            Self::Api { merchant_id, .. } => Some(common_utils::types::CreatedBy::Api {
                merchant_id: merchant_id.get_string_repr().to_string(),
            }),
            Self::EmbeddedToken { merchant_id, .. } => {
                Some(common_utils::types::CreatedBy::EmbeddedToken {
                    merchant_id: merchant_id.get_string_repr().to_string(),
                })
            }
            Self::Jwt { user_id } => Some(common_utils::types::CreatedBy::Jwt {
                user_id: user_id.clone(),
            }),
            Self::Admin => None,
        }
    }

    /// Returns the merchant_id of the entity that initiated the operation.
    ///
    /// Available for `Api` and `EmbeddedToken` initiators which carry a merchant_id.
    /// Returns `None` for `Jwt` (user-based) and `Admin` initiators.
    pub fn get_merchant_id(&self) -> Option<&common_utils::id_type::MerchantId> {
        match self {
            Self::Api { merchant_id, .. } | Self::EmbeddedToken { merchant_id, .. } => {
                Some(merchant_id)
            }
            Self::Jwt { .. } | Self::Admin => None,
        }
    }

    /// Returns `true` if the initiator is a platform merchant
    /// (i.e. the merchant account type is `Platform`).
    pub fn is_platform(&self) -> bool {
        matches!(
            self,
            Self::Api {
                merchant_account_type: common_enums::MerchantAccountType::Platform,
                ..
            }
        )
    }

    /// Computes the initiator context for API responses.
    ///
    /// # Returns
    /// - `Some(Platform)`: Platform merchant initiated the operation
    /// - `Some(Connected)`: Connected merchant initiated the operation
    /// - `None`: Standard merchant flow, JWT/Admin initiator, or no initiator
    pub fn to_api_initiator(&self) -> Option<api_models::platform::Initiator> {
        match self {
            Self::Api {
                merchant_account_type,
                ..
            } => {
                // If this returns Option<Initiator>, just return it directly (NO extra Some)
                api_models::platform::Initiator::from_merchant_account_type(*merchant_account_type)
            }
            Self::Jwt { .. } | Self::EmbeddedToken { .. } | Self::Admin => None,
        }
    }
}

/// Platform holds both Provider and Processor together.
/// This struct makes it possible to distinguish the business owner for the org versus whose processor credentials are used for execution.
/// For a standard merchant flow, provider == processor.
#[derive(Clone, Debug)]
pub struct Platform {
    provider: Box<Provider>,
    processor: Box<Processor>,
    initiator: Option<Initiator>,
}

impl Platform {
    /// Creates a Platform pairing from two merchant identities:
    /// one acting as provider and one as processor
    /// Standard merchants can pass the same account/key_store for both provider and processor
    pub fn new(
        provider_account: MerchantAccount,
        provider_key_store: MerchantKeyStore,
        processor_account: MerchantAccount,
        processor_key_store: MerchantKeyStore,
        initiator: Option<Initiator>,
    ) -> Self {
        let provider = Provider::new(provider_account, provider_key_store);
        let processor = Processor::new(processor_account, processor_key_store);
        Self {
            provider: Box::new(provider),
            processor: Box::new(processor),
            initiator,
        }
    }

    /// Returns a reference to the provider.
    pub fn get_provider(&self) -> &Provider {
        &self.provider
    }

    /// Returns a reference to the processor.
    pub fn get_processor(&self) -> &Processor {
        &self.processor
    }

    /// Returns a reference to the initiator.
    /// Returns None if the initiator is not known or not applicable.
    pub fn get_initiator(&self) -> Option<&Initiator> {
        self.initiator.as_ref()
    }

    /// Build MerchantLevel AuthInfo with platform use case support.
    /// For connected merchants, merchant_ids contains the platform's ID and
    /// processor_merchant_ids contains the connected merchant's ID.
    pub fn to_merchant_level_auth_info(&self) -> AuthInfo {
        let processor_account = self.get_processor().get_account();
        let provider_account = self.get_provider().get_account();

        let org_id = processor_account.get_org_id().clone();

        let (merchant_ids, processor_merchant_ids) = match processor_account.merchant_account_type {
            common_enums::MerchantAccountType::Connected => (
                vec![provider_account.get_id().clone()],
                Some(vec![processor_account.get_id().clone()]),
            ),
            common_enums::MerchantAccountType::Standard
            | common_enums::MerchantAccountType::Platform => {
                (vec![provider_account.get_id().clone()], None)
            }
        };

        AuthInfo::MerchantLevel {
            org_id,
            merchant_ids,
            processor_merchant_ids,
        }
    }

    /// Build ProfileLevel AuthInfo with platform use case support.
    /// For connected merchants, merchant_id contains the platform's ID and
    /// processor_merchant_id contains the connected merchant's ID.
    pub fn to_profile_level_auth_info(
        &self,
        profile_id: common_utils::id_type::ProfileId,
    ) -> AuthInfo {
        let processor_account = self.get_processor().get_account();
        let provider_account = self.get_provider().get_account();

        let org_id = processor_account.get_org_id().clone();

        let (merchant_id, processor_merchant_id) = match processor_account.merchant_account_type {
            common_enums::MerchantAccountType::Connected => (
                provider_account.get_id().clone(),
                Some(processor_account.get_id().clone()),
            ),
            common_enums::MerchantAccountType::Standard
            | common_enums::MerchantAccountType::Platform => {
                (provider_account.get_id().clone(), None)
            }
        };

        AuthInfo::ProfileLevel {
            org_id,
            merchant_id,
            profile_ids: vec![profile_id],
            processor_merchant_id,
        }
    }

    /// Build OrgLevel AuthInfo from the platform.
    pub fn to_org_level_auth_info(&self) -> AuthInfo {
        AuthInfo::OrgLevel {
            org_id: self.get_processor().get_account().get_org_id().clone(),
        }
    }
}
