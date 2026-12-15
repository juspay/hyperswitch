use std::sync::Arc;

use api_models::observability::notifier::{AlertSeverity, ChatPlacement, MessageId};
use common_enums::observability::alert_rules::Severity;
use error_stack::{report, ResultExt};
use external_services::{
    chat_service::{self, ChatClient, Placement},
    email::{ses::AwsSes, smtp::SmtpServer, EmailClient, EmailClientConfigs},
};
use hyperswitch_interfaces::secrets_interface::secret_state::RawSecret;

use super::ForeignFrom;
use crate::{
    errors::notifier::{NotifierError, NotifierResult},
    routes::AppState,
    settings::{ChatDestination, ChatProviderSettings, Settings},
};

pub fn chat_destination<'a>(state: &'a AppState, id: &str) -> NotifierResult<&'a ChatDestination> {
    state
        .conf
        .chat
        .get_inner()
        .destinations
        .get(id)
        .ok_or_else(|| report!(NotifierError::UnknownDestination))
}

pub fn chat_provider<'a>(
    state: &'a AppState,
    destination: &ChatDestination,
) -> NotifierResult<&'a dyn ChatProviderSettings> {
    state
        .conf
        .chat
        .get_inner()
        .provider(destination.provider)
        .ok_or_else(|| report!(NotifierError::InternalServerError))
        .attach_printable_lazy(|| format!("{:?} is not configured", destination.provider))
}

pub fn chat_client_for(
    provider: &dyn ChatProviderSettings,
    state: &AppState,
) -> NotifierResult<Box<dyn ChatClient>> {
    provider
        .client(state.conf.proxy.clone())
        .change_context(NotifierError::InternalServerError)
        .attach_printable("chat provider is not usable")
}

// Built once at startup: the SES client checks its role when it is created.
pub async fn email_client_for(
    conf: &Settings<RawSecret>,
) -> Option<Arc<dyn EmailClient<RichText = String>>> {
    match &conf.email.client_config {
        EmailClientConfigs::Ses { aws_ses } => Some(Arc::new(
            AwsSes::create(&conf.email, aws_ses, conf.proxy.https_url.as_ref()).await,
        )),
        EmailClientConfigs::Smtp { smtp } => Some(Arc::new(
            SmtpServer::create(&conf.email, smtp.clone()).await,
        )),
        EmailClientConfigs::NoEmailClient => None,
    }
}

impl ForeignFrom<ChatPlacement> for Placement {
    fn foreign_from(placement: ChatPlacement) -> Self {
        match placement {
            ChatPlacement::New => Self::New,
            ChatPlacement::InThread { message_id } => {
                Self::InThread(chat_service::MessageId::foreign_from(message_id))
            }
            ChatPlacement::Replace { message_id } => {
                Self::Replace(chat_service::MessageId::foreign_from(message_id))
            }
        }
    }
}

impl ForeignFrom<Severity> for AlertSeverity {
    fn foreign_from(severity: Severity) -> Self {
        match severity {
            Severity::Sev1 => Self::Sev1,
            Severity::Sev2 => Self::Sev2,
            Severity::Sev3 => Self::Sev3,
        }
    }
}

impl ForeignFrom<MessageId> for chat_service::MessageId {
    fn foreign_from(message_id: MessageId) -> Self {
        Self::ts(String::from(message_id))
    }
}

impl ForeignFrom<chat_service::MessageId> for Option<MessageId> {
    fn foreign_from(message_id: chat_service::MessageId) -> Self {
        message_id.as_ts().map(MessageId::new)
    }
}
