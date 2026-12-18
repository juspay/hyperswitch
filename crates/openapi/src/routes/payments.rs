/// Payments - Create
///
/// Creates a payment resource, which represents a customer's intent to pay.
/// To retrieve a payment by your own ID, send it as `payment_id` when creating the payment. For example, `"payment_id": "order_1234"` lets you call `GET /payments/order_1234`.
///
/// This endpoint is the starting point for every payment flow: one-time payments, 3DS payments, manual capture, saving a card, setting up mandates, recurring payments and split payments. Send `confirm: true` with payment method details to create and authorize the payment in one call; otherwise confirm it later with `POST /payments/{payment_id}/confirm`.
///
/// See [User Guides](/v1/payments/user-guides) for card saving, zero-dollar setup, payment links, multiple captures and routing.
///
/// With card details, send `payment_method_type` as `credit` or `debit`. Without it, the payment can succeed but a refund can fail with `IR_04`. If a later charge using the saved card returns `IR_39` (no eligible connector), check whether the original payment omitted `payment_method_type` and returned `setup_future_usage: on_session`.
///
/// To pay and save a new card in one call, omit `payment_type` and include `customer.id` or `customer_id`, `setup_future_usage` and `customer_acceptance`. Without consent, the payment can succeed without saving the card.
///
/// To set up a card without charging it, send `"amount": 0` and `"payment_type": "setup_mandate"`. On Checkout.com and Stripe, a positive amount sent with `setup_mandate` is not charged even if the status is `succeeded`. In example 05, `single_use.amount` limits the later charge.
///
/// For a saved card with the customer present, create the payment with the customer ID and leave it unconfirmed (example 08).
/// Use the returned `client_secret` in `GET /customers/payment_methods?client_secret={client_secret}` with your publishable key in `api-key`.
/// Send the selected `customer_payment_methods[].payment_token` to `POST /payments/{payment_id}/confirm`.
/// Using a token from `GET /customers/{customer_id}/payment_methods` directly in Create can return `404` `HE_02`.
///
/// To charge a card saved for off-session use, use the same profile as the original payment. Send the same customer ID, `"confirm": true`, `"off_session": true` and `"recurring_details": {"type": "payment_method_id", "data": "pm_..."}`. Use the `payment_method_id` from the first payment's response as `data`. A top-level `payment_method_id` is rejected.
///
/// To create a payment link, send `"payment_link": true` and `return_url` in the same request. Omit `confirm` or set it to `false`. The response includes the hosted URL in `payment_link.link`.
///
#[utoipa::path(
    post,
    path = "/payments",
    request_body(
        content = PaymentsCreateRequest,
        examples(
            (
                "01. Create a payment with minimal fields" = (
                    value = json!({"amount": 6540,"currency": "USD"})
                )
            ),
            (
                "02. Create a payment with customer details and metadata" = (
                    value = json!({
                    "amount": 6540,
                    "currency": "USD",
                    "payment_id": "order_1234",
                    "customer": {
                      "id": "cus_abcdefgh",
                      "name": "John Dough",
                      "phone": "9123456789",
                      "email": "john@example.com"
                    },
                    "description": "It's my first payment request",
                    "statement_descriptor_name": "joseph",
                    "statement_descriptor_suffix": "JS",
                    "metadata": {
                      "udf1": "some-value",
                      "udf2": "some-value"
                    }
                  })
                )
            ),
            (
                "03. Create a 3DS payment" = (
                    value = json!({
                    "amount": 6540,
                    "currency": "USD",
                    "authentication_type": "three_ds"
                  })
                )
            ),
            (
                "04. Create a payment for a single manual capture" = (
                    value = json!({
                    "amount": 6540,
                    "currency": "USD",
                    "capture_method": "manual"
                  })
                )
            ),
            (
                "04b. Authorize a card for multiple captures" = (
                    value = json!({
                    "amount": 10000,
                    "currency": "USD",
                    "capture_method": "manual_multiple",
                    "confirm": true,
                    "authentication_type": "no_three_ds",
                    "payment_method": "card",
                    "payment_method_type": "credit",
                    "payment_method_data": {
                      "card": {
                        "card_number": "4242424242424242",
                        "card_exp_month": "10",
                        "card_exp_year": "2030",
                        "card_holder_name": "Jo Doe",
                        "card_cvc": "123"
                      }
                    }
                  })
                )
            ),
            (
                "05. Create a setup mandate payment" = (
                    value = json!({
                    "amount": 0,
                    "payment_type": "setup_mandate",
                    "currency": "USD",
                    "confirm": true,
                    "customer": {
                      "id": "StripeCustomer123"
                    },
                    "authentication_type": "no_three_ds",
                    "payment_method": "card",
                    "payment_method_type": "credit",
                    "payment_method_data": {
                      "card": {
                        "card_number": "4242424242424242",
                        "card_exp_month": "10",
                        "card_exp_year": "2030",
                        "card_holder_name": "joseph Doe",
                        "card_cvc": "123"
                      }
                    },
                    "setup_future_usage": "off_session",
                    "mandate_data": {
                      "customer_acceptance": {
                        "acceptance_type": "online",
                        "accepted_at": "2026-12-01T10:00:00.000Z",
                        "online": {
                          "ip_address": "192.0.2.1",
                          "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
                        }
                      },
                      "mandate_type": {
                        "single_use": {
                          "amount": 6540,
                          "currency": "USD"
                        }
                      }
                    },
                    "customer_acceptance": {
                      "acceptance_type": "online",
                      "accepted_at": "2026-12-01T10:00:00.000Z",
                      "online": {
                        "ip_address": "192.0.2.1",
                        "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
                      }
                    }
                  })
                )
            ),
            (
                "06. Create a recurring payment with a mandate" = (
                    value = json!({
                    "amount": 6540,
                    "currency": "USD",
                    "confirm": true,
                    "customer": {
                      "id": "StripeCustomer123"
                    },
                    "authentication_type": "no_three_ds",
                    "recurring_details": {
                      "type": "mandate_id",
                      "data": "{{mandate_id}}"
                    },
                    "off_session": true
                  })
                )
            ),
            (
                "07. Create a payment and save the card" = (
                    value = json!({
                    "amount": 6540,
                    "currency": "USD",
                    "confirm": true,
                    "customer": {
                      "id": "StripeCustomer123"
                    },
                    "authentication_type": "no_three_ds",
                    "payment_method": "card",
                    "payment_method_type": "credit",
                    "payment_method_data": {
                      "card": {
                        "card_number": "4242424242424242",
                        "card_exp_month": "10",
                        "card_exp_year": "2030",
                        "card_holder_name": "joseph Doe",
                        "card_cvc": "123"
                      }
                    },
                    "customer_acceptance": {
                      "acceptance_type": "online",
                      "accepted_at": "2026-12-01T10:00:00.000Z",
                      "online": {
                        "ip_address": "192.0.2.1",
                        "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
                      }
                    },
                    "setup_future_usage": "off_session"
                  })
                )
            ),
            (
                "07b. Charge the card saved in example 07 without the customer present" = (
                    value = json!({
                    "amount": 6540,
                    "currency": "USD",
                    "confirm": true,
                    "customer": {
                      "id": "StripeCustomer123"
                    },
                    "off_session": true,
                    "recurring_details": {
                      "type": "payment_method_id",
                      "data": "{{payment_method_id}}"
                    }
                  })
                )
            ),
            (
                "08. Start a saved card checkout (list cards with client_secret, then confirm)" = (
                    value = json!({
                    "amount": 10000,
                    "currency": "USD",
                    "customer_id": "cus_123"
                  })
                )
            ),
            (
                "09. Create a payment with billing details" = (
                    value = json!({
                    "amount": 6540,
                    "currency": "USD",
                    "customer": {
                      "id": "cus_abcdefgh"
                    },
                    "billing": {
                      "address": {
                        "line1": "1467",
                        "line2": "Harrison Street",
                        "line3": "Harrison Street",
                        "city": "San Francisco",
                        "state": "California",
                        "zip": "94122",
                        "country": "US",
                        "first_name": "joseph",
                        "last_name": "Doe"
                      },
                      "phone": {
                        "number": "9123456789",
                        "country_code": "+1"
                      }
                    }
                })
            )
            ),
            (
              "10. Create a Stripe Split Payments CIT call" = (
                value = json!({
                  "amount": 200,
                  "currency": "USD",
                  "profile_id": "pro_abcdefghijklmnop",
                  "confirm": true,
                  "capture_method": "automatic",
                  "amount_to_capture": 200,
                  "customer": {
                    "id": "StripeCustomer123"
                  },
                  "setup_future_usage": "off_session",
                  "customer_acceptance": {
                      "acceptance_type": "online",
                      "accepted_at": "2026-12-01T10:00:00.000Z",
                      "online": {
                          "ip_address": "192.0.2.1",
                          "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
                      }
                  },
                  "authentication_type": "no_three_ds",
                  "return_url": "https://hyperswitch.io",
                  "name": "John Doe",
                  "phone": "999999999",
                  "phone_country_code": "+65",
                  "description": "It's my first payment request",
                  "payment_method": "card",
                  "payment_method_type": "debit",
                  "payment_method_data": {
                      "card": {
                          "card_number": "4242424242424242",
                          "card_exp_month": "09",
                          "card_exp_year": "2030",
                          "card_holder_name": "joseph Doe",
                          "card_cvc": "123"
                      }
                  },
                  "billing": {
                      "address": {
                          "line1": "1467",
                          "line2": "Harrison Street",
                          "line3": "Harrison Street",
                          "city": "San Francisco",
                          "state": "California",
                          "zip": "94122",
                          "country": "US",
                          "first_name": "joseph",
                          "last_name": "Doe"
                      },
                      "phone": {
                          "number": "9999999999",
                          "country_code": "+1"
                      }
                  },
                  "split_payments": {
                      "stripe_split_payment": {
                          "charge_type": "direct",
                          "application_fees": 100,
                          "transfer_account_id": "acct_123456789"
                      }
                  }
              })
              )
            ),
            (
              "11. Create a Stripe Split Payments MIT call" = (
                value = json!({
                  "amount": 200,
                  "currency": "USD",
                  "profile_id": "pro_abcdefghijklmnop",
                  "customer": {
                    "id": "StripeCustomer123"
                  },
                  "description": "Subsequent Mandate Test Payment (MIT from New CIT Demo)",
                  "confirm": true,
                  "off_session": true,
                  "recurring_details": {
                      "type": "payment_method_id",
                      "data": "pm_123456789"
                  },
                  "split_payments": {
                      "stripe_split_payment": {
                          "charge_type": "direct",
                          "application_fees": 11,
                          "transfer_account_id": "acct_123456789"
                      }
                  }
              })
              )
            ),
            (
                "07c. Charge a card with a network transaction ID from another processor" = (
                    value = json!({
                    "amount": 10000,
                    "currency": "USD",
                    "confirm": true,
                    "capture_method": "automatic",
                    "payment_method": "card",
                    "payment_method_type": "credit",
                    "off_session": true,
                    "recurring_details": {
                      "type": "network_transaction_id_and_card_details",
                      "data": {
                        "card_number": "4242424242424242",
                        "card_exp_month": "10",
                        "card_exp_year": "2030",
                        "card_holder_name": "Jo Doe",
                        "network_transaction_id": "{{network_transaction_id}}"
                      }
                    }
                  })
                )
            ),
            (
                "08b. Create a payment link" = (
                    value = json!({
                        "amount": 10000,
                        "currency": "USD",
                        "payment_link": true,
                        "return_url": "https://example.com/done"
                    })
                )
            ),
        ),
    ),
    responses(
        (status = 200, description = "Payment created", body = PaymentsCreateResponseOpenApi,
            examples(
                ("01. Response for minimal payment creation (requires payment method)" = (
                    value = json!({
                        "payment_id": "pay_syxxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "requires_payment_method",
                        "amount": 6540,
                        "currency": "USD",
                        "client_secret": "pay_syxxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2023-10-26T10:00:00Z",
                        "amount_capturable": 6540,
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "expires_on": "2023-10-26T10:15:00Z"
                    })
                )),
                ("02. Response for payment with customer details (requires payment method)" = (
                    value = json!({
                        "payment_id": "order_1234",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "requires_payment_method",
                        "amount": 6540,
                        "currency": "USD",
                        "customer_id": "cus_abcdefgh",
                        "customer": {
                            "id": "cus_abcdefgh",
                            "name": "John Dough",
                            "email": "john@example.com",
                            "phone": "9123456789"
                        },
                        "description": "It's my first payment request",
                        "statement_descriptor_name": "joseph",
                        "statement_descriptor_suffix": "JS",
                        "metadata": {
                            "udf1": "some-value",
                            "udf2": "some-value"
                        },
                        "client_secret": "order_1234_secret_szzzzzzzzzzz",
                        "created": "2023-10-26T10:05:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "expires_on": "2023-10-26T10:20:00Z"
                    })
                )),
                ("03. Response for 3DS payment creation (requires payment method)" = (
                    value = json!({
                        "payment_id": "pay_3ds_xxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "requires_payment_method",
                        "amount": 6540,
                        "currency": "USD",
                        "authentication_type": "three_ds",
                        "client_secret": "pay_3ds_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2023-10-26T10:10:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "expires_on": "2023-10-26T10:25:00Z"
                    })
                )),
                ("04. Response for basic manual capture payment (requires payment method)" = (
                    value = json!({
                        "payment_id": "pay_manualcap_xxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "requires_payment_method",
                        "amount": 6540,
                        "currency": "USD",
                        "capture_method": "manual",
                        "client_secret": "pay_manualcap_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2023-10-26T10:15:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "expires_on": "2023-10-26T10:30:00Z"
                    })
                )),
                ("05. Response for successful setup mandate payment" = (
                    value = json!({
                        "payment_id": "pay_mandatesetup_xxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "succeeded",
                        "amount": 0,
                        "currency": "USD",
                        "amount_capturable": 0,
                        "amount_received": null,
                        "connector": "checkout",
                        "customer_id": "StripeCustomer123",
                        "mandate_id": "man_xxxxxxxxxxxx",
                        "mandate_data": {
                            "customer_acceptance": {
                                "acceptance_type": "online",
                                "accepted_at": "2026-12-01T10:00:00.000Z",
                                "online": { "ip_address": "192.0.2.1", "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36" }
                            },
                            "mandate_type": { "single_use": { "amount": 6540, "currency": "USD" } }
                        },
                        "setup_future_usage": "off_session",
                        "payment_method": "card",
                        "payment_method_type": "credit",
                        "payment_method_id": "pm_xxxxxxxxxxxx",
                        "payment_method_data": {
                            "card": { "last4": "4242", "card_exp_month": "10", "card_exp_year": "2030", "card_holder_name": "joseph Doe" }
                        },
                        "authentication_type": "no_three_ds",
                        "client_secret": "pay_mandatesetup_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2026-12-01T10:20:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "merchant_connector_id": "mca_mcaconnectorxxxx",
                        "connector_transaction_id": "txn_connectortransidxxxx"
                    })
                )),
                ("06. Response for a successful recurring payment with a mandate" = (
                    value = json!({
                        "payment_id": "pay_recurring_xxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "succeeded",
                        "amount": 6540,
                        "currency": "USD",
                        "amount_capturable": 0,
                        "amount_received": 6540,
                        "connector": "checkout",
                        "customer_id": "StripeCustomer123",
                        "mandate_id": "{{mandate_id}}",
                        "off_session": true,
                        "payment_method": "card",
                        "payment_method_type": "credit",
                        "authentication_type": "no_three_ds",
                        "client_secret": "pay_recurring_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2026-12-01T10:22:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "merchant_connector_id": "mca_mcaconnectorxxxx",
                        "connector_transaction_id": "txn_connectortransidxxxx"
                    })
                )),
                ("07. Response for successful payment with card saved" = (
                    value = json!({
                        "payment_id": "pay_savecard_xxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "succeeded",
                        "amount": 6540,
                        "currency": "USD",
                        "amount_capturable": 0,
                        "amount_received": 6540,
                        "connector": "checkout",
                        "customer_id": "StripeCustomer123",
                        "setup_future_usage": "off_session",
                        "payment_method": "card",
                        "payment_method_type": "credit",
                        "payment_method_id": "pm_xxxxxxxxxxxx",
                        "payment_method_data": {
                            "card": { "last4": "4242", "card_exp_month": "10", "card_exp_year": "2030", "card_holder_name": "joseph Doe" }
                        },
                        "authentication_type": "no_three_ds",
                        "client_secret": "pay_savecard_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2026-12-01T10:25:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "merchant_connector_id": "mca_mcaconnectorxxxx",
                        "connector_transaction_id": "txn_connectortransidxxxx",
                        "payment_token": null
                    })
                )),
                ("08. Use client_secret to list saved cards and payment_id to confirm" = (
                    value = json!({
                        "payment_id": "pay_token_xxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "requires_payment_method",
                        "amount": 10000,
                        "currency": "USD",
                        "customer_id": "cus_123",
                        "client_secret": "pay_token_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2023-10-26T10:27:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1
                    })
                )),
                ("09. Response for payment with billing details (requires payment method)" = (
                    value = json!({
                        "payment_id": "pay_manualbill_xxxxxxxxxxxx",
                        "merchant_id": "merchant_myyyyyyyyyyyy",
                        "status": "requires_payment_method",
                        "amount": 6540,
                        "currency": "USD",
                        "customer_id": "cus_abcdefgh",
                        "customer": {
                            "id": "cus_abcdefgh",
                            "name": "John Dough",
                            "email": "john@example.com",
                            "phone": "9123456789"
                        },
                        "billing": {
                            "address": {
                                "line1": "1467", "line2": "Harrison Street", "city": "San Francisco",
                                "state": "California", "zip": "94122", "country": "US",
                                "first_name": "joseph", "last_name": "Doe"
                            },
                            "phone": { "number": "9123456789", "country_code": "+1" }
                        },
                        "client_secret": "pay_manualbill_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                        "created": "2023-10-26T10:30:00Z",
                        "profile_id": "pro_pzzzzzzzzzzz",
                        "attempt_count": 1,
                        "expires_on": "2023-10-26T10:45:00Z"
                    })
                )),

                ("10. Response for the CIT call for Stripe Split Payments" = (
                  value = json!({
                      "payment_id": "pay_manualbill_xxxxxxxxxxxx",
                      "merchant_id": "merchant_myyyyyyyyyyyy",
                      "status": "succeeded",
                      "amount": 200,
                      "currency": "USD",
                      "customer_id": "cus_abcdefgh",
                      "payment_method_id": "pm_123456789",
                      "connector_mandate_id": "pm_abcdefgh",
                      "customer": {
                          "id": "cus_abcdefgh",
                          "name": "John Dough",
                          "email": "john@example.com",
                          "phone": "9123456789"
                      },
                      "billing": {
                          "address": {
                              "line1": "1467", "line2": "Harrison Street", "city": "San Francisco",
                              "state": "California", "zip": "94122", "country": "US",
                              "first_name": "joseph", "last_name": "Doe"
                          },
                          "phone": { "number": "9123456789", "country_code": "+1" }
                      },
                      "client_secret": "pay_manualbill_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                      "created": "2023-10-26T10:30:00Z",
                      "profile_id": "pro_pzzzzzzzzzzz",
                      "attempt_count": 1,
                      "expires_on": "2023-10-26T10:45:00Z"
                  })
              )),

              ("11. Response for the MIT call for Stripe Split Payments" = (
                value = json!({
                    "payment_id": "pay_manualbill_xxxxxxxxxxxx",
                    "merchant_id": "merchant_myyyyyyyyyyyy",
                    "status": "succeeded",
                    "amount": 200,
                    "currency": "USD",
                    "customer_id": "cus_abcdefgh",
                    "payment_method_id": "pm_123456789",
                    "connector_mandate_id": "pm_abcdefgh",
                    "customer": {
                        "id": "cus_abcdefgh",
                        "name": "John Dough",
                        "email": "john@example.com",
                        "phone": "9123456789"
                    },
                    "billing": {
                        "address": {
                            "line1": "1467", "line2": "Harrison Street", "city": "San Francisco",
                            "state": "California", "zip": "94122", "country": "US",
                            "first_name": "joseph", "last_name": "Doe"
                        },
                        "phone": { "number": "9123456789", "country_code": "+1" }
                    },
                    "client_secret": "pay_manualbill_xxxxxxxxxxxx_secret_szzzzzzzzzzz",
                    "created": "2023-10-26T10:30:00Z",
                    "profile_id": "pro_pzzzzzzzzzzz",
                    "attempt_count": 1,
                    "expires_on": "2023-10-26T10:45:00Z"
                })
            )),
            ("12. Server integration response" = (
                value = json!({
                    "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                    "merchant_id": "merchant_1668273825",
                    "status": "requires_payment_method",
                    "amount": 6540,
                    "currency": "USD",
                    "customer_id": "cus_abcdefgh",
                    "client_secret": "pay_mbabizu24mvu3mela5njyhpit4_secret_el9ksDkiB8hi6j9N78yo",
                    "sdk_authorization": "cHJvZmlsZV9pZD1wcm9mXzEyMyxwdWJsaXNoYWJsZV9rZXk9cGtfbGl2ZV8xMjM=",
                    "profile_id": "pro_abcdefghijklmnop",
                    "attempt_count": 1,
                    "payment_method_list": {
                        "payment_methods_enabled": [
                            {
                                "payment_method": "card",
                                "payment_method_type": "credit",
                                "card_networks": ["Visa", "Mastercard"],
                                "customer_acceptance_support": "supported"
                            }
                        ],
                        "customer_payment_methods": [],
                        "sdk_next_action": { "next_action": "confirm" },
                        "intent_data": {
                            "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                            "status": "requires_payment_method",
                            "amount": 6540,
                            "currency": "USD",
                            "customer_id": "cus_abcdefgh",
                            "profile_id": "pro_abcdefghijklmnop",
                            "attempt_count": 1
                        }
                    },
                    "session_tokens": {
                        "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                        "client_secret": "pay_mbabizu24mvu3mela5njyhpit4_secret_el9ksDkiB8hi6j9N78yo",
                        "session_token": [],
                        "vault_details": {
                            "vault_type": "hyperswitch",
                            "vault_data": {
                                "sdk_authorization": "cHJvZmlsZV9pZD1wcm9mXzEyMyxwdWJsaXNoYWJsZV9rZXk9cGtfbGl2ZV8xMjM="
                            }
                        }
                    }
                })
            )),
            ("13. Server integration, one section failed" = (
                value = json!({
                    "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                    "merchant_id": "merchant_1668273825",
                    "status": "requires_payment_method",
                    "amount": 6540,
                    "currency": "USD",
                    "client_secret": "pay_mbabizu24mvu3mela5njyhpit4_secret_el9ksDkiB8hi6j9N78yo",
                    "profile_id": "pro_abcdefghijklmnop",
                    "attempt_count": 1,
                    "payment_method_list": {
                        "payment_methods_enabled": [],
                        "customer_payment_methods": [],
                        "sdk_next_action": { "next_action": "confirm" },
                        "intent_data": {
                            "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                            "status": "requires_payment_method",
                            "amount": 6540,
                            "currency": "USD",
                            "attempt_count": 1
                        }
                    },
                    "session_tokens": {
                        "error": {
                            "type": "api",
                            "message": "Something went wrong",
                            "code": "HE_00"
                        }
                    }
                })
            ))
            )
        ),
        (status = 400, description = "Missing Mandatory fields", body = GenericErrorResponseOpenApi,
            example = json!({
                "error": {
                    "type": "invalid_request",
                    "message": "Missing required param: amount",
                    "code": "IR_04"
                }
            })
        ),
    ),
    params(
        ("X-Integration-Type" = Option<String>, Header, description = "Selects the response shape. `server` returns the payment together with \
            `payment_method_list` and `session_tokens`, so a server-to-server integration can render \
            its checkout from one call; it is honoured only with merchant API key authentication. \
            `client`, or no header, returns the payment response unchanged.", example = "server"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
        Required when authenticating with a platform merchant's API key. \
        Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    tag = "Payments",
    operation_id = "Create a Payment",
    security(("api_key" = [])),
)]
pub fn payments_create() {}

