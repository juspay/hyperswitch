use api_models::observability::notifier::{NotifyDestination, NotifyRequest, NotifyResponse};
use error_stack::{report, ResultExt};
use external_services::chat_service::{ChatTarget, MessageId};

use crate::{
    domain::notifier::Notifier,
    errors::notifier::{NotifierError, NotifierResponse},
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn notify(state: AppState, request: NotifyRequest) -> NotifierResponse<NotifyResponse> {
    if request.alert.title.trim().is_empty() {
        return Err(report!(NotifierError::InvalidRequest)
            .attach_printable("alert title must not be empty"));
    }
    let outcome = match request.destination {
        NotifyDestination::Chat { id, thread } => {
            let destination = state
                .conf
                .chat
                .get_inner()
                .destinations
                .get(&id)
                .ok_or_else(|| report!(NotifierError::UnknownDestination))?;
            let client = destination
                .client
                .client(state.conf.proxy.clone())
                .change_context(NotifierError::InternalServerError)
                .attach_printable_lazy(|| format!("chat destination `{id}` is not usable"))?;
            let to = ChatTarget {
                channel: destination.channel.clone(),
                thread: thread
                    .filter(|thread| !thread.trim().is_empty())
                    .map(MessageId::ts),
            };
            client
                .notify(&to, &request.alert)
                .await
                .attach_printable_lazy(|| format!("chat destination `{id}`"))?
        }
    };
    Ok(ApplicationResponse::json(NotifyResponse::from(outcome)))
}
