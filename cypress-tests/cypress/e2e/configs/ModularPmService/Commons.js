// Expected request/response pairs for the modular PM service specs, in the
// same shape the v1 payment connector configs use: each entry holds the
// `Request` to send and the `Response` ({ status, body }) to expect. Specs
// look an entry up and hand it to a command (`cy.pmCreateTest`), which does
// the assertions; the specs themselves assert nothing.
//
// Every card number below is unique across entries: creating the same card
// twice for the same customer resolves to the existing payment method (and
// does not echo billing back), so reusing a number would hide what an entry
// is meant to pin down.

const cardHolder = "Venkata Karthik";

const cardPm = (storageType, cardData, extra = {}) => ({
  payment_method_type: "card",
  payment_method_subtype: "credit",
  storage_type: storageType,
  payment_method_data: { card: cardData },
  ...extra,
});

const fullBilling = {
  address: {
    line1: "1467 Harrison Street",
    city: "San Francisco",
    state: "California",
    zip: "94122",
    country: "US",
    first_name: "Venkata",
    last_name: "Karthik",
  },
  email: "venkata.karthik@example.com",
};

// payment_method_subtype is not pinned: the service derives credit/debit from
// the card BIN, so it differs between test cards.
const created = (storageType, extraBody = {}, cardDetails) => ({
  status: 200,
  body: {
    payment_method_type: "card",
    storage_type: storageType,
    ...extraBody,
    // Card details as returned by the service (captured live on integ,
    // 2026-12-19); merged over any card keys the entry already pins.
    ...(cardDetails
      ? {
          payment_method_data: {
            card: { ...extraBody.payment_method_data?.card, ...cardDetails },
          },
        }
      : {}),
  },
});

// Error response the service is expected to return. Json deserialize errors
// carry a position suffix, so those messages are matched by substring
// (`defaultErrorHandler` does the same).
const failed = (status, code, message) => ({
  status,
  body: { error: { code, message } },
});

const deserializeError = (message) =>
  failed(400, "IR_06", `Json deserialize error: ${message}`);

// A card PM request with a field changed or removed; the number is Luhn-valid
// unless the entry is about the number itself.
const baseCard = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "01",
  card_exp_year: "2030",
  card_holder_name: cardHolder,
  card_cvc: "100",
  ...overrides,
});
const without = (obj, key) => {
  const copy = { ...obj };
  delete copy[key];
  return copy;
};

export const pmCreate = {
  PmCreateMastercardPersistent: {
    Request: cardPm(
      "persistent",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateMandateSource: {
    Request: cardPm("persistent", baseCard("4000000000000085")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "0085",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mandatePaymentMethodId" },
  },
};

const sessionBilling = {
  address: { first_name: "Venkata", last_name: "Karthik" },
  email: "example@example.com",
};

const sessionCreated = (storageType, keepAlive, extraBody = {}) => ({
  status: 200,
  body: {
    storage_type: storageType,
    keep_alive: keepAlive,
    billing: { address: sessionBilling.address, email: sessionBilling.email },
    ...extraBody,
  },
});

export const pmSession = {
  PmSessionPersistent: {
    Request: {
      billing: sessionBilling,
      storage_type: "persistent",
      keep_alive: true,
    },
    Response: sessionCreated("persistent", true),
  },
};

const confirmCard = (
  number,
  holder = cardHolder,
  cvc = "100",
  expMonth = "01"
) => ({
  payment_method_data: {
    card: {
      card_number: number,
      card_exp_month: expMonth,
      card_exp_year: "2030",
      card_holder_name: holder,
      card_cvc: cvc,
    },
  },
  payment_method_type: "card",
  payment_method_subtype: "credit",
});

const customerAcceptance = {
  acceptance_type: "offline",
  accepted_at: "1963-05-03T04:07:52.723Z",
  online: { ip_address: "in sit", user_agent: "amet irure esse" },
};

export const pmSessionConfirm = {
  // Pay-then-vault: the PM is created volatile at confirm whatever storage
  // the session asked for, so only the token is pinned here.
  PmSessionConfirmPayThenVaultWithAcceptance: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
};

const mitPayment = {
  amount: 200,
  currency: "USD",
  confirm: true,
  capture_method: "automatic",
  authentication_type: "no_three_ds",
  payment_method: "card",
};

// Payment that establishes a mandate on a saved payment method.
// The payment that establishes a mandate must carry a billing address
// (400 IR_04 "Missing required param: billing" without it).
// Some connectors require browser_info on the payment that sets up the mandate
// (400 IR_04 "Missing required param: browser_info" without it); v1's
// create-mandate-cit.json fixture carries the same block.
const browserInfo = {
  ip_address: "129.0.0.1",
  user_agent:
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
  accept_header:
    "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/apng,*/*;q=0.8",
  language: "en-US",
  color_depth: 32,
  screen_height: 1117,
  screen_width: 1728,
  time_zone: -330,
  java_enabled: true,
  java_script_enabled: true,
};

const citRequest = {
  ...mitPayment,
  billing: fullBilling,
  browser_info: browserInfo,
  setup_future_usage: "off_session",
  payment_method_data: { card_token: { card_cvc: "100" } },
  mandate_data: {
    customer_acceptance: {
      acceptance_type: "offline",
      accepted_at: "1963-05-03T04:07:52.723Z",
      online: { ip_address: "127.0.0.1", user_agent: "cypress-test" },
    },
    mandate_type: { single_use: { amount: 200, currency: "USD" } },
  },
};

// Zero-auth CIT: amount 0 with setup_future_usage and customer_acceptance. It
// carries billing and browser_info like any payment that sets up a mandate.
const zeroAuthCit = {
  ...mitPayment,
  amount: 0,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  setup_future_usage: "off_session",
  payment_method_data: { card_token: { card_cvc: "100" } },
  customer_acceptance: customerAcceptance,
};

// A MIT by pm id carries billing, browser_info and return_url too; without
// them the request is rejected for that instead of what an entry tests.
const mitByPmId = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  off_session: true,
};

// Fields every payment on a saved card needs besides the amount and currency.
const volatilePayment = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "100" } },
};