/// Payments - Retrieve
///
/// Retrieves a payment by its ID. Use it to check the payment's status and any `next_action` the customer still has to complete.
/// For example, `GET /payments/order_1234` retrieves a payment created with `"payment_id": "order_1234"`. Setting only `merchant_order_reference_id` does not make the payment retrievable by that reference.
///
/// For a card saved for off-session use, look for `payment_method_id` and pass it in `recurring_details.data` on the later charge.
/// The response may omit `mandate_id` and `network_transaction_id`.
#[utoipa::path(
    get,
    path = "/payments/{payment_id}",
    params(
        ("payment_id" = String, Path, description = "The `payment_id` returned by Payments - Create, including any ID you supplied in that field.", example = "order_1234"),
        ("force_sync" = Option<bool>, Query, description = "If `true`, Hyperswitch gets the latest status from the processor before it responds."),
        ("client_secret" = Option<String>, Query, description = "A token that expires after 15 minutes, used from the client to authenticate and create sessions from the SDK."),
        ("expand_attempts" = Option<bool>, Query, description = "If `true`, the response lists every attempt for this payment in `attempts`."),
        ("expand_captures" = Option<bool>, Query, description = "If `true`, the response lists the captures for the latest attempt in `captures`."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Gets the payment with its final status.", body = PaymentsResponse),
        (status = 404, description = "Payment does not exist in our records", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Retrieve a Payment",
    security(("api_key" = []), ("publishable_key" = []))
)]
pub fn payments_retrieve() {}

/// Payments - Update
///
/// Updates the properties of a payment after it's created. This may include attaching a payment method, a customer object or metadata fields.
///
/// You can update a payment only while its status is `requires_payment_method`, `requires_confirmation` or `requires_customer_action`.
#[utoipa::path(
    post,
    path = "/payments/{payment_id}",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        ("X-Integration-Type" = Option<String>, Header, description = "Selects the response shape. `server` returns the payment together with \
            `payment_method_list` and `session_tokens`, so a server-to-server integration can render \
            its checkout from one call; it is honoured only with merchant API key authentication. \
            `client`, or no header, returns the payment response unchanged.", example = "server"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
        Required when authenticating with a platform merchant's API key. \
        Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
   request_body(
     content = PaymentsUpdateRequest,
     examples(
      (
        "Update the payment amount" = (
          value = json!({
              "amount": 7654,
            }
          )
        )
      ),
      (
        "Update the shipping address" = (
          value = json!(
            {
              "shipping": {
                "address": {
                    "line1": "1467",
                    "line2": "Harrison Street",
                    "line3": "Harrison Street",
                    "city": "San Francisco",
                    "state": "California",
                    "zip": "94122",
                    "country": "US",
                    "first_name": "joseph",
                    "last_name": "Doe"
                },
                "phone": {
                    "number": "9123456789",
                    "country_code": "+91"
                }
              },
            }
          )
        )
      )
     )
    ),
    responses(
        (status = 200, description = "Payment updated.", body = PaymentsCreateResponseOpenApi,
            examples(
                ("Server integration response" = (
                    value = json!({
                        "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                        "merchant_id": "merchant_1668273825",
                        "status": "requires_payment_method",
                        "amount": 6540,
                        "currency": "USD",
                        "customer_id": "cus_abcdefgh",
                        "client_secret": "pay_mbabizu24mvu3mela5njyhpit4_secret_el9ksDkiB8hi6j9N78yo",
                        "sdk_authorization": "cHJvZmlsZV9pZD1wcm9mXzEyMyxwdWJsaXNoYWJsZV9rZXk9cGtfbGl2ZV8xMjM=",
                        "profile_id": "pro_abcdefghijklmnop",
                        "attempt_count": 1,
                        "payment_method_list": {
                            "payment_methods_enabled": [
                                {
                                    "payment_method": "card",
                                    "payment_method_type": "credit",
                                    "card_networks": ["Visa", "Mastercard"],
                                    "customer_acceptance_support": "supported"
                                }
                            ],
                            "customer_payment_methods": [],
                            "sdk_next_action": { "next_action": "confirm" },
                            "intent_data": {
                                "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                                "status": "requires_payment_method",
                                "amount": 6540,
                                "currency": "USD",
                                "customer_id": "cus_abcdefgh",
                                "profile_id": "pro_abcdefghijklmnop",
                                "attempt_count": 1
                            }
                        },
                        "session_tokens": {
                            "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                            "client_secret": "pay_mbabizu24mvu3mela5njyhpit4_secret_el9ksDkiB8hi6j9N78yo",
                            "session_token": [],
                            "vault_details": {
                                "vault_type": "hyperswitch",
                                "vault_data": {
                                    "sdk_authorization": "cHJvZmlsZV9pZD1wcm9mXzEyMyxwdWJsaXNoYWJsZV9rZXk9cGtfbGl2ZV8xMjM="
                                }
                            }
                        }
                    })
                )),
                ("Server integration, one section failed" = (
                    value = json!({
                        "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                        "merchant_id": "merchant_1668273825",
                        "status": "requires_payment_method",
                        "amount": 6540,
                        "currency": "USD",
                        "client_secret": "pay_mbabizu24mvu3mela5njyhpit4_secret_el9ksDkiB8hi6j9N78yo",
                        "profile_id": "pro_abcdefghijklmnop",
                        "attempt_count": 1,
                        "payment_method_list": {
                            "payment_methods_enabled": [],
                            "customer_payment_methods": [],
                            "sdk_next_action": { "next_action": "confirm" },
                            "intent_data": {
                                "payment_id": "pay_mbabizu24mvu3mela5njyhpit4",
                                "status": "requires_payment_method",
                                "amount": 6540,
                                "currency": "USD",
                                "attempt_count": 1
                            }
                        },
                        "session_tokens": {
                            "error": {
                                "type": "api",
                                "message": "Something went wrong",
                                "code": "HE_00"
                            }
                        }
                    })
                ))
            )
        ),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Update a Payment",
    security(("api_key" = []), ("publishable_key" = []))
)]
pub fn payments_update() {}

/// Payments - Confirm
///
/// Confirms a payment that was created with `confirm: false`, and sends it to the processor for authorization.
///
/// With card details, send `payment_method_type` as `credit` or `debit`. Without it, the payment can succeed but a refund or a later off-session charge can fail.
///
/// To save a card, send `customer_acceptance` and `setup_future_usage` here if you didn't send them when you created the payment. Use `off_session` for later merchant-initiated charges or `on_session` for checkout with the customer present.
///
/// For a zero-amount setup, send `"payment_type": "setup_mandate"` again at confirmation. On Checkout.com and Stripe, a successful card setup does not charge the customer.
///
/// To pay with a saved card, list cards with `GET /customers/payment_methods?client_secret={client_secret}` using the payment's `client_secret` and your publishable key in `api-key`.
/// Confirm the same payment with your secret key in `api-key` and the selected `customer_payment_methods[].payment_token`.
/// Set `payment_method_type` to the saved card's type (`credit` or `debit`). If `requires_cvv` is true, include `payment_method_data.card_token.card_cvc`.
///
/// The payment's status after confirmation:
/// - `succeeded`: the automatic payment or the setup succeeded.
/// - `requires_capture`: authorization succeeded and `capture_method` is `manual` or `manual_multiple`.
/// - `requires_customer_action`: the customer must complete a step, such as 3DS. See `next_action`.
/// - `failed`: authorization failed.
///
/// With a profile-level API key, you can confirm only payments in that profile.
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/confirm",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    request_body(
     content = PaymentsConfirmRequest,
     examples(
      (
        "Confirm a payment with payment method data" = (
          value = json!({
              "payment_method": "card",
              "payment_method_type": "credit",
              "payment_method_data": {
                "card": {
                  "card_number": "4242424242424242",
                  "card_exp_month": "10",
                  "card_exp_year": "2030",
                  "card_holder_name": "joseph Doe",
                  "card_cvc": "123"
                }
              },
              "customer_acceptance": {
                "acceptance_type": "online",
                "accepted_at": "2026-12-01T10:00:00.000Z",
                "online": {
                  "ip_address": "192.0.2.1",
                  "user_agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
                }
              }
            }
          )
        )
      ),
      (
        "Confirm with a saved credit card after listing cards for this payment" = (
          value = json!({
              "payment_method": "card",
              "payment_method_type": "credit",
              "payment_token": "{{payment_token}}",
              "payment_method_data": { "card_token": { "card_cvc": "123" } }
          })
        )
      )
     )
    ),
    responses(
        (status = 200, description = "Payment confirmed.", body = PaymentsCreateResponseOpenApi),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Confirm a Payment",
    security(("api_key" = []), ("publishable_key" = []))
)]
pub fn payments_confirm() {}

