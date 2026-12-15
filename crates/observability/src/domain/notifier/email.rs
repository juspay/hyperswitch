use api_models::observability::notifier::{AlertNotification, AlertSeverity};
use error_stack::{report, ResultExt};
use external_services::email::{EmailClient, EmailError, EmailRecipients, IntermediateString};
use hyperswitch_masking::PeekInterface;

use super::{Notifier, Outcome};
use crate::{
    errors::notifier::{NotifierError, NotifierResult},
    routes::AppState,
};

const HEADING_SEPARATOR: &str = " · ";

pub struct EmailNotifier<'a> {
    pub client: &'a dyn EmailClient<RichText = String>,
    pub proxy_url: Option<&'a String>,
}

impl<'a> EmailNotifier<'a> {
    pub fn for_state(state: &'a AppState) -> NotifierResult<Self> {
        let client = state
            .email_client
            .as_deref()
            .ok_or_else(|| report!(NotifierError::ProviderNotConfigured))
            .attach_printable("email is not configured")?;
        Ok(Self {
            client,
            proxy_url: state.conf.proxy.https_url.as_ref(),
        })
    }
}

impl Notifier for EmailNotifier<'_> {
    type Destination = EmailRecipients;

    async fn notify(
        &self,
        to: &EmailRecipients,
        alert: &AlertNotification,
    ) -> NotifierResult<Outcome> {
        let subject = construct_subject(alert);
        let body = self
            .client
            .convert_to_rich_text(IntermediateString::new(construct_body(alert, &subject)))
            .change_context(NotifierError::InternalServerError)?;
        self.client
            .send_email(to.clone(), subject, body, self.proxy_url)
            .await
            .map_err(|report| {
                let error = notifier_error_of(report.current_context());
                report.change_context(error)
            })?;
        // The email clients do not return the id of the email they sent.
        Ok(Outcome::Delivered { reference: None })
    }
}

// Every repeat of an alert gets the same subject, so mail clients keep them together.
fn construct_subject(alert: &AlertNotification) -> String {
    let headings: Vec<&str> = alert
        .headings
        .iter()
        .map(|heading| heading.trim())
        .collect();
    // A rule name is free text; a line break in a subject would end the header.
    headings.join(HEADING_SEPARATOR).replace(['\r', '\n'], " ")
}

// Labels come from log lines, so every value is escaped before it goes into the HTML.
fn construct_body(alert: &AlertNotification, subject: &str) -> String {
    let colour = severity_colour(alert.severity);
    let heading = escape_html(subject);
    let lines = escape_html(alert.body.peek()).replace('\n', "<br>");
    format!(
        "<!DOCTYPE html><html><body style=\"margin:0;padding:16px;font-family:Arial,sans-serif;color:#1f2937\">\
         <div style=\"border-left:4px solid {colour};padding:4px 12px\">\
         <h2 style=\"margin:0 0 12px;font-size:16px\">{heading}</h2>\
         <div style=\"font-size:14px;line-height:20px\">{lines}</div>\
         </div></body></html>"
    )
}

// The same colours as the chat providers' default style.
fn severity_colour(severity: AlertSeverity) -> &'static str {
    match severity {
        AlertSeverity::Sev1 => "#b71c1c",
        AlertSeverity::Sev2 => "#e65100",
        AlertSeverity::Sev3 => "#f9a825",
        AlertSeverity::Resolved => "#2eb886",
    }
}

fn escape_html(text: &str) -> String {
    text.chars().fold(
        String::with_capacity(text.len()),
        |mut escaped, character| {
            match character {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '"' => escaped.push_str("&quot;"),
                '\'' => escaped.push_str("&#39;"),
                character => escaped.push(character),
            }
            escaped
        },
    )
}

fn notifier_error_of(error: &EmailError) -> NotifierError {
    match error {
        EmailError::EmailSendingFailure => NotifierError::ProviderUnavailable,
        EmailError::ClientBuildingFailure
        | EmailError::TokenGenerationFailure
        | EmailError::NotImplemented
        | EmailError::ContentBuildFailure => NotifierError::InternalServerError,
    }
}
