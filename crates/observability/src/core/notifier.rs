use api_models::observability::notifier::{NotifyDestination, NotifyRequest, NotifyResponse};
use error_stack::ResultExt;
use external_services::chat_service::{ChatTarget, Placement};

use crate::{
    domain::notifier::{AlertNotifier, Notifier},
    errors::notifier::NotifierResponse,
    routes::AppState,
    types::ApplicationResponse,
    utils::{
        notifier::{chat_client_for, chat_destination, chat_provider},
        ForeignFrom,
    },
};

pub async fn notify(state: AppState, request: NotifyRequest) -> NotifierResponse<NotifyResponse> {
    let outcome = match request.destination {
        NotifyDestination::Chat { id, placement } => {
            let destination = chat_destination(&state, &id)?;
            let provider = chat_provider(&state, destination)?;
            let notifier = AlertNotifier {
                client: chat_client_for(provider, &state)?,
                style: provider.style(),
            };
            let to = ChatTarget {
                channel: destination.channel.clone(),
                placement: Placement::foreign_from(placement),
            };
            notifier
                .notify(&to, &request.alert)
                .await
                .attach_printable_lazy(|| format!("chat destination `{id}`"))?
        }
    };
    Ok(ApplicationResponse::json(NotifyResponse::from(outcome)))
}
