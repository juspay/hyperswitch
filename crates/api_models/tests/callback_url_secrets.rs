#![cfg(feature = "v1")]

use api_models::{
    admin::RevealWebhookUrl,
    payments::{
        NextActionData, PollConfigResponse, RedirectionResponse, ThreeDsData, ThreeDsMethodData,
    },
};
use hyperswitch_masking::Secret;

const CALLBACK_TOKEN: &str = "d9dc53cc-d1a1-4f57-9077-d20c2d614daa";
const CALLBACK_URL: &str = "https://router.test/payments/pay/merchant/redirect/token/d9dc53cc-d1a1-4f57-9077-d20c2d614daa/authorize/stripe";
const MASKED_CALLBACK_URL: &str =
    "https://router.test/payments/pay/merchant/redirect/token/d9dc****/authorize/stripe";

/// The witness the revealed-URL type demands; forging one (and the owner
/// marker it requires) in a test is the deliberate act the type exists to
/// make visible.
#[cfg(test)]
struct TestTokenOwner;

#[cfg(test)]
impl api_models::admin::WebhookUrlMintOwner for TestTokenOwner {}

#[cfg(test)]
fn mint_witness() -> common_utils::closed_loop_token::MintTokenOutcome<TestTokenOwner> {
    common_utils::closed_loop_token::MintTokenOutcome {
        owner: TestTokenOwner,
        new_token: common_utils::closed_loop_token::ClosedLoopToken::new(
            CALLBACK_TOKEN.to_string(),
        ),
        pending_verification: false,
    }
}

#[cfg(test)]
fn assert_secret_serialization<T: serde::Serialize + std::fmt::Debug>(
    response: &T,
    url_fields: &[&str],
) {
    assert_wire_values_and_log_masking(
        response,
        &url_fields
            .iter()
            .map(|field| (*field, CALLBACK_URL))
            .collect::<Vec<_>>(),
    );
}

#[cfg(test)]
fn assert_wire_values_and_log_masking<T: serde::Serialize + std::fmt::Debug>(
    response: &T,
    url_fields: &[(&str, &str)],
) {
    let wire = serde_json::to_value(response).expect("wire response");
    for (field, expected) in url_fields {
        assert_eq!(
            wire.pointer(field).and_then(serde_json::Value::as_str),
            Some(*expected),
            "{field}"
        );
    }
    let logged = hyperswitch_masking::masked_serialize(response).expect("masked response");
    assert!(!logged.to_string().contains(CALLBACK_TOKEN));
    assert!(!format!("{response:?}").contains(CALLBACK_TOKEN));
}

#[test]
fn webhook_token_rotation_url_is_masked_in_logs() {
    let response = api_models::admin::MerchantConnectorWebhookTokenResponse {
        webhook_url: mint_witness().reveal_webhook_url(Secret::new(CALLBACK_URL.to_string())),
    };
    assert_secret_serialization(&response, &["/webhook_url"]);
}

#[test]
fn masked_webhook_url_hides_the_token_by_construction() {
    let masked = api_models::admin::MaskedWebhookUrl::new(
        Secret::new(CALLBACK_URL.to_string()),
        &Secret::new(CALLBACK_TOKEN.to_string()),
    );
    assert_wire_values_and_log_masking(&masked, &[("", MASKED_CALLBACK_URL)]);

    let secure = api_models::admin::SecureWebhookUrl::Masked(masked);
    assert_wire_values_and_log_masking(&secure, &[("", MASKED_CALLBACK_URL)]);

    // The one-time reveal needs the mint outcome as witness and serializes in full.
    let secure = api_models::admin::SecureWebhookUrl::Revealed(
        mint_witness().reveal_webhook_url(Secret::new(CALLBACK_URL.to_string())),
    );
    assert_wire_values_and_log_masking(&secure, &[("", CALLBACK_URL)]);
}

#[test]
fn callback_urls_remain_strings_on_the_wire_and_are_masked_in_logs() {
    let url = || Secret::new(CALLBACK_URL.to_string());
    assert_secret_serialization(
        &NextActionData::RedirectToUrl {
            redirect_to_url: url(),
        },
        &["/redirect_to_url"],
    );
    assert_secret_serialization(
        &NextActionData::RedirectInsidePopup {
            popup_url: url(),
            redirect_response_url: url(),
        },
        &["/popup_url", "/redirect_response_url"],
    );
    assert_secret_serialization(
        &NextActionData::ThreeDsInvoke {
            three_ds_data: ThreeDsData {
                three_ds_authentication_url: url(),
                three_ds_authorize_url: url(),
                three_ds_method_details: ThreeDsMethodData::AcsThreeDsMethodData {
                    three_ds_method_data_submission: false,
                    three_ds_method_data: None,
                    three_ds_method_url: None,
                    three_ds_method_key: None,
                    consume_post_message_for_three_ds_method_completion: false,
                },
                poll_config: PollConfigResponse {
                    poll_id: "poll_test".to_string(),
                    delay_in_secs: 1,
                    frequency: 1,
                },
                message_version: None,
                directory_server_id: None,
                card_network: None,
                three_ds_connector: None,
            },
        },
        &[
            "/three_ds_data/three_ds_authentication_url",
            "/three_ds_data/three_ds_authorize_url",
        ],
    );
    assert_secret_serialization(
        &RedirectionResponse {
            return_url: String::new(),
            params: vec![("return_url".to_string(), url())],
            return_url_with_query_params: url(),
            http_method: "GET".to_string(),
            headers: vec![],
        },
        &["/return_url_with_query_params", "/params/0/1"],
    );
}
