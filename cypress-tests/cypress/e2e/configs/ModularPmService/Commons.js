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

// Error response the service is expected to return. Json deserialize errors
// carry a position suffix, so those messages are matched by substring
// (`defaultErrorHandler` does the same).
const failed = (status, code, message) => ({
  status,
  body: { error: { code, message } },
});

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

const confirmed = (storageType, last4, holder = cardHolder, month = "01") => ({
  status: 200,
  body: {
    storage_type: storageType,
    payment_method_data: {
      card: {
        last4_digits: last4,
        expiry_month: month,
        expiry_year: "2030",
        card_holder_name: holder,
        saved_to_locker: true,
      },
    },
    associated_payment_methods: [
      { payment_method_token: { type: "payment_method_session_token" } },
    ],
  },
});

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
  PmSessionConfirmPayThenVaultWithoutAcceptance: {
    Request: confirmCard("4111111111111111"),
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // --- PayThenVault promotion variations (0010). Each uses its own card so a
  // duplicate cannot resolve to a payment method promoted earlier. ---
  // Acceptance on the session only: the payment must carry it too.
  PmSessionConfirmPayThenVaultAcceptanceOnSessionOnly: {
    Request: {
      ...confirmCard("4000056655670101"),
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
  // No acceptance on the session; the payment supplies it.
  PmSessionConfirmPayThenVaultAcceptanceOnPaymentOnly: {
    Request: confirmCard("4000056655670200"),
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // Manual capture payment with acceptance.
  PmSessionConfirmPayThenVaultForManualCapture: {
    Request: confirmCard("4000056655670507"),
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // VaultThenPay: the payment method is stored as asked at confirm.
  PmSessionConfirmVaultThenPayWithAcceptance: {
    Request: {
      ...confirmCard("4000056655670309"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "0309"),
  },
  PmSessionConfirmVaultThenPayWithoutAcceptance: {
    Request: confirmCard("4000056655670408"),
    Response: confirmed("volatile", "0408"),
  },
  PmSessionConfirmPayThenVaultRestored: {
    Request: {
      ...confirmCard("4000056655670606"),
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

export const pmPayment = {
  // recurring_details without the off_session flag is not a valid MIT.
  // The promotion gate reads the request's TOP-LEVEL customer_acceptance, not
  // mandate_data.customer_acceptance, so it is repeated at the top level here.
  PmPaymentCitWithAcceptance: {
    Request: { ...citRequest, customer_acceptance: customerAcceptance },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentPlainWithPmId: {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      browser_info: browserInfo,
      payment_method_data: { card_token: { card_cvc: "100" } },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Manual capture authorizes the payment, which is enough to promote.
  PmPaymentCitManualCaptureWithAcceptance: {
    Request: {
      ...citRequest,
      capture_method: "manual",
      customer_acceptance: customerAcceptance,
    },
    Response: { status: 200, body: { status: "requires_capture" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentAcceptanceAsString: {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      browser_info: browserInfo,
      customer_acceptance: "x",
    },
    Response: failed(
      400,
      "IR_06",
      "Json deserialize error: invalid type: string"
    ),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentPlainWithToken: {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      browser_info: browserInfo,
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
};

export const pmGet = {
  PmGetVolatile: {
    Response: { status: 200, body: { storage_type: "volatile" } },
  },
  PmGetPersistent: {
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};
