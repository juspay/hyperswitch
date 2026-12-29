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

// Fields every payment on a saved card needs besides the amount and currency.
const volatilePayment = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "100" } },
};

export const pmPayment = {
  // --- 0029: MIT with limited card data (card number + NTID, no pm id) ---
  // The CIT keeps the network transaction id the MIT is sent with.
  PmPaymentRawCardCitForNtid: {
    Request: {
      ...citRequest,
      payment_method_data: { card: baseCard("4000056655665556") },
      mandate_data: undefined,
      customer_acceptance: citRequest.mandate_data.customer_acceptance,
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { EXPECT_NTID: true },
  },
  // Rejected unless payments.should_enable_mit_with_limited_card_data is on.
  PmPaymentMitLimitedCardNotEnabled: {
    Request: {
      ...volatilePayment,
      payment_method_data: undefined,
      off_session: true,
    },
    Response: failed(400, "IR_19", "Payment method type not supported"),
    Configs: { LIMITED_CARD: baseCard("4000056655665556") },
  },
  // With the flag on the request gets past that check. Nuvei does not
  // implement card_with_limited_data, so the connector answers 501; a
  // connector that does would answer 200.
  PmPaymentMitLimitedCardEnabled: {
    Request: {
      ...volatilePayment,
      payment_method_data: undefined,
      off_session: true,
    },
    Response: failed(
      501,
      "IR_00",
      "Selected payment method through nuvei is not implemented"
    ),
    Configs: { LIMITED_CARD: baseCard("4000056655665556") },
  },
};
