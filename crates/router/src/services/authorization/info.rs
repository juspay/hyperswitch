use std::ops::Not;

use api_models::user_role::GroupInfo;
use common_enums::{ParentGroup, PermissionGroup};
use strum::IntoEnumIterator;

// TODO: To be deprecated
pub fn get_group_authorization_info() -> Option<Vec<GroupInfo>> {
    let groups = PermissionGroup::iter()
        .filter_map(get_group_info_from_permission_group)
        .collect::<Vec<_>>();

    groups.is_empty().not().then_some(groups)
}

// TODO: To be deprecated
fn get_group_info_from_permission_group(group: PermissionGroup) -> Option<GroupInfo> {
    let description = get_group_description(group)?;
    Some(GroupInfo { group, description })
}

// TODO: To be deprecated
fn get_group_description(group: PermissionGroup) -> Option<&'static str> {
    match group {
        PermissionGroup::OperationsView => {
            Some("View Payments, Refunds, Payouts, Mandates, Disputes and Customers")
        }
        PermissionGroup::OperationsManage => {
            Some("Create, modify and delete Payments, Refunds, Payouts, Mandates, Disputes and Customers")
        }
        PermissionGroup::ConnectorsView => {
            Some("View connected Payment Processors, Payout Processors and Fraud & Risk Manager details")
        }
        PermissionGroup::ConnectorsManage => Some("Create, modify and delete connectors like Payment Processors, Payout Processors and Fraud & Risk Manager"),
        PermissionGroup::WorkflowsView => {
            Some("View Routing, 3DS Decision Manager, Surcharge Decision Manager")
        }
        PermissionGroup::WorkflowsManage => {
            Some("Create, modify and delete Routing, 3DS Decision Manager, Surcharge Decision Manager")
        }
        PermissionGroup::AnalyticsView => Some("View Analytics"),
        PermissionGroup::UsersView => Some("View Users"),
        PermissionGroup::UsersManage => Some("Manage and invite Users to the Team"),
        PermissionGroup::AccountView => Some("View Merchant Details"),
        PermissionGroup::AccountManage => Some("Create, modify and delete Merchant Details like api keys, webhooks, etc"),
        // Omits these from the authorization-info response; hidden until the role backfill
        PermissionGroup::WebhooksView => None,
        PermissionGroup::WebhooksManage => None,
        PermissionGroup::ApiKeysView => None,
        PermissionGroup::ApiKeysManage => None,
        PermissionGroup::ThemeView => Some("View Themes"),
        PermissionGroup::ThemeManage => Some("Manage Themes"),
        PermissionGroup::ConfigurationsView => Some("View Configurations"),
        PermissionGroup::ConfigurationsManage => Some("Create, modify and delete Configurations"),
        PermissionGroup::CloneConnectorManage => Some("Clone a connector and its configuration"),
        PermissionGroup::ReconSourcesView => Some("View recon ingestion and transformation configs and files"),
        PermissionGroup::ReconSourcesManage => Some("Create and edit recon ingestion and transformation configs and download files"),
        PermissionGroup::ReconExceptionsView => Some("Investigate Exceptions and view resolutions"),
        PermissionGroup::ReconExceptionsManage => Some("Investigate and resolve recon exceptions"),
        PermissionGroup::ReconTransactionsView => Some("View recon staging entries and transactions"),
        PermissionGroup::ReconTransactionsManage => Some("View and edit recon staging entries and transactions"),
        PermissionGroup::ReconRulesView => Some("View reconciliation rules"),
        PermissionGroup::ReconRulesManage => Some("Create and edit reconciliation rules"),
        PermissionGroup::ReconLinkingView => Some("View recon link configs"),
        PermissionGroup::ReconLinkingManage => Some("Create and edit recon link configs"),
        PermissionGroup::ReconEntryLinksView => Some("View recon linked entries and linking processor status"),
        PermissionGroup::ReconEntryLinksManage => Some("View recon linked entries and retry failed linking"),
        PermissionGroup::ReconFlowsView => Some("View recon flow configs"),
        PermissionGroup::ReconFlowsManage => Some("Create and edit recon flow configs"),
        PermissionGroup::ReconTransactionFlowsView => Some("View recon transaction flows, flow reports and flow processor status"),
        PermissionGroup::ReconTransactionFlowsManage => Some("View recon transaction flows and retry failed flow processing"),
        PermissionGroup::ReconApiKeyView => Some("View recon API keys"),
        PermissionGroup::ReconApiKeyManage => Some("Create, update and revoke recon API keys"),
        PermissionGroup::ReconAccountsView => Some("View recon ledger accounts and balances"),
        PermissionGroup::ReconAccountsManage => Some("Create and edit recon ledger accounts"),
        PermissionGroup::ReconAuditView => Some("View the recon audit trail"),
        PermissionGroup::OffersView => Some("View Offers"),
        PermissionGroup::OffersManage => Some("Create, modify and delete Offers"),
        PermissionGroup::AlertsView
        | PermissionGroup::AlertsManage
        | PermissionGroup::MonitoringView
        | PermissionGroup::MonitoringManage
        | PermissionGroup::ApiKeyIpAllowlistView
        | PermissionGroup::ApiKeyIpAllowlistManage => None,
    }
}

pub fn get_parent_group_description(group: ParentGroup) -> Option<&'static str> {
    match group {
        ParentGroup::Operations => Some("Payments, Refunds, Payouts, Mandates, Disputes and Customers"),
        ParentGroup::Connectors => Some("Create, modify and delete connectors like Payment Processors, Payout Processors and Fraud & Risk Manager"),
        ParentGroup::Workflows => Some("Create, modify and delete Routing, 3DS Decision Manager, Surcharge Decision Manager"),
        ParentGroup::Analytics => Some("View Analytics"),
        ParentGroup::Users =>  Some("Manage and invite Users to the Team"),
        ParentGroup::Account => Some("Create, modify and delete Merchant Details like api keys, webhooks, etc"),
        // Omits these from the authorization-info response; hidden until the role backfill
        ParentGroup::Webhook => None,
        ParentGroup::ApiKeys => None,
        ParentGroup::Theme => Some("Manage and view themes for the organization"),
        ParentGroup::Configurations => Some("Manage and view configurations"),
        ParentGroup::CloneConnector => Some("Clone a connector and its configuration"),
        ParentGroup::ReconSources => Some("Recon ingestion and transformation pipelines"),
        ParentGroup::ReconExceptions => Some("Recon exception investigation and resolution"),
        ParentGroup::ReconTransactions => Some("Recon staging entries and transactions"),
        ParentGroup::ReconRules => Some("Reconciliation rules"),
        ParentGroup::ReconLinking => Some("Recon linking configuration"),
        ParentGroup::ReconEntryLinks => Some("Recon entry linking data and operations"),
        ParentGroup::ReconFlows => Some("Recon flow configuration"),
        ParentGroup::ReconTransactionFlows => Some("Recon transaction flow data and operations"),
        ParentGroup::ReconApiKey => Some("Recon API keys"),
        ParentGroup::ReconAccounts => Some("Recon ledger accounts and balances"),
        ParentGroup::ReconAudit => Some("Recon audit trail"),
        ParentGroup::Offers => Some("Manage and view offers"),
        ParentGroup::Alerts |
        ParentGroup::Monitoring |
        ParentGroup::ApiKeyIpAllowlist => None,
    }
}
