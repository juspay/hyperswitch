import { getCustomExchange } from "./Modifiers";

// Elavon PG in this suite only has a verified hosted-page 3DS flow (see
// 3DSManualCapture above); no-3DS auto-capture mandate/MIT/save-card behavior
// hasn't been exercised live, so these are stubbed TRIGGER_SKIP rather than
// asserting an unverified response shape.
const unverifiedNo3DSFlow = {
  Configs: {
    TRIGGER_SKIP: true,
  },
};

const hostedPageCard = {
  card_number: "4546341111111119",
  card_exp_month: "12",
  card_exp_year: "30",
  card_holder_name: "Elavon PG Test",
  card_cvc: "123",
};

const billing = {
  address: {
    line1: "1467",
    city: "San Francisco",
    state: "CA",
    zip: "94122",
    country: "US",
    first_name: "Elavon",
    last_name: "Test",
  },
  email: "test@example.com",
};

export const connectorDetails = {
  card_pm: {
    PaymentIntent: getCustomExchange({
      Request: {
        amount: 1000,
        currency: "USD",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    }),
    "3DSManualCapture": getCustomExchange({
      Request: {
        amount: 1000,
        currency: "USD",
        payment_method: "card",
        payment_method_type: "credit",
        payment_method_data: {
          card: hostedPageCard,
        },
        billing,
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    }),
    SyncPayment: getCustomExchange({
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    }),
    Capture: getCustomExchange({
      Request: {
        amount_to_capture: 1000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          amount: 1000,
          amount_capturable: 0,
          amount_received: 1000,
        },
      },
    }),
    Refund: getCustomExchange({
      Request: {
        amount: 1000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    }),
    SyncRefund: getCustomExchange({
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    }),
    Void: getCustomExchange({
      Request: {
        cancellation_reason: "requested_by_customer",
      },
      Response: {
        status: 200,
        body: {
          status: "cancelled",
          capture_method: "manual",
        },
      },
    }),
    // PR #14898 (mandates, NTID MIT, pre-decrypted wallets for UCS) and
    // #15145 (create shopper and stored card through UCS) touch these flows.
    MandateSingleUseNo3DSAutoCapture: getCustomExchange(unverifiedNo3DSFlow),
    MandateMultiUseNo3DSAutoCapture: getCustomExchange(unverifiedNo3DSFlow),
    MITAutoCapture: getCustomExchange(unverifiedNo3DSFlow),
    ZeroAuthMandate: getCustomExchange(unverifiedNo3DSFlow),
    SaveCardUseNo3DSAutoCapture: getCustomExchange(unverifiedNo3DSFlow),
  },
};
