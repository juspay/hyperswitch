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

export const pmCreate = {
  // Source payment method for the mandate-establishing payment in spec 0008.
  // Mastercard source card for 0015 and 0017: the zero-auth CIT is known to
  // work with it. Persistent, volatile, and volatile for a guest (no customer;
  // the spec sets `NO_CUSTOMER` through its entry).
  PmCreateMastercardGuestVolatile: {
    Request: cardPm(
      "volatile",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "volatile" } },
    Configs: { NO_CUSTOMER: true },
  },
  PmCreateMastercardVolatile: {
    Request: cardPm(
      "volatile",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "volatile" } },
  },
  PmCreateMastercardPersistent: {
    Request: cardPm(
      "persistent",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};

const customerAcceptance = {
  acceptance_type: "offline",
  accepted_at: "1963-05-03T04:07:52.723Z",
  online: { ip_address: "in sit", user_agent: "amet irure esse" },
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

export const pmPayment = {
  PmPaymentMitByPmId1503: {
    Request: { ...mitByPmId, amount: 1503 },
    Response: { status: 200, body: { status: "succeeded", amount: 1503 } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  // --- 0017: MIT request shapes, consented CIT, NTID MIT ---
  PmPaymentMitNoRecurringDetails: {
    Request: { ...mitPayment, amount: 1000, off_session: true },
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Not pinned by the service's contract: either answer is clean, a 5xx is not.
  PmPaymentMitByPmIdWithoutOffSession: {
    Request: { ...mitPayment, amount: 1000 },
    Response: { status: [200, 400], body: {} },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  // A volatile card that was never paid or consented is not eligible.
  PmPaymentMitFreshVolatile: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: { status: [400, 404, 422], body: {} },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentGuestVolatile: {
    Request: { ...mitPayment, amount: 1000 },
    Response: { status: 200, body: {} },
    Configs: { NO_CUSTOMER: true, PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // The consented CIT after which the saved card carries the network
  // transaction id.
  PmPaymentConsentedCit1501: {
    Request: { ...zeroAuthCit, amount: 1501 },
    Response: { status: 200, body: { status: "succeeded", amount: 1501 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentNtidMitWithoutNtid: {
    Request: {
      ...mitPayment,
      amount: 1506,
      off_session: true,
      recurring_details: {
        type: "network_transaction_id_and_card_details",
        data: {
          card_number: "4242424242424242",
          card_exp_month: "01",
          card_exp_year: "30",
          card_holder_name: "Joseph Doe",
        },
      },
    },
    Response: { status: 400, body: {} },
  },
  // The same MIT with the customer's merchant reference id as the customer.
  PmPaymentMitByPmIdReferenceCustomer: {
    Request: { ...mitByPmId, amount: 1504 },
    Response: { status: 200, body: { status: "succeeded", amount: 1504 } },
    Configs: {
      PM_ID_KEY: "paymentMethodId",
      CUSTOMER_ID_KEY: "ntidReferenceId",
    },
  },
};

export const pmGet = {
  // After a consented CIT the saved card carries the network transaction id.
  PmGetCarriesNtid: {
    Response: { status: 200, body: {} },
    Configs: { EXPECT_NTID: true },
  },
  // network_tokenization_data is filled asynchronously, so only the field's
  // presence is part of the contract at the first read.
  PmGetNetworkTokenizationField: {
    Response: { status: 200, body: {} },
    Configs: { EXPECT_PROPERTY: "network_tokenization_data" },
  },
};

const player = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
};

export const pmCustomer = {
  PmCustomerNtidReference: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "ntidReferenceId" },
  },
};

// 0017: profile flags the NTID MIT and network tokenization checks switch on.
export const pmProfile = {
  ConnectorAgnosticMitOn: {
    Request: { is_connector_agnostic_mit_enabled: true },
    Response: {
      status: 200,
      body: { is_connector_agnostic_mit_enabled: true },
    },
  },
  ConnectorAgnosticMitOff: {
    Request: { is_connector_agnostic_mit_enabled: false },
    Response: {
      status: 200,
      body: { is_connector_agnostic_mit_enabled: false },
    },
  },
  NetworkTokenizationOn: {
    Request: { is_network_tokenization_enabled: true },
    Response: { status: 200, body: { is_network_tokenization_enabled: true } },
  },
  NetworkTokenizationOff: {
    Request: { is_network_tokenization_enabled: false },
    Response: {
      status: 200,
      body: { is_network_tokenization_enabled: false },
    },
  },
};
