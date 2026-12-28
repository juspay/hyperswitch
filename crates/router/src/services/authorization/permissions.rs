use common_enums::{EntityType, PermissionScope, Resource};
use router_derive::generate_permissions;

generate_permissions! {
    permissions: [
        Payment: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        PaymentLink: {
            scopes: [Read],
            entities: [Profile, Merchant]
        },
        Refund: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        Dispute: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        Mandate: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
        Customer: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
        Payout: {
            scopes: [Read],
            entities: [Profile, Merchant]
        },
        ApiKey: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
        Account: {
            scopes: [Read, Write],
            entities: [Profile, Merchant, Organization, Tenant]
        },
        Connector: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        Routing: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        Subscription: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        ThreeDsDecisionManager: {
            scopes: [Read, Write],
            entities: [Merchant, Profile]
        },
        SurchargeDecisionManager: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
        Analytics: {
            scopes: [Read],
            entities: [Profile, Merchant, Organization]
        },
        Report: {
            scopes: [Read],
            entities: [Profile, Merchant, Organization]
        },
        User: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        WebhookEvent: {
            scopes: [Read, Write],
            entities: [Profile, Merchant]
        },
        RevenueRecovery: {
            scopes: [Read],
            entities: [Profile]
        },
        CloneConnector: {
            scopes: [Write],
            entities: [Merchant]
        },
        Theme: {
            scopes: [Read, Write],
            entities: [Organization]
        },
        ReconIngestion: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconTransformation: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconException: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconStagingEntry: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconTransaction: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconRule: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconLinking: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconEntryLink: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconFlow: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconTransactionFlow: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconApiKey: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
        ReconAccount: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        ReconAudit: {
            scopes: [Read],
            entities: [Profile]
        },
        SuperpositionConfig: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        Offers: {
            scopes: [Read, Write],
            entities: [Profile]
        },
        Alert: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
        Monitoring: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
        ApiKeyIpAllowlist: {
            scopes: [Read, Write],
            entities: [Merchant]
        },
    ]
}

pub fn get_resource_name(resource: Resource, entity_type: EntityType) -> Option<&'static str> {
    match (resource, entity_type) {
        (Resource::Payment, _) => Some("Payments"),
        (Resource::PaymentLink, _) => Some("Payment Links"),
        (Resource::Refund, _) => Some("Refunds"),
        (Resource::Dispute, _) => Some("Disputes"),
        (Resource::Mandate, _) => Some("Mandates"),
        (Resource::Customer, _) => Some("Customers"),
        (Resource::Payout, _) => Some("Payouts"),
        (Resource::ApiKey, _) => Some("Api Keys"),
        (Resource::Connector, _) => {
            Some("Payment Processors, Payout Processors, 3ds Authenticators, Fraud & Risk Managers, PM Auth Processor,Tax Processors, Billing Processors, Vault Processors")
        }
        (Resource::Routing, _) => Some("Routing"),
        (Resource::Subscription, _) => Some("Subscription"),
        (Resource::RevenueRecovery, _) => Some("Revenue Recovery"),
        (Resource::ThreeDsDecisionManager, _) => Some("3DS Decision Manager"),
        (Resource::SurchargeDecisionManager, _) => Some("Surcharge Decision Manager"),
        (Resource::Analytics, _) => Some("Insights, Payments, Refunds, Authentication, Routing"),
        (Resource::Report, _) => Some("Operation Reports"),
        (Resource::User, _) => Some("Users"),
        (Resource::WebhookEvent, _) => Some("Webhook Events"),
        (Resource::Account, EntityType::Profile) => Some("Business Profile Account"),
        (Resource::Account, EntityType::Merchant) => Some("Merchant Account"),
        (Resource::Account, EntityType::Organization) => Some("Organization Account"),
        (Resource::Account, EntityType::Tenant) => Some("Tenant Account"),
        (Resource::Theme, _) => Some("Themes"),
        (Resource::CloneConnector, _) => Some("Clone Connectors"),
        (Resource::ReconIngestion, _) => Some("Recon Ingestion Configs"),
        (Resource::ReconTransformation, _) => Some("Recon Transformation Configs"),
        (Resource::ReconException, _) => Some("Recon Exception Management"),
        (Resource::ReconStagingEntry, _) => Some("Recon Staging Entries"),
        (Resource::ReconTransaction, _) => Some("Recon Transactions"),
        (Resource::ReconRule, _) => Some("Recon Rules"),
        (Resource::ReconLinking, _) => Some("Recon Linking"),
        (Resource::ReconEntryLink, _) => Some("Recon Entry Links"),
        (Resource::ReconFlow, _) => Some("Recon Flows"),
        (Resource::ReconTransactionFlow, _) => Some("Recon Transaction Flows"),
        (Resource::ReconApiKey, _) => Some("Recon API Keys"),
        (Resource::ReconAccount, _) => Some("Recon Ledger Accounts"),
        (Resource::ReconAudit, _) => Some("Recon Audit Trail"),
        (Resource::SuperpositionConfig, _) => Some("Superposition Configs"),
        (Resource::Offers, _) => Some("Offers"),
        (Resource::Alert, _) => None,
        (Resource::Monitoring, _) => None,
        (Resource::ApiKeyIpAllowlist, _) => None,
    }
}

pub fn get_scope_name(scope: PermissionScope) -> &'static str {
    match scope {
        PermissionScope::Read => "View",
        PermissionScope::Write => "View and Manage",
    }
}

pub fn filter_resources_by_entity_type(
    resources: Vec<Resource>,
    entity_type: EntityType,
) -> Option<Vec<Resource>> {
    let filtered: Vec<Resource> = resources
        .into_iter()
        .filter(|res| res.entities().iter().any(|entity| entity <= &entity_type))
        .collect();

    (!filtered.is_empty()).then_some(filtered)
}