/// Payments - Capture
///
/// Captures authorized funds. For more than one capture, create the payment with `"capture_method": "manual_multiple"`.
///
/// With `manual`, capture once in `requires_capture` status. Send `amount_to_capture` to capture part of the authorization. The remaining amount can no longer be captured.
///
/// With `manual_multiple`, send `amount_to_capture` in every request, up to the current `amount_capturable`. For example, on Checkout.com, capturing `2500` of `10000` leaves `7500` available. The status is `partially_captured_and_capturable` and you can capture again.
///
/// After a successful full capture, the payment's status is usually `succeeded`. Capturing a payment that can't be captured, such as one that is already fully captured, returns an error.
///
/// When authentication restricts access to a profile, the payment must belong to that profile. This profile check happens before a capture record is created, including for multiple captures. Payments outside the authenticated merchant or profile scope are treated as not found and return `404`.
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/capture",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    request_body (
        content = PaymentsCaptureRequest,
        examples(
            (
                "Capture the full amount with manual" = (
                    value = json!({})
                )
            ),
            (
                "Capture part of the amount once with manual" = (
                    value = json!({"amount_to_capture": 654})
                )
            ),
            (
                "Capture part of the amount with manual_multiple" = (
                    value = json!({"amount_to_capture": 2500})
                )
            ),
        )
    ),
    responses(
        (status = 200, description = "Payment captured.", body = PaymentsResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi),
        (status = 404, description = "Payment does not exist in our records", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Capture a Payment",
    security(("api_key" = []))
)]
pub fn payments_capture() {}

