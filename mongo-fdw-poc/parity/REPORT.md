# API parity: plain Postgres vs MongoDB-backed tables

All 158 operations in the v1 OpenAPI spec were sent to two routers built from the same commit of `main`: one on plain Postgres, one with all 50 tables stored in MongoDB. No operation behaved differently.

| Result | Operations |
| --- | ---: |
| Works, same | 88 |
| Works, same (list order varies) | 2 |
| Works, same (no database call) | 3 |
| Same error, database reached | 40 |
| Same error, before database | 12 |
| Not in this build | 13 |
| Different between the two | 0 |

## By area

| Area | Operations | Work, same | Same error, database reached | Same error, before database | Not in this build |
| --- | ---: | ---: | ---: | ---: | ---: |
| Payments | 19 | 8 | 11 | 0 | 0 |
| Routing | 15 | 9 | 0 | 0 | 6 |
| Disputes | 12 | 6 | 5 | 1 | 0 |
| Blocklist | 11 | 9 | 1 | 1 | 0 |
| Payouts | 11 | 3 | 7 | 1 | 0 |
| Subscriptions | 10 | 0 | 7 | 3 | 0 |
| Merchant Connector Account | 9 | 7 | 1 | 0 | 1 |
| Payment Methods | 9 | 8 | 1 | 0 | 0 |
| Authentication | 8 | 1 | 1 | 4 | 2 |
| Customers | 6 | 5 | 0 | 0 | 1 |
| Merchant Account | 5 | 5 | 0 | 0 | 0 |
| API Key | 5 | 5 | 0 | 0 | 0 |
| Profile | 5 | 5 | 0 | 0 | 0 |
| Refunds | 4 | 4 | 0 | 0 | 0 |
| Gsm | 4 | 4 | 0 | 0 | 0 |
| Card Issuer | 4 | 4 | 0 | 0 | 0 |
| Event | 4 | 2 | 2 | 0 | 0 |
| Organization | 3 | 3 | 0 | 0 | 0 |
| Mandates | 3 | 0 | 3 | 0 | 0 |
| Payment Links | 2 | 2 | 0 | 0 | 0 |
| Relay | 2 | 2 | 0 | 0 | 0 |
| Profile Acquirer | 2 | 0 | 0 | 0 | 2 |
| 3DS Decision Rule | 1 | 0 | 1 | 0 | 0 |
| Offers | 1 | 0 | 0 | 1 | 0 |
| Poll | 1 | 0 | 0 | 1 | 0 |
| Telephone Order | 1 | 0 | 0 | 0 | 1 |
| Platform | 1 | 1 | 0 | 0 | 0 |

## Every operation

HTTP is the status both routers returned. SQL is the number of statements the MongoDB-backed router sent; the plain one sent the same statements every time.

