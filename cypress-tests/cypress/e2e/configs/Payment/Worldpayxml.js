import { customerAcceptance } from "./Commons";
import { getCustomExchange } from "./Modifiers";

const successfulNo3DSCardDetails = {
  card_number: "4444333322221111",
  card_exp_month: "01",
  card_exp_year: "27",
  card_holder_name: "Juspay Hyperswitch",
  card_cvc: "123",
};

const successful3DSTestCardDetails = {
  ...successfulNo3DSCardDetails,
  card_number: "4000000000001091",
  card_holder_name: "AUTHORIZED",
};

const aftCardDetails = {
  ...successfulNo3DSCardDetails,
  card_number: "5200000000001096",
};

const failedNo3DSCardDetails = {
  ...successfulNo3DSCardDetails,
  card_holder_name: "REFUSED33",
};

const aftIndividualSenderDetails = {
  type: "individual",
  first_name: "John",
  last_name: "Doe",
  date_of_birth: "1990-01-31",
  address: {
    line1: "1 Main Street",
    line2: "Flat 2",
    city: "London",
    state: "London",
    zip: "SW1A 1AA",
    country: "GB",
    first_name: "John",
    last_name: "Doe",
  },
  email: "john.doe@example.com",
  phone: {
    number: "7123456789",
    country_code: "+44",
  },
  reference_id: "sender_ref_001",
  source_of_funds: "debit",
};

const aftCorporateSenderDetails = {
  type: "corporate",
  company_name: "Acme Ltd",
  address: {
    line1: "10 Business Park",
    city: "London",
    state: "London",
    zip: "EC1A 1BB",
    country: "GB",
  },
  email: "treasury@acme.com",
  phone: {
    number: "2071234567",
    country_code: "+44",
  },
  reference_id: "corp_sender_001",
  source_of_funds: "deposit_account",
};

const aftPaymentDetails = {
  amount: 6000,
  currency: "USD",
  customer_acceptance: null,
  setup_future_usage: null,
  is_account_funded_transaction: true,
  recipient_details: {
    account: {
      type: "card",
      card_number: "4242424242424242",
    },
    address: {
      line1: "10 Downing Street",
      city: "London",
      state: "London",
      zip: "SW1A 2AA",
      country: "GB",
      first_name: "Jane",
      last_name: "Doe",
    },
  },
};

const aftSenderDetailsResponses = {
  Individual: {
    type: "individual",
    first_name: "John",
    last_name: "Doe",
    address: {
      city: "London",
      country: "GB",
      line1: "1 Main Street",
      line2: "Flat 2",
      line3: null,
      zip: "SW1A 1AA",
      state: "London",
      first_name: "John",
      last_name: "Doe",
      origin_zip: null,
    },
    phone: {
      number: "********89",
      country_code: "+44",
    },
    email: "jo******@example.com",
  },
  Corporate: {
    type: "corporate",
    company_name: "Acme Ltd",
    address: {
      city: "London",
      country: "GB",
      line1: "10 Business Park",
      line2: null,
      line3: null,
      zip: "EC1A 1BB",
      state: "London",
      first_name: null,
      last_name: null,
      origin_zip: null,
    },
    phone: {
      number: "********67",
      country_code: "+44",
    },
    email: "tr******@acme.com",
  },
};

const getAftRequest = (senderDetails, card) => ({
  ...aftPaymentDetails,
  ...(card
    ? {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card,
        },
      }
    : {}),
  sender_details: senderDetails,
  connector_metadata: {
    worldpayxml: {
      funding_transaction_type: "funds_transfer_me_to_me",
      payment_purpose: "family_support",
    },
  },
});

const getAftScenario = (request, senderType, status) => ({
  Configs: {
    CONNECTOR_CREDENTIAL: {
      value: "connector_2",
    },
  },
  Request: request,
  Response: {
    status: 200,
    body: {
      status,
      ...(status === "succeeded" ? { amount_received: 6000 } : {}),
      sender_details: aftSenderDetailsResponses[senderType],
    },
  },
});

const noCardHolderNameCardDetails = {
  card_number: successfulNo3DSCardDetails.card_number,
  card_exp_month: successfulNo3DSCardDetails.card_exp_month,
  card_exp_year: successfulNo3DSCardDetails.card_exp_year,
  card_cvc: successfulNo3DSCardDetails.card_cvc,
};