#[cfg(feature = "v1")]
/// Payments - Session token
///
/// Creates a session object or a session token for wallets like Apple Pay, Google Pay, etc. These tokens are used by Hyperswitch's SDK to initiate these wallets' SDK.
#[utoipa::path(
  post,
  path = "/payments/session_tokens",
  request_body=PaymentsSessionRequest,
  responses(
      (status = 200, description = "Payment session object created or session token was retrieved from wallets", body = PaymentsSessionResponse),
      (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
  ),
  tag = "Payments",
  operation_id = "Create Session tokens for a Payment",
  security(("publishable_key" = []))
)]
pub fn payments_connector_session() {}

#[cfg(feature = "v2")]
/// Payments - Session token
///
/// Creates a session object or a session token for wallets like Apple Pay, Google Pay, etc. These tokens are used by Hyperswitch's SDK to initiate these wallets' SDK.
#[utoipa::path(
    post,
    path = "/v2/payments/{payment_id}/create-external-sdk-tokens",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment.")
    ),
    request_body=PaymentsSessionRequest,
    responses(
        (status = 200, description = "Payment session object created or session token was retrieved from wallets", body = PaymentsSessionResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Create V2 Session tokens for a Payment",
    security(("publishable_key__client_secret" = []))
)]
pub fn payments_connector_session() {}

