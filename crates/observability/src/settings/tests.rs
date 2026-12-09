#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use super::{ChatClientConfig, ChatDestination, ChatSettings};

fn destinations(value: serde_json::Value) -> ChatSettings {
    ChatSettings {
        destinations: serde_json::from_value::<HashMap<String, ChatDestination>>(value).unwrap(),
    }
}

fn chat_with_ids(ids: &[&str]) -> ChatSettings {
    ChatSettings {
        destinations: ids
            .iter()
            .map(|id| {
                (
                    (*id).to_owned(),
                    ChatDestination {
                        client: ChatClientConfig::Log,
                        channel: String::new(),
                    },
                )
            })
            .collect(),
    }
}

#[test]
fn a_usable_destination_id_is_accepted() {
    chat_with_ids(&["sr_alerts", "zero-volume", "oncall2"])
        .validate()
        .unwrap();
}

#[test]
fn ids_that_cannot_round_trip_through_the_environment_are_rejected() {
    for id in ["SR_ALERTS", "sr__alerts", ""] {
        assert!(
            chat_with_ids(&[id]).validate().is_err(),
            "`{id}` should be rejected"
        );
    }
}

#[test]
fn a_destination_entry_holds_the_client_and_its_channel() {
    let chat = destinations(serde_json::json!({
        "sr_alerts": { "type": "xyne", "app_jwt": "jwt", "channel": "C123" },
        "escalation": { "type": "slack", "bot_token": "xoxb-1", "channel": "C456" },
        "smoke": { "type": "log" },
    }));
    chat.validate().unwrap();
    let sr_alerts = chat.destinations.get("sr_alerts").unwrap();
    assert!(matches!(sr_alerts.client, ChatClientConfig::Xyne(_)));
    assert_eq!(sr_alerts.channel, "C123");
    let escalation = chat.destinations.get("escalation").unwrap();
    assert!(matches!(escalation.client, ChatClientConfig::Slack(_)));
    assert_eq!(escalation.channel, "C456");
    assert!(matches!(
        chat.destinations.get("smoke").unwrap().client,
        ChatClientConfig::Log
    ));
}

#[test]
fn a_provider_destination_without_a_channel_is_rejected() {
    let chat = destinations(serde_json::json!({
        "sr_alerts": { "type": "xyne", "app_jwt": "jwt", "channel": "  " },
    }));
    assert!(chat.validate().is_err());
}