export const pmPayment = {
  // --- 0015: zero-auth CIT (amount 0) on a saved card, and its failures ---
  PmPaymentZeroAuthCit: {
    Request: zeroAuthCit,
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Zero-auth with the payment type the v1 collection sends for a mandate
  // setup, and through a payment method session token.
  PmPaymentZeroAuthSetupMandateType: {
    Request: { ...zeroAuthCit, payment_type: "setup_mandate" },
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthCitWithToken: {
    Request: zeroAuthCit,
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentZeroAuthNoBilling: {
    Request: without(zeroAuthCit, "billing"),
    Response: failed(400, "IR_04", "Missing required param: billing"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthNoBrowserInfo: {
    Request: without(zeroAuthCit, "browser_info"),
    Response: failed(400, "IR_04", "Missing required param: browser_info"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthInvalidCurrency: {
    Request: { ...zeroAuthCit, currency: "ZZZ" },
    Response: deserializeError("unknown variant `ZZZ`"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthAmountString: {
    Request: { ...zeroAuthCit, amount: "abc" },
    Response: deserializeError('invalid type: string "abc"'),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // A zero-auth CIT with a raw card and mandate_data. On Nuvei it succeeds and
  // returns a network transaction id but no mandate (the connector returns no
  // mandate id for an amount of 0), so the pm-id MIT cannot use a mandate.
  PmPaymentRawCardZeroAuth: {
    Request: {
      ...citRequest,
      amount: 0,
      payment_method_data: { card: baseCard("4000056655670101") },
      mandate_data: {
        ...citRequest.mandate_data,
        mandate_type: { multi_use: { amount: 8000, currency: "USD" } },
      },
    },
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { EXPECT_NTID: true, EXPECT_NO_MANDATE_ID: true },
  },
  // The network transaction id from that zero-auth CIT is enough for a MIT
  // that sends the card details with it.
  PmPaymentMitNtidAfterZeroAuth: {
    Request: {
      ...volatilePayment,
      amount: 1000,
      payment_method_data: undefined,
      off_session: true,
    },
    Response: { status: 200, body: { status: "succeeded", amount: 1000 } },
    Configs: { NTID_CARD: baseCard("4000056655670101") },
  },
  // --- 0015, 0017: MITs by pm id (recurring_details of type payment_method_id) ---
  PmPaymentMitByPmId1000: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: { status: 200, body: { status: "succeeded", amount: 1000 } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentMitByPmId2550: {
    Request: { ...mitByPmId, amount: 2550 },
    Response: { status: 200, body: { status: "succeeded", amount: 2550 } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentMitByPmIdManual: {
    Request: { ...mitByPmId, amount: 1000, capture_method: "manual" },
    Response: { status: 200, body: { status: "requires_capture" } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentCapture1000: {
    Request: { amount_to_capture: 1000 },
    Response: { status: 200, body: { status: "succeeded" } },
  },
  PmPaymentRefund1000: {
    Request: { amount: 1000, reason: "QA refund of MIT" },
    Response: { status: 200, body: { status: "succeeded" } },
  },
  // Nothing is charged by a zero-auth payment, so there is nothing to refund.
  PmPaymentRefundZeroAuth: {
    Request: { reason: "zero-auth refund attempt" },
    Response: { body: {} },
  },
  // The card belongs to another customer than the one paying.
  PmPaymentMitByPmIdOtherCustomer: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentMitByPmIdNoCustomer: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: failed(400, "IR_04", "Missing required param: customer_id"),
    Configs: { NO_CUSTOMER: true, PM_ID_KEY: "paymentMethodId" },
  },
  // Zero-auth requests the service must reject.
  PmPaymentZeroAuthAmountToCapture: {
    Request: { ...zeroAuthCit, amount_to_capture: 100 },
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthNoAcceptance: {
    Request: without(zeroAuthCit, "customer_acceptance"),
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthNoSetupFutureUsage: {
    Request: without(zeroAuthCit, "setup_future_usage"),
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
};

export const pmGet = {
  PmGetPersistent: {
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};
