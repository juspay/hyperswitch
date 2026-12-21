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

// A MIT by pm id carries billing, browser_info and return_url too; without
// them the request is rejected for that instead of what an entry tests.
const mitByPmId = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  off_session: true,
};

// 0023: the setup_future_usage override (payments.should_override_setup_future_usage_to_off_session)
// scoped to other payment methods or types, with an explicit setup_future_usage,
// and switched on after the payment. One card per scenario. The test cards are
// debit cards.
const overrideCard = (number, saveAs) => ({
  Request: cardPm("persistent", baseCard(number)),
  Response: { status: 200, body: { storage_type: "persistent" } },
  Configs: { SAVE_AS: saveAs },
});
const noEligibleConnector = failed(
  400,
  "IR_39",
  "No eligible connector was found for the current payment method configuration"
);
// A plain payment with the saved card, charged straight away.
const overridePayment = (extra = {}, body = {}) => ({
  Request: {
    ...mitPayment,
    return_url: "https://hyperswitch.io",
    billing: fullBilling,
    browser_info: browserInfo,
    payment_method_data: { card_token: { card_cvc: "100" } },
    ...extra,
  },
  Response: { status: 200, body: { status: "succeeded", ...body } },
  Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
});
const overrideMit = (pmKey, response) => ({
  Request: mitByPmId,
  Response: response,
  Configs: { PM_ID_KEY: pmKey },
});
const eligibleForMit = {
  payment_method_tokenization_details: { is_eligible_for_mit_payment: true },
};

export const pmOverride = {
  // Scoped to Wallet while the card is paid: nothing is stored for the MIT.
  CardWalletScope: overrideCard("4000056655669103", "overrideWalletPmId"),
  PayWalletScope: overridePayment(),
  MitWalletScope: overrideMit("overrideWalletPmId", noEligibleConnector),
  // Scoped to Card and Credit, but the card is a debit card.
  CardCreditScope: overrideCard("4000056655669202", "overrideCreditPmId"),
  PayCreditScope: overridePayment(),
  MitCreditScope: overrideMit("overrideCreditPmId", noEligibleConnector),
  // Scoped to Card and Debit: the payment stores what an MIT needs.
  CardDebitScope: overrideCard("4000056655669301", "overrideDebitPmId"),
  PayDebitScope: overridePayment({}, eligibleForMit),
  MitDebitScope: overrideMit("overrideDebitPmId", {
    status: 200,
    body: { status: "succeeded" },
  }),
  // An explicit on_session payment is kept on_session on the intent, but the
  // override applies off_session to the attempt, so the MIT is eligible.
  CardExplicitOnSession: overrideCard(
    "4000056655669400",
    "overrideOnSessionPmId"
  ),
  PayExplicitOnSession: overridePayment(
    {
      setup_future_usage: "on_session",
      customer_acceptance: customerAcceptance,
    },
    { setup_future_usage: "on_session", ...eligibleForMit }
  ),
  MitExplicitOnSession: overrideMit("overrideOnSessionPmId", {
    status: 200,
    body: { status: "succeeded" },
  }),
  // The override is read when the payment is made: paid before it is switched
  // on, the card stays without a reusable id.
  CardPaidBeforeOverride: overrideCard("4000056655669509", "overrideLatePmId"),
  PayBeforeOverride: overridePayment(),
  MitPaidBeforeOverride: overrideMit("overrideLatePmId", noEligibleConnector),
};