/// Payments - Cancel
///
/// Cancels an unconfirmed payment or requests a void of an outstanding authorization. Send an empty JSON object (`{}`) if you have no cancellation reason.
///
/// With `manual_multiple`, cancel while the payment is `partially_captured_and_capturable` to release the remaining authorization. The captured amount stays captured. A pending release can return `processing`. Check the final status before acting.
///
/// Do not cancel a `manual` payment that is already `partially_captured`. Cancellation can change the status to `cancelled` without reversing the captured amount. The Refunds API rejects payments in `cancelled` status.
///
/// With a profile-level API key, you can cancel only payments in that profile. Other payments return `404`.
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/cancel",
    request_body (
        content = PaymentsCancelRequest,
        examples(
            (
                "Cancel a payment" = (
                    value = json!({})
                )
            ),
            (
                "Cancel a payment with a reason" = (
                    value = json!({"cancellation_reason": "requested_by_customer"})
                )
            ),
        )
    ),
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Payment cancelled.", body = PaymentsResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi),
        (status = 404, description = "Payment does not exist in our records", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Cancel a Payment",
    security(("api_key" = []))
)]
pub fn payments_cancel() {}

/// Payments - Cancel Post Capture
///
/// A Payment could can be cancelled when it is in one of these statuses: `succeeded`, `partially_captured`, `partially_captured_and_capturable`.
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/cancel_post_capture",
    request_body (
        content = PaymentsCancelPostCaptureRequest,
        examples(
            (
                "Cancel the payment post capture with minimal fields" = (
                    value = json!({})
                )
            ),
            (
                "Cancel the payment post capture with cancellation reason" = (
                    value = json!({"cancellation_reason": "requested_by_customer"})
                )
            ),
        )
    ),
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Payment canceled post capture", body = PaymentsResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Cancel a Payment Post Capture",
    security(("api_key" = []))
)]
pub fn payments_cancel_post_capture() {}