| Area | Operation | Result | HTTP | SQL | Note |
| --- | --- | --- | --- | ---: | --- |
| 3DS Decision Rule | `POST /three_ds_decision/execute` | Same error, database reached | 500 | 2 | HE_00 Something went wrong |
| API Key | `POST /api_keys/{merchant_id}` | Works, same | 200 | 3 |  |
| API Key | `GET /api_keys/{merchant_id}/list` | Works, same | 200 | 1 |  |
| API Key | `DELETE /api_keys/{merchant_id}/{key_id}` | Works, same | 200 | 2 |  |
| API Key | `GET /api_keys/{merchant_id}/{key_id}` | Works, same | 200 | 1 |  |
| API Key | `POST /api_keys/{merchant_id}/{key_id}` | Works, same | 200 | 2 |  |
| Authentication | `POST /authentication` | Works, same | 200 | 1 |  |
| Authentication | `POST /authentication/{authentication_id}/authenticate` | Same error, before database | 422 | 0 | IR_06 client_secret is not a valid parameter |
| Authentication | `POST /authentication/{authentication_id}/eligibility` | Same error, database reached | 422 | 1 | IR_29 authentication_connector_details is not available in business profile |
| Authentication | `GET /authentication/{authentication_id}/eligibility-check` | Same error, before database | 404 | 0 | IR_37 Eligibility check data not found for authentication id: authn_1Qh4acoPnkXz |
| Authentication | `POST /authentication/{authentication_id}/eligibility-check` | Same error, before database | 400 | 0 | IR_06 Json deserialize error: expected value at line 1 column 104 |
| Authentication | `POST /authentication/{authentication_id}/enabled_authn_methods_token` | Same error, before database | 422 | 0 | IR_06 client_secret is not a valid parameter |
| Authentication | `POST /authentication/{authentication_id}/redirect` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Authentication | `POST /authentication/{authentication_id}/sync` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Blocklist | `DELETE /blocklist` | Works, same | 200 | 1 |  |
| Blocklist | `GET /blocklist` | Works, same | 200 | 2 |  |
| Blocklist | `POST /blocklist` | Works, same | 200 | 3 |  |
| Blocklist | `GET /blocklist/batch` | Works, same | 200 | 2 |  |
| Blocklist | `POST /blocklist/batch` | Same error, before database | 400 | 0 | Multipart boundary is not found |
| Blocklist | `GET /blocklist/batch/{job_id}` | Same error, database reached | 404 | 1 | IR_37 Batch blocklist job `job_missing` not found |
| Blocklist | `POST /blocklist/clone` | Works, same | 200 | 3 |  |
| Blocklist | `GET /blocklist/count` | Works, same | 200 | 1 |  |
| Blocklist | `POST /blocklist/export` | Works, same | 200 | 2 |  |
| Blocklist | `GET /blocklist/lookup` | Works, same | 200 | 1 |  |
| Blocklist | `POST /blocklist/toggle` | Works, same | 200 | 2 |  |
| Card Issuer | `GET /card_issuers` | Works, same | 200 | 1 |  |
| Card Issuer | `POST /card_issuers` | Works, same | 200 | 1 |  |
| Card Issuer | `DELETE /card_issuers/{id}` | Works, same | 200 | 1 |  |
| Card Issuer | `PUT /card_issuers/{id}` | Works, same | 200 | 1 |  |
| Customers | `POST /customers` | Works, same | 200 | 4 |  |
| Customers | `GET /customers/list` | Works, same | 200 | 1 |  |
| Customers | `DELETE /customers/{customer_id}` | Works, same | 200 | 5 |  |
| Customers | `GET /customers/{customer_id}` | Works, same | 200 | 2 |  |
| Customers | `POST /customers/{customer_id}` | Works, same | 200 | 2 |  |
| Customers | `GET /v1/customers/reference/{merchant_reference_id}` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Disputes | `POST /disputes/accept/{dispute_id}` | Same error, database reached | 404 | 2 | HE_04 Dispute does not exist in our records |
| Disputes | `GET /disputes/aggregate` | Works, same | 200 | 1 |  |
| Disputes | `DELETE /disputes/evidence` | Same error, database reached | 404 | 2 | HE_04 Dispute does not exist in our records |
| Disputes | `POST /disputes/evidence` | Same error, database reached | 404 | 2 | HE_04 Dispute does not exist in our records |
| Disputes | `PUT /disputes/evidence` | Same error, before database | 400 | 0 | IR_04 Missing required param: evidence_type |
| Disputes | `GET /disputes/evidence/{dispute_id}` | Same error, database reached | 404 | 2 | HE_04 Dispute does not exist in our records |
| Disputes | `GET /disputes/filter` | Works, same | 200 | 1 |  |
| Disputes | `GET /disputes/list` | Works, same | 200 | 1 |  |
| Disputes | `GET /disputes/profile/aggregate` | Works, same | 200 | 1 |  |
| Disputes | `GET /disputes/profile/filter` | Works, same (no database call) | 200 | 0 |  |
| Disputes | `GET /disputes/profile/list` | Works, same | 200 | 1 |  |
| Disputes | `GET /disputes/{dispute_id}` | Same error, database reached | 404 | 2 | HE_04 Dispute does not exist in our records |
| Event | `POST /events/profile/list` | Works, same | 200 | 2 |  |
| Event | `POST /events/{merchant_id}` | Works, same | 200 | 2 |  |
| Event | `GET /events/{merchant_id}/{event_id}/attempts` | Same error, database reached | 404 | 1 | HE_02 Event does not exist in our records |
| Event | `POST /events/{merchant_id}/{event_id}/retry` | Same error, database reached | 404 | 1 | HE_02 Event does not exist in our records |
| Gsm | `POST /gsm` | Works, same | 200 | 1 |  |
| Gsm | `POST /gsm/delete` | Works, same | 200 | 1 |  |
| Gsm | `POST /gsm/get` | Works, same | 200 | 1 |  |
| Gsm | `POST /gsm/update` | Works, same | 200 | 1 |  |
| Mandates | `GET /customers/{customer_id}/mandates` | Same error, database reached | 404 | 1 | HE_02 Mandate does not exist in our records |
| Mandates | `POST /mandates/revoke/{mandate_id}` | Same error, database reached | 404 | 1 | HE_02 Mandate does not exist in our records |
| Mandates | `GET /mandates/{mandate_id}` | Same error, database reached | 404 | 1 | HE_02 Mandate does not exist in our records |
| Merchant Account | `POST /accounts` | Works, same | 200 | 8 |  |
| Merchant Account | `DELETE /accounts/{account_id}` | Works, same | 200 | 4 |  |
| Merchant Account | `GET /accounts/{account_id}` | Works, same | 200 | 2 |  |
| Merchant Account | `POST /accounts/{account_id}` | Works, same | 200 | 1 |  |
| Merchant Account | `POST /accounts/{account_id}/kv` | Works, same | 200 | 2 |  |
| Merchant Connector Account | `GET /account/{account_id}/connectors` | Works, same | 200 | 3 |  |
| Merchant Connector Account | `POST /account/{account_id}/connectors` | Works, same | 200 | 20 |  |
| Merchant Connector Account | `DELETE /account/{account_id}/connectors/{merchant_connector_id}` | Works, same | 200 | 7 |  |
| Merchant Connector Account | `GET /account/{account_id}/connectors/{merchant_connector_id}` | Works, same | 200 | 1 |  |
| Merchant Connector Account | `POST /account/{account_id}/connectors/{merchant_connector_id}` | Works, same | 200 | 3 |  |
| Merchant Connector Account | `POST /account/{account_id}/connectors/{merchant_connector_id}/webhook-token/generate` | Same error, database reached | 400 | 1 | IR_16 Webhook token is already configured for this merchant connector account; u |
| Merchant Connector Account | `POST /account/{account_id}/connectors/{merchant_connector_id}/webhook-token/revoke` | Works, same | 200 | 2 |  |
| Merchant Connector Account | `POST /account/{account_id}/connectors/{merchant_connector_id}/webhook-token/rotate` | Works, same | 200 | 2 |  |
| Merchant Connector Account | `POST /account/{account_id}/webhooks/{merchant_connector_id}` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Offers | `POST /offer_engine/offers/list` | Same error, before database | 403 | 0 | IR_22 Access forbidden. Not authorized to access this resource offer_engine |
| Organization | `POST /organization` | Works, same | 200 | 1 |  |
| Organization | `GET /organization/{id}` | Works, same | 200 | 1 |  |
| Organization | `PUT /organization/{id}` | Works, same | 200 | 1 |  |
| Payment Links | `POST /payment_link/list` | Works, same | 200 | 2 |  |
| Payment Links | `POST /payment_link/profile/list` | Works, same | 200 | 2 |  |
| Payment Methods | `GET /account/payment_methods` | Works, same (list order varies) | 200 | 1 |  |
| Payment Methods | `GET /customers/payment_methods` | Works, same | 200 | 4 |  |
| Payment Methods | `GET /customers/{customer_id}/payment_methods` | Works, same | 200 | 2 |  |
| Payment Methods | `POST /customers/{customer_id}/payment_methods/{payment_method_id}/default` | Works, same | 200 | 3 |  |
| Payment Methods | `POST /payment_methods` | Works, same | 200 | 13 |  |
| Payment Methods | `DELETE /payment_methods/{method_id}` | Same error, database reached | 500 | 3 | HE_00 Something went wrong |
| Payment Methods | `GET /payment_methods/{method_id}` | Works, same | 200 | 2 |  |
| Payment Methods | `POST /payment_methods/{method_id}/update` | Works, same | 200 | 5 |  |
| Payment Methods | `GET /payments/{payment_id}/client` | Works, same (list order varies) | 200 | 9 |  |
| Payments | `GET /payment_link/{payment_link_id}` | Works, same | 200 | 1 |  |
| Payments | `POST /payments` | Works, same | 200 | 74 |  |
| Payments | `GET /payments/list` | Works, same | 200 | 14 |  |
| Payments | `POST /payments/session_tokens` | Works, same | 200 | 4 |  |
| Payments | `GET /payments/{payment_id}` | Works, same | 200 | 9 |  |
| Payments | `POST /payments/{payment_id}` | Works, same | 200 | 6 |  |
| Payments | `POST /payments/{payment_id}/3ds/authentication` | Same error, database reached | 400 | 2 | IR_16 You cannot authenticate this payment because payment_attempt.external_thre |
| Payments | `POST /payments/{payment_id}/cancel` | Same error, database reached | 400 | 2 | IR_16 You cannot cancel this payment because it has status succeeded |
| Payments | `GET /payments/{payment_id}/cancel_post_capture` | Same error, database reached | 400 | 3 | IR_16 Post-capture sync is allowed only after a post-capture void has been initi |
| Payments | `POST /payments/{payment_id}/cancel_post_capture` | Works, same | 200 | 8 |  |
| Payments | `POST /payments/{payment_id}/capture` | Same error, database reached | 400 | 2 | IR_14 This Payment could not be captured because it has a payment.status of succ |
| Payments | `POST /payments/{payment_id}/complete_authorize` | Same error, database reached | 400 | 5 | IR_39 No eligible connector was found for the current payment method configurati |
| Payments | `POST /payments/{payment_id}/confirm` | Works, same | 200 | 13 |  |
| Payments | `POST /payments/{payment_id}/eligibility` | Same error, database reached | 422 | 1 | IR_29 Invalid or expired payment token |
| Payments | `POST /payments/{payment_id}/eligibility_check` | Same error, database reached | 422 | 1 | IR_29 Invalid or expired payment token |
| Payments | `POST /payments/{payment_id}/extend_authorization` | Same error, database reached | 400 | 1 | IR_16 You cannot extend authorization this payment because it has status succeed |
| Payments | `POST /payments/{payment_id}/incremental_authorization` | Same error, database reached | 400 | 1 | IR_16 You cannot increment authorization this payment because it has status succ |
| Payments | `POST /payments/{payment_id}/post_session_tokens` | Same error, database reached | 400 | 3 | IR_39 No eligible connector was found for the current payment method configurati |
| Payments | `POST /payments/{payment_id}/update_metadata` | Same error, database reached | 400 | 5 | CE_00 IR_20: Update metadata is not implemented for this connector |
| Payouts | `POST /payouts/create` | Same error, database reached | 400 | 2 | IR_16 Payouts are disabled by configuration |
| Payouts | `POST /payouts/filter` | Works, same | 200 | 4 |  |
| Payouts | `GET /payouts/list` | Works, same | 200 | 3 |  |
| Payouts | `POST /payouts/list` | Works, same | 200 | 3 |  |
| Payouts | `GET /payouts/{payout_id}` | Same error, database reached | 404 | 1 | HE_02 Payout does not exist in our records |
| Payouts | `PUT /payouts/{payout_id}` | Same error, before database | 422 | 0 | IR_06 amount cannot be updated through this payout API |
| Payouts | `POST /payouts/{payout_id}/accept` | Same error, database reached | 404 | 1 | HE_02 Payout does not exist in our records |
| Payouts | `POST /payouts/{payout_id}/cancel` | Same error, database reached | 404 | 1 | HE_02 Payout does not exist in our records |
| Payouts | `POST /payouts/{payout_id}/confirm` | Same error, database reached | 404 | 1 | HE_02 Payout does not exist in our records |
| Payouts | `POST /payouts/{payout_id}/fulfill` | Same error, database reached | 404 | 1 | HE_02 Payout does not exist in our records |
| Payouts | `POST /payouts/{payout_id}/reject` | Same error, database reached | 404 | 1 | HE_02 Payout does not exist in our records |
| Platform | `POST /user/create_platform` | Works, same | 200 | 12 |  |
| Poll | `GET /poll/status/{poll_id}` | Same error, before database | 404 | 0 | HE_02 Poll does not exist in our records |
| Profile | `GET /account/{account_id}/business_profile` | Works, same | 200 | 2 |  |
| Profile | `POST /account/{account_id}/business_profile` | Works, same | 200 | 4 |  |
| Profile | `DELETE /account/{account_id}/business_profile/{profile_id}` | Works, same | 200 | 1 |  |
| Profile | `GET /account/{account_id}/business_profile/{profile_id}` | Works, same (no database call) | 200 | 0 |  |
| Profile | `POST /account/{account_id}/business_profile/{profile_id}` | Works, same | 200 | 2 |  |
| Profile Acquirer | `POST /profile_acquirers` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Profile Acquirer | `POST /profile_acquirers/{profile_id}/{profile_acquirer_id}` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Refunds | `POST /refunds` | Works, same | 200 | 11 |  |
| Refunds | `POST /refunds/list` | Works, same | 200 | 2 |  |
| Refunds | `GET /refunds/{refund_id}` | Works, same | 200 | 3 |  |
| Refunds | `POST /refunds/{refund_id}` | Works, same | 200 | 2 |  |
| Relay | `POST /relay` | Works, same | 200 | 2 |  |
| Relay | `GET /relay/{relay_id}` | Works, same | 200 | 1 |  |
| Routing | `POST /account/{account_id}/business_profile/{profile_id}/dynamic_routing/contracts/toggle` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Routing | `POST /account/{account_id}/business_profile/{profile_id}/dynamic_routing/elimination/create` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Routing | `POST /account/{account_id}/business_profile/{profile_id}/dynamic_routing/elimination/toggle` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Routing | `POST /account/{account_id}/business_profile/{profile_id}/dynamic_routing/success_based/create` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Routing | `POST /account/{account_id}/business_profile/{profile_id}/dynamic_routing/success_based/toggle` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
| Routing | `GET /routing` | Works, same | 200 | 1 |  |
| Routing | `POST /routing` | Works, same | 200 | 1 |  |
| Routing | `GET /routing/active` | Works, same | 200 | 3 |  |
| Routing | `POST /routing/deactivate` | Works, same | 200 | 2 |  |
| Routing | `GET /routing/default` | Not in this build | 405 | 0 | IR_03 The HTTP method is not applicable for this API |
| Routing | `POST /routing/default` | Works, same | 200 | 2 |  |
| Routing | `GET /routing/default/profile` | Works, same (no database call) | 200 | 0 |  |
| Routing | `POST /routing/default/profile/{profile_id}` | Works, same | 200 | 2 |  |
| Routing | `GET /routing/{routing_algorithm_id}` | Works, same | 200 | 1 |  |
| Routing | `POST /routing/{routing_algorithm_id}/activate` | Works, same | 200 | 2 |  |
| Subscriptions | `POST /subscriptions` | Same error, before database | 422 | 0 | IR_06 Missing required field: Either payment_method_data or payment_method_id mu |
| Subscriptions | `POST /subscriptions/create` | Same error, database reached | 400 | 1 | IR_04 Missing required param: billing_processor_id |
| Subscriptions | `GET /subscriptions/estimate` | Same error, before database | 400 | 0 | IR_04 Missing required param: billing_processor_id |
| Subscriptions | `GET /subscriptions/items` | Same error, before database | 400 | 0 | IR_04 Missing required param: billing_processor_id |
| Subscriptions | `GET /subscriptions/{subscription_id}` | Same error, database reached | 404 | 1 | IR_37 subscription not found for id: MISSING_SUB |
| Subscriptions | `POST /subscriptions/{subscription_id}/cancel` | Same error, database reached | 404 | 1 | IR_37 subscription not found for id: MISSING_SUB |
| Subscriptions | `POST /subscriptions/{subscription_id}/confirm` | Same error, database reached | 404 | 1 | IR_37 subscription not found for id: MISSING_SUB |
| Subscriptions | `POST /subscriptions/{subscription_id}/pause` | Same error, database reached | 404 | 1 | IR_37 subscription not found for id: MISSING_SUB |
| Subscriptions | `POST /subscriptions/{subscription_id}/resume` | Same error, database reached | 404 | 1 | IR_37 subscription not found for id: MISSING_SUB |
| Subscriptions | `PUT /subscriptions/{subscription_id}/update` | Same error, database reached | 404 | 1 | IR_37 subscription not found for id: MISSING_SUB |
| Telephone Order | `POST /telephone_order/{merchant_id}/{provider}` | Not in this build | 404 | 0 | IR_02 Unrecognized request URL |
