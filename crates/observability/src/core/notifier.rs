use api_models::observability::notifier::{
    AlertNotification, ChatPlacement, NotifyDestination, NotifyRequest, NotifyResponse,
};
use error_stack::ResultExt;
use external_services::chat_service::{ChatTarget, Placement};

use crate::{
    domain::notifier::{AlertNotifier, Notifier, Outcome},
    errors::notifier::{NotifierResponse, NotifierResult},
    routes::AppState,
    settings::ChatDestination,
    types::ApplicationResponse,
    utils::{
        notifier::{chat_client_for, chat_destination, chat_provider},
        ForeignFrom,
    },
};

pub async fn notify(state: AppState, request: NotifyRequest) -> NotifierResponse<NotifyResponse> {
    let outcome = match request.destination {
        NotifyDestination::Chat { id, placement } => deliver_to_chat(
            &state,
            chat_destination(&state, &id)?,
            placement,
            &request.alert,
        )
        .await
        .attach_printable_lazy(|| format!("chat destination `{id}`"))?,
    };
    Ok(ApplicationResponse::json(NotifyResponse::from(outcome)))
}

pub async fn deliver_to_chat(
    state: &AppState,
    destination: &ChatDestination,
    placement: ChatPlacement,
    alert: &AlertNotification,
) -> NotifierResult<Outcome> {
    let provider = chat_provider(state, destination)?;
    let notifier = AlertNotifier {
        client: chat_client_for(provider, state)?,
        style: provider.style(),
    };
    let to = ChatTarget {
        channel: destination.channel.clone(),
        placement: Placement::foreign_from(placement),
    };
    notifier.notify(&to, alert).await
}