/// Payments - Cancel Post Capture Retrieve
///
/// Retrieves a canceled Payment post capture
#[utoipa::path(
    get,
    path = "/payments/{payment_id}/cancel_post_capture",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Payment canceled post capture", body = PaymentsResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Cancel a Payment Post Capture Retrieve",
    security(("api_key" = []))
)]
pub fn payments_cancel_post_capture_retrieve() {}

/// Payments - List
///
/// To list the *payments*
#[cfg(feature = "v1")]
#[utoipa::path(
    get,
    path = "/payments/list",
    params(
        ("customer_id" = Option<String>, Query, description = "The identifier for the customer"),
        ("starting_after" = Option<String>, Query, description = "A cursor for use in pagination, fetch the next list after some object"),
        ("ending_before" = Option<String>, Query, description = "A cursor for use in pagination, fetch the previous list before some object"),
        ("limit" = Option<i64>, Query, description = "Limit on the number of objects to return"),
        ("created" = Option<PrimitiveDateTime>, Query, description = "The time at which payment is created"),
        ("created_lt" = Option<PrimitiveDateTime>, Query, description = "Time less than the payment created time"),
        ("created_gt" = Option<PrimitiveDateTime>, Query, description = "Time greater than the payment created time"),
        ("created_lte" = Option<PrimitiveDateTime>, Query, description = "Time less than or equals to the payment created time"),
        ("created_gte" = Option<PrimitiveDateTime>, Query, description = "Time greater than or equals to the payment created time"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Successfully retrieved a payment list", body = Vec<PaymentListResponse>),
        (status = 404, description = "No payments found")
    ),
    tag = "Payments",
    operation_id = "List all Payments",
    security(("api_key" = []))
)]
pub fn payments_list() {}

/// Profile level Payments - List
///
/// To list the payments
#[utoipa::path(
  get,
  path = "/payments/list",
  params(
      ("customer_id" = String, Query, description = "The identifier for the customer"),
      ("starting_after" = String, Query, description = "A cursor for use in pagination, fetch the next list after some object"),
      ("ending_before" = String, Query, description = "A cursor for use in pagination, fetch the previous list before some object"),
      ("limit" = i64, Query, description = "Limit on the number of objects to return"),
      ("created" = PrimitiveDateTime, Query, description = "The time at which payment is created"),
      ("created_lt" = PrimitiveDateTime, Query, description = "Time less than the payment created time"),
      ("created_gt" = PrimitiveDateTime, Query, description = "Time greater than the payment created time"),
      ("created_lte" = PrimitiveDateTime, Query, description = "Time less than or equals to the payment created time"),
      ("created_gte" = PrimitiveDateTime, Query, description = "Time greater than or equals to the payment created time")
  ),
  responses(
      (status = 200, description = "Received payment list"),
      (status = 404, description = "No payments found")
  ),
  tag = "Payments",
  operation_id = "List all Payments for the Profile",
  security(("api_key" = []))
)]
pub async fn profile_payments_list() {}

/// Payments - Incremental Authorization
///
/// Increases the authorized amount of a payment in `requires_capture` status, for example when the final amount turns out higher than the amount first authorized.
///
/// Send the new total amount, which must be more than the amount already authorized. The payment must allow incremental authorization: request it with `request_incremental_authorization` when you create the payment.
#[utoipa::path(
  post,
  path = "/payments/{payment_id}/incremental_authorization",
  request_body(
    content = PaymentsIncrementalAuthorizationRequest,
    examples(
      (
        "Increase the authorized amount" = (
          value = json!({"amount": 8000, "reason": "Customer added items to the order"})
        )
      )
    )
  ),
  params(
      ("payment_id" = String, Path, description = "The ID of the payment."),
      (
          "X-Connected-Merchant-Id" = Option<String>, Header,
          description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
          example = "merchant_abc"
      )
  ),
  responses(
      (status = 200, description = "Payment authorized amount incremented.", body = PaymentsResponse),
      (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
  ),
  tag = "Payments",
  operation_id = "Increment authorized amount for a Payment",
  security(("api_key" = []))
)]
pub fn payments_incremental_authorization() {}

