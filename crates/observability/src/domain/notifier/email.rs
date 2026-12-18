use common_types::observability::alert_occurrence::AlertOccurrenceData;
use error_stack::{report, ResultExt};
use external_services::email::{EmailClient, EmailError, EmailRecipients, IntermediateString};

use super::{body_labels, condition_of, heading_of, AlertNotifier, Notifier, Outcome};
use crate::{
    domain_models::{
        alert_label::AlertLabel, alert_occurrence::AlertOccurrence, alert_rules::StoredAlertRule,
    },
    errors::notifier::{NotifierError, NotifierResult},
    routes::AppState,
    services::metrics::MetricsSources,
};

const HEADING_SEPARATOR: &str = " · ";
// A longer value is shown as a preformatted block instead of inline text.
const INLINE_VALUE_MAX_CHARS: usize = 100;

/// An alert as an email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailContent {
    pub subject: String,
    /// The body, as HTML.
    pub body: String,
}

/// The email client, with the proxy it sends through.
pub struct EmailSender<'a> {
    pub client: &'a dyn EmailClient<RichText = String>,
    pub proxy_url: Option<&'a String>,
}

// Emails are not styled yet.
impl<'a> AlertNotifier<'a, EmailSender<'a>, ()> {
    pub fn for_email(state: &'a AppState) -> NotifierResult<Self> {
        let client = state
            .email_client
            .as_deref()
            .ok_or_else(|| report!(NotifierError::ProviderNotConfigured))
            .attach_printable("email is not configured")?;
        Ok(Self {
            client: EmailSender {
                client,
                proxy_url: state.conf.proxy.https_url.as_ref(),
            },
            style: &(),
        })
    }
}

impl Notifier for AlertNotifier<'_, EmailSender<'_>, ()> {
    type Destination = EmailRecipients;
    type Content = EmailContent;

    async fn notify(
        &self,
        to: &EmailRecipients,
        content: &EmailContent,
    ) -> NotifierResult<Outcome> {
        let EmailSender { client, proxy_url } = &self.client;
        let body = client
            .convert_to_rich_text(IntermediateString::new(content.body.clone()))
            .change_context(NotifierError::InternalServerError)?;
        client
            .send_email(to.clone(), content.subject.clone(), body, *proxy_url)
            .await
            .map_err(|report| {
                let error = notifier_error_of(report.current_context());
                report.change_context(error)
            })?;
        // The email clients do not return the id of the email they sent.
        Ok(Outcome::Delivered { reference: None })
    }
}

/// Formats an alert as an email: the subject from `titles` and the body from the alert's facts and
/// then the `body` labels, both lists being label keys.
pub fn email_notification_of(
    state: &AppState,
    occurrence: &AlertOccurrence,
    rule: &StoredAlertRule,
    labels: &[AlertLabel],
    titles: &[String],
    body: &[String],
) -> EmailContent {
    // Every repeat of an alert gets the same subject, so mail clients keep them together. A label
    // or a rule name is free text, and a line break in a subject would end the header.
    let subject = heading_of(labels, titles, rule.name.clone())
        .join(HEADING_SEPARATOR)
        .replace(['\r', '\n'], " ");
    let explore_link = MetricsSources::from_settings(state)
        .explore_url(&rule.config.query, occurrence.created_at)
        .map(|url| {
            format!(
                "<p style=\"margin:0 0 16px\"><a href=\"{}\">Open in Grafana</a></p>",
                escape_html(url.as_str())
            )
        })
        .unwrap_or_default();
    let AlertOccurrenceData::V1(data) = &occurrence.occurrence_data;
    let facts: String = [
        ("Evaluated", format!("{} UTC", occurrence.created_at)),
        ("Description", data.description.clone()),
        ("Condition", condition_of(occurrence, rule)),
        (
            "Latest value",
            data.current
                .map_or_else(|| "no data".to_owned(), |value| value.to_string()),
        ),
        ("Definition", rule.id.clone()),
    ]
    .iter()
    .map(|(key, value)| construct_row(key, value))
    .collect();
    let label_rows: String = body_labels(labels, titles, body)
        .into_iter()
        .map(|(key, value)| construct_row(key, value))
        .collect();
    let labels_section = if label_rows.is_empty() {
        String::new()
    } else {
        format!(
            "<h3 style=\"margin:16px 0 8px;font-size:14px\">Labels</h3>\
             <table style=\"border-collapse:collapse;font-size:14px\">{label_rows}</table>"
        )
    };
    let body = format!(
        "<!DOCTYPE html><html><body style=\"margin:0;padding:16px;font-family:Arial,sans-serif\">\
         <h2 style=\"margin:0 0 12px;font-size:16px\">{heading}</h2>\
         {explore_link}\
         <table style=\"border-collapse:collapse;font-size:14px\">{facts}</table>\
         {labels_section}\
         </body></html>",
        heading = escape_html(&subject),
    );
    EmailContent { subject, body }
}

// Labels come from log lines, so every key and value is escaped before it goes into the HTML.
fn construct_row(key: &str, value: &str) -> String {
    let value = if value.contains('\n') || value.chars().count() > INLINE_VALUE_MAX_CHARS {
        format!(
            "<pre style=\"margin:0;white-space:pre-wrap;font-family:monospace\">{}</pre>",
            escape_html(value)
        )
    } else {
        escape_html(value)
    };
    format!(
        "<tr><td style=\"padding:4px 12px 4px 0;vertical-align:top;font-weight:bold;white-space:nowrap\">{}</td>\
         <td style=\"padding:4px 0;vertical-align:top\">{value}</td></tr>",
        escape_html(key)
    )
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