export const connectorDetails = {
  card_pm: {
    // Commons' ExternalSurchargeConfirm/ExternalSurchargeManualConfirm default to a
    // generic no-3DS success card (4111111111111111) that isn't this connector's own
    // designated no-3DS success card; use its own card instead. mergeConnectorDetails
    // only fills in a key when it's entirely absent from the connector's own card_pm,
    // so these must be complete objects, not partial overrides.
    ExternalSurchargeConfirm: {
      ExpectSurcharge: { surcharge_percentage: 3 },
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulNo3DSCardDetails },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ExternalSurchargeManualConfirm: {
      ExpectSurcharge: { surcharge_percentage: 3 },
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulNo3DSCardDetails },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    PaymentIntent: {
      Request: {
        currency: "USD",
        amount: 6000,
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    PaymentIntentWithShippingCost: {
      Request: {
        currency: "USD",
        amount: 6000,
        shipping_cost: 50,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          amount: 6000,
          shipping_cost: 50,
        },
      },
    },
    PaymentConfirmWithShippingCost: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    "3DSManualCapture": getCustomExchange({
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successful3DSTestCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    }),
    "3DSAutoCapture": {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: successful3DSTestCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    No3DSManualCapture: {
      Request: {
        description: "Test description",
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    No3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          amount_received: 6000,
        },
      },
    },
    AFTNo3DSIndividualAutoCapture: getAftScenario(
      getAftRequest(aftIndividualSenderDetails, aftCardDetails),
      "Individual",
      "succeeded"
    ),
    AFTNo3DSCorporateAutoCapture: getAftScenario(
      getAftRequest(aftCorporateSenderDetails, aftCardDetails),
      "Corporate",
      "succeeded"
    ),
    AFT3DSIndividualAutoCapture: getAftScenario(
      getAftRequest(aftIndividualSenderDetails, aftCardDetails),
      "Individual",
      "requires_customer_action"
    ),
    AFT3DSCorporateAutoCapture: getAftScenario(
      getAftRequest(aftCorporateSenderDetails, aftCardDetails),
      "Corporate",
      "requires_customer_action"
    ),
    AuthCodeNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method_data: {},
        },
      },
    },
    CardHolderNameFallbackToBilling: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: noCardHolderNameCardDetails,
        },
        billing: {
          address: {
            line1: "1467",
            line2: "Harrison Street",
            line3: "Harrison Street",
            city: "San Fransico",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "Sakil",
            last_name: "Mostak",
          },
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          amount_received: 6000,
        },
      },
    },
    // Negative counterpart to CardHolderNameFallbackToBilling: with no
    // card_holder_name AND no billing name to fall back to, the connector
    // errors instead of silently sending a nameless card. This is what
    // actually distinguishes "fallback to billing name worked" from "the
    // connector accepts a missing cardholder name anyway" in the success
    // case above, since that success alone can't tell the two apart.
    CardHolderNameMissingBoth: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: noCardHolderNameCardDetails,
        },
        billing: {
          address: {
            line1: "1467",
            line2: "Harrison Street",
            line3: "Harrison Street",
            city: "San Fransico",
            state: "California",
            zip: "94122",
            country: "US",
          },
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            message: "Missing required param: card_holder_name",
            code: "IR_04",
          },
        },
      },
    },
    Capture: {
      Request: {
        amount_to_capture: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
          amount: 6000,
          amount_received: null,
        },
      },
    },
    PartialCapture: {
      Request: {
        amount_to_capture: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
          amount: 6000,
          amount_received: null,
        },
      },
    },
    CaptureCapturedAmount: {
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            message:
              "This Payment could not be captured because it has a payment.status of succeeded. The expected state is requires_capture, partially_captured_and_capturable, processing",
            code: "IR_14",
          },
        },
      },
    },
    ConfirmSuccessfulPayment: {
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            message:
              "You cannot confirm this payment because it has status succeeded",
            code: "IR_16",
          },
        },
      },
    },
    Void: getCustomExchange({
      Response: {
        status: 200,
        body: {
          status: "cancelled",
        },
      },
      ResponseCustom: {
        body: {
          type: "invalid_request",
          message:
            "You cannot cancel this payment because it has status processing",
          code: "IR_16",
        },
      },
    }),
    RefundGreaterAmount: {
      Request: {
        amount: 6000000,
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            message: "The refund amount exceeds the amount captured",
            code: "IR_13",
          },
        },
      },
    },
    ZeroAuthMandate: {
      Request: {
        amount: 0,
      },
      Response: {
        status: 501,
        body: {
          error: {
            type: "invalid_request",
            message: "Setup Mandate flow for Worldpayxml is not implemented",
            code: "IR_00",
          },
        },
      },
    },
    ZeroAuthPaymentIntent: {
      Request: {
        amount: 0,
        setup_future_usage: "off_session",
        currency: "USD",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          setup_future_usage: "off_session",
        },
      },
    },
    ZeroAuthConfirmPayment: {
      Request: {
        amount: 0,
        payment_type: "setup_mandate",
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 501,
        body: {
          error: {
            type: "invalid_request",
            message: "Setup Mandate flow for Worldpayxml is not implemented",
            code: "IR_00",
          },
        },
      },
    },
    SaveCardUseNo3DSAutoCapture: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        setup_future_usage: "on_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardConfirmAutoCaptureOffSession: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    SaveCardUseNo3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        amount: 6000,
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        setup_future_usage: "on_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    VoidAfterConfirm: {
      Response: {
        status: 200,
        body: {
          status: "processing",
          amount: 6000,
        },
      },
    },
    manualPaymentPartialRefund: {
      Request: {
        amount: 6000,
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            message:
              "This Payment could not be refund because it has a status of processing. The expected state is succeeded, partially_captured",
            code: "IR_14",
          },
        },
      },
    },
    manualPaymentRefund: {
      Request: {
        amount: 6000,
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            message:
              "This Payment could not be refund because it has a status of processing. The expected state is succeeded, partially_captured",
            code: "IR_14",
          },
        },
      },
    },
    Refund: {
      Request: {
        amount: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    PartialRefund: {
      Request: {
        amount: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    SyncRefund: {
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    SaveCardUseNo3DSManualCaptureOffSession: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successful3DSTestCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    SaveCardConfirmManualCaptureOffSession: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    PaymentMethodIdMandateNo3DSAutoCapture: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    PaymentMethodIdMandateNo3DSManualCapture: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MITAutoCapture: getCustomExchange({
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: { amount: 6000 },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    }),
    MITAutoCaptureWithCustomerAcceptance: getCustomExchange({
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        amount: 6000,
        customer_acceptance: {
          acceptance_type: "offline",
          accepted_at: "1963-05-03T04:07:52.723Z",
          online: {
            ip_address: "127.0.0.1",
            user_agent: "amet irure esse",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    }),
    Response: {
      status: 200,
      body: {
        status: "processing",
      },
    },
    PaymentMethodIdMandate3DSAutoCapture: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successful3DSTestCardDetails,
        },
        mandate_data: null,
        authentication_type: "three_ds",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    PaymentMethodIdMandate3DSManualCapture: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successful3DSTestCardDetails,
        },
        mandate_data: null,
        authentication_type: "three_ds",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    SaveCardUseNo3DSAutoCaptureOffSession: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUse3DSAutoCaptureOffSession: {
      Configs: {
        TRIGGER_SKIP: true,
      },
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    No3DSFailPayment: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: failedNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "33",
          error_message: "CARD EXPIRED",
        },
      },
    },
    ConnectorIntentMetadata: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        connector_metadata: {
          worldpayxml: {
            funding_transaction_type: "funds_transfer_me_to_me",
            payment_purpose: "family_support",
          },
        },
      },
      // Non-AFT payment: funding_transaction_type and payment_purpose are optional at
      // the API level, but hyperswitch validates the connector_metadata schema (unknown
      // fields are rejected with IR_06) and echoes connector_metadata back on the
      // payment response. The payment itself proceeds as a standard card payment and
      // succeeds.
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          connector_metadata: {
            apple_pay: null,
            airwallex: null,
            noon: null,
            braintree: null,
            adyen: null,
            peachpayments: null,
            santander: null,
            paypal: null,
            worldpayxml: {
              funding_transaction_type: "funds_transfer_me_to_me",
              payment_purpose: "family_support",
            },
            worldpayraft: null,
            checkout: null,
            stripe: null,
            jpmorgan: null,
            rapyd: null,
          },
        },
      },
    },
    ConnectorIntentMetadataMissing: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        connector_metadata: null,
      },
      // Without the AFT flag, connector_metadata is optional: hyperswitch accepts
      // the payment and returns success even when it is absent.
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ConnectorIntentMetadataMissingFundingTransactionType: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        connector_metadata: {
          worldpayxml: {
            payment_purpose: "family_support",
          },
        },
      },
      // funding_transaction_type is only required for AFT payments: without the AFT
      // flag, partial connector_metadata is accepted and the payment succeeds.
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ConnectorIntentMetadataMissingPaymentPurpose: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        connector_metadata: {
          worldpayxml: {
            funding_transaction_type: "funds_transfer_me_to_me",
          },
        },
      },
      // payment_purpose is only required for AFT payments: without the AFT flag,
      // partial connector_metadata is accepted and the payment succeeds.
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ConnectorIntentMetadataUnknownField: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        connector_metadata: {
          worldpayxml: {
            funding_transaction_type: "funds_transfer_me_to_me",
            payment_purpose: "family_support",
            unknown_field: "x",
          },
        },
      },
      Response: {
        status: 400,
        body: {
          error: {
            error_type: "invalid_request",
            message:
              "Json deserialize error: unknown field `unknown_field`, expected `funding_transaction_type` or `payment_purpose`",
            code: "IR_06",
          },
        },
      },
    },
  },
};