/// Payments - Extended Authorization
///
/// Extends how long the authorization on a payment stays valid, so you can capture it later.
///
/// The payment must be in `requires_capture` or `partially_authorized_and_requires_capture` status.
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/extend_authorization",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Extended authorization for the payment.", body = PaymentsResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Extend authorization period for a Payment",
    security(("api_key" = []))
)]
pub fn payments_extend_authorization() {}

/// Payments - External 3DS Authentication
///
/// Runs 3DS authentication for a payment through an external 3DS server. The response says whether the customer must complete a challenge and, if so, where to send it (`acs_url` and `challenge_request`).
///
/// Call it from the client with a publishable key.
#[utoipa::path(
  post,
  path = "/payments/{payment_id}/3ds/authentication",
  request_body=PaymentsExternalAuthenticationRequest,
  params(
      ("payment_id" = String, Path, description = "The ID of the payment.")
  ),
  responses(
      (status = 200, description = "Authentication created.", body = PaymentsExternalAuthenticationResponse),
      (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
  ),
  tag = "Payments",
  operation_id = "Initiate external authentication for a Payment",
  security(("publishable_key" = []))
)]
pub fn payments_external_authentication() {}

/// Payments - Complete Authorize
///
/// Completes the authorization of a payment that was waiting on the customer, for example after the 3DS method step. Send `threeds_method_comp_ind` to say whether the 3DS method step completed.
///
/// Call it from the client with a publishable key and the payment's `client_secret`. You can't complete a payment whose status is `succeeded`, `failed` or `review`.
#[utoipa::path(
  post,
  path = "/payments/{payment_id}/complete_authorize",
  request_body=PaymentsCompleteAuthorizeRequest,
  params(
    ("payment_id" = String, Path, description = "The ID of the payment.")
  ),
 responses(
      (status = 200, description = "Payments complete authorize succeeded.", body = PaymentsResponse),
      (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
  ),
  tag = "Payments",
  operation_id = "Complete Authorize a Payment",
  security(("publishable_key" = []))
)]
pub fn payments_complete_authorize() {}

/// Dynamic Tax Calculation
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/calculate_tax",
    request_body=PaymentsDynamicTaxCalculationRequest,
    responses(
        (status = 200, description = "Tax Calculation is done", body = PaymentsDynamicTaxCalculationResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Create Tax Calculation for a Payment",
    security(("publishable_key" = []))
)]

pub fn payments_dynamic_tax_calculation() {}

/// Payments - Post Session Tokens
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/post_session_tokens",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment.")
    ),
    request_body=PaymentsPostSessionTokensRequest,
    responses(
        (status = 200, description = "Post Session Token is done", body = PaymentsPostSessionTokensResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Create Post Session Tokens for a Payment",
    security(("publishable_key" = []))
)]

pub fn payments_post_session_tokens() {}

/// Payments - Update Metadata
///
/// Updates the metadata of a payment. The processor must support metadata updates. If it doesn't, the API returns a `400` error with code `CE_00` and the message "IR_20: Update metadata is not implemented for this connector".
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/update_metadata",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    request_body=PaymentsUpdateMetadataRequest,
    responses(
        (status = 200, description = "Metadata updated successfully", body = PaymentsUpdateMetadataResponse),
        (status = 400, description = "Missing mandatory fields", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Update Metadata for a Payment",
    security(("api_key" = []))
)]
pub fn payments_update_metadata() {}

/// Payments - Submit Eligibility Check Data
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/eligibility_check",
    params(
        ("payment_id" = String, Path, description = "The ID of the payment.")
    ),
    request_body=PaymentsEligibilityCheckRequest,
    responses(
        (status = 200, description = "Eligibility Check submit is successful", body = PaymentsEligibilityCheckResponse),
        (status = 400, description = "Bad Request", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Submit Eligibility Check data for a Payment",
    security(("publishable_key" = []))
)]
pub fn payments_submit_eligibility_check() {}

/// Payments - Submit Eligibility Data
///
/// Runs eligibility checks (blocklist, card testing guard) and calculates an external surcharge
/// in a single call. Intended to be called by the SDK before the final confirm step.
///
/// - If eligibility is denied the response will contain `sdk_next_action: deny` and no surcharge details.
/// - If the merchant has no surcharge connector configured, `surcharge_details` will be `null`.
/// - A connector calculation error leaves the payment payable amount unchanged. Its surcharge
///   details contain a zero surcharge and the connector message. The error code is included
///   only when the connector supplies one.
/// - If no calculation is attempted, `surcharge_details` is `null`.
#[utoipa::path(
    post,
    path = "/payments/{payment_id}/eligibility",
    params(
        ("payment_id" = String, Path, description = "The identifier for the payment")
    ),
    request_body = PaymentsEligibilityRequest,
    responses(
        (status = 200, description = "Eligibility and surcharge checks successful", body = PaymentsEligibilityResponse),
        (status = 400, description = "Bad Request", body = GenericErrorResponseOpenApi),
        (status = 404, description = "Payment not found", body = GenericErrorResponseOpenApi)
    ),
    tag = "Payments",
    operation_id = "Submit Eligibility data for a Payment",
    security(("publishable_key" = []))
)]
pub fn payments_submit_eligibility() {}

/// Payments - Create Intent
///
/// **Creates a payment intent object when amount_details are passed.**
///
/// You will require the 'API - Key' from the Hyperswitch dashboard to make the first call, and use the 'client secret' returned in this API along with your 'publishable key' to make subsequent API calls from your client.
#[utoipa::path(
  post,
  path = "/v2/payments/create-intent",
  request_body(
      content = PaymentsCreateIntentRequest,
      examples(
          (
              "Create a payment intent with minimal fields" = (
                  value = json!({"amount_details": {"order_amount": 6540, "currency": "USD"}})
              )
          ),
      ),
  ),
  responses(
      (status = 200, description = "Payment created", body = PaymentsIntentResponse),
      (status = 400, description = "Missing Mandatory fields", body = GenericErrorResponseOpenApi)
  ),
  tag = "Payments",
  operation_id = "Create a Payment Intent",
  security(("api_key" = [])),
)]
#[cfg(feature = "v2")]
pub fn payments_create_intent() {}

/// Payments - Get Intent
///
/// **Get a payment intent object when id is passed in path**
///
/// You will require the 'API - Key' from the Hyperswitch dashboard to make the call.
#[utoipa::path(
  get,
  path = "/v2/payments/{id}/get-intent",
  params (("id" = String, Path, description = "The unique identifier for the Payment Intent")),
  responses(
      (status = 200, description = "Payment Intent", body = PaymentsIntentResponse),
      (status = 404, description = "Payment Intent not found")
  ),
  tag = "Payments",
  operation_id = "Get the Payment Intent details",
  security(("api_key" = [])),
)]
#[cfg(feature = "v2")]
pub fn payments_get_intent() {}

/// Payments - Update Intent
///
/// **Update a payment intent object**
///
/// You will require the 'API - Key' from the Hyperswitch dashboard to make the call.
#[utoipa::path(
  put,
  path = "/v2/payments/{id}/update-intent",
  params (("id" = String, Path, description = "The unique identifier for the Payment Intent"),
      (
        "X-Profile-Id" = String, Header,
        description = "Profile ID associated to the payment intent",
        example = "pro_abcdefghijklmnop"
      ),
    ),
  request_body(
      content = PaymentsUpdateIntentRequest,
      examples(
          (
              "Update a payment intent with minimal fields" = (
                  value = json!({"amount_details": {"order_amount": 6540, "currency": "USD"}})
              )
          ),
      ),
  ),
  responses(
      (status = 200, description = "Payment Intent Updated", body = PaymentsIntentResponse),
      (status = 404, description = "Payment Intent Not Found")
  ),
  tag = "Payments",
  operation_id = "Update a Payment Intent",
  security(("api_key" = [])),
)]
#[cfg(feature = "v2")]
pub fn payments_update_intent() {}

/// Payments - Confirm Intent
///
/// **Confirms a payment intent object with the payment method data**
///
/// .
#[utoipa::path(
  post,
  path = "/v2/payments/{id}/confirm-intent",
  params (("id" = String, Path, description = "The unique identifier for the Payment Intent"),
      (
        "X-Profile-Id" = String, Header,
        description = "Profile ID associated to the payment intent",
        example = "pro_abcdefghijklmnop"
      )
    ),
  request_body(
      content = PaymentsConfirmIntentRequest,
      examples(
          (
              "Confirm the payment intent with card details" = (
                  value = json!({
                    "payment_method_type": "card",
                    "payment_method_subtype": "credit",
                    "payment_method_data": {
                      "card": {
                        "card_number": "4242424242424242",
                        "card_exp_month": "10",
                        "card_exp_year": "2030",
                        "card_holder_name": "joseph Doe",
                        "card_cvc": "123"
                      }
                    },
                  })
              )
          ),
      ),
  ),
  responses(
      (status = 200, description = "Payment created", body = PaymentsResponse),
      (status = 400, description = "Missing Mandatory fields", body = GenericErrorResponseOpenApi)
  ),
  tag = "Payments",
  operation_id = "Confirm Payment Intent",
  security(("publishable_key__client_secret" = [])),
)]
#[cfg(feature = "v2")]
pub fn payments_confirm_intent() {}

/// Payments - Get
///
/// Retrieves a Payment. This API can also be used to get the status of a previously initiated payment or next action for an ongoing payment
#[utoipa::path(
    get,
    path = "/v2/payments/{id}",
    params(
        ("id" = String, Path, description = "The global payment id"),
        ("force_sync" = ForceSync, Query, description = "A boolean to indicate whether to force sync the payment status. Value can be true or false")
    ),
    responses(
        (status = 200, description = "Gets the payment with final status", body = PaymentsResponse),
        (status = 404, description = "No payment found with the given id")
    ),
    tag = "Payments",
    operation_id = "Retrieve a Payment",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub fn payment_status() {}

/// Payments - Create and Confirm Intent
///
/// **Creates and confirms a payment intent object when the amount and payment method information are passed.**
///
/// You will require the 'API - Key' from the Hyperswitch dashboard to make the call.
#[utoipa::path(
  post,
  path = "/v2/payments",
  params (
      (
        "X-Profile-Id" = String, Header,
        description = "Profile ID associated to the payment intent",
        example = "pro_abcdefghijklmnop"
      )
    ),
  request_body(
      content = PaymentsRequest,
      examples(
          (
              "Create and confirm the payment intent with amount and card details" = (
                  value = json!({
                    "amount_details": {
                      "order_amount": 6540,
                      "currency": "USD"
                    },
                    "payment_method_type": "card",
                    "payment_method_subtype": "credit",
                    "payment_method_data": {
                      "card": {
                        "card_number": "4242424242424242",
                        "card_exp_month": "10",
                        "card_exp_year": "2030",
                        "card_holder_name": "joseph Doe",
                        "card_cvc": "123"
                      }
                    },
                  })
              )
          ),
      ),
  ),
  responses(
      (status = 200, description = "Payment created", body = PaymentsResponse),
      (status = 400, description = "Missing Mandatory fields", body = GenericErrorResponseOpenApi)
  ),
  tag = "Payments",
  operation_id = "Create and Confirm Payment Intent",
  security(("api_key" = [])),
)]
pub fn payments_create_and_confirm_intent() {}

#[derive(utoipa::ToSchema)]
#[schema(rename_all = "lowercase")]
pub(crate) enum ForceSync {
    /// Force sync with the connector / processor to update the status
    True,
    /// Do not force sync with the connector / processor. Get the status which is available in the database
    False,
}

/// Payments - Payment Methods List
///
/// List the payment methods eligible for a payment. This endpoint also returns the saved payment methods for the customer when the customer_id is passed when creating the payment
#[cfg(feature = "v2")]
#[utoipa::path(
    get,
    path = "/v2/payments/{id}/payment-methods",
    params(
        ("id" = String, Path, description = "The global payment id"),
        (
          "X-Profile-Id" = String, Header,
          description = "Profile ID associated to the payment intent",
          example = "pro_abcdefghijklmnop"
        ),
    ),
    responses(
        (status = 200, description = "Get the payment methods", body = PaymentMethodListResponseForPayments),
        (status = 404, description = "No payment found with the given id")
    ),
    tag = "Payments",
    operation_id = "Retrieve Payment methods for a Payment",
    security(("publishable_key__client_secret" = []))
)]
pub fn list_payment_methods() {}

/// Payments - List
///
/// List payments and their total count within the authenticated X-Profile-Id.
/// An optional profile_id query filter must match X-Profile-Id.
#[cfg(feature = "v2")]
#[utoipa::path(
    get,
    path = "/v2/payments/list",
    params(
        api_models::payments::PaymentListConstraints,
        ("X-Profile-Id" = String, Header, description = "Authenticated business profile used to scope payment rows and total_count."),
    ),
    responses(
        (status = 200, description = "Successfully retrieved a payment list", body = PaymentListResponse),
        (status = 400, description = "Query profile_id does not match X-Profile-Id"),
        (status = 404, description = "No payments found")
    ),
    tag = "Payments",
    operation_id = "List all Payments",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub fn payments_list() {}

/// Payments - Check Balance and Apply PM Data
///
/// Check the balance of the payment methods, apply the payment method data and recalculate remaining_amount and surcharge
#[cfg(feature = "v2")]
#[utoipa::path(
    post,
    path = "/v2/payments/{id}/eligibility/check-balance-and-apply-pm-data",
    params(
        ("id" = String, Path, description = "The global payment id"),
        (
          "X-Profile-Id" = String, Header,
          description = "Profile ID associated to the payment intent",
          example = "pro_abcdefghijklmnop"
        ),
    ),
    request_body(
      content = ApplyPaymentMethodDataRequest,
    ),
    responses(
        (status = 200, description = "Apply the Payment Method Data", body = CheckAndApplyPaymentMethodDataResponse),
    ),
    tag = "Payments",
    operation_id = "Apply Payment Method Data",
    security(("publishable_key__client_secret" = []))
)]
pub fn payments_apply_pm_data() {}
