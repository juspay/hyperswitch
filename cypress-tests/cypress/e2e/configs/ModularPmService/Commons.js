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
  // Saved cards for the setup_future_usage override spec (0022); one per phase
  // so a phase never reuses what an earlier one stored on the payment method.
  PmCreateMitOverrideOff: {
    Request: cardPm("persistent", baseCard("4000056655665960")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5960",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitOverrideOffPmId" },
  },
  PmCreateMitOverrideOn: {
    Request: cardPm("persistent", baseCard("4000056655665978")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5978",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitOverrideOnPmId" },
  },
  PmCreateMitOverrideRestored: {
    Request: cardPm("persistent", baseCard("4000056655665986")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5986",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitOverrideRestoredPmId" },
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
  // A payment method only keeps what an off-session MIT needs (a connector
  // mandate id or a network transaction id) when the payment that used it had
  // setup_future_usage_applied = off_session (payment_response.rs). Without it
  // routing finds no eligible connector.
  PmPaymentMitNothingStored: {
    Request: mitByPmId,
    Response: failed(
      400,
      "IR_39",
      "No eligible connector was found for the current payment method configuration"
    ),
    Configs: { PM_ID_KEY: "mitOverrideOffPmId" },
  },
  PmPaymentMitAfterOverride: {
    Request: mitByPmId,
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PM_ID_KEY: "mitOverrideOnPmId" },
  },
  PmPaymentMitAfterOverrideRestored: {
    Request: mitByPmId,
    Response: failed(
      400,
      "IR_39",
      "No eligible connector was found for the current payment method configuration"
    ),
    Configs: { PM_ID_KEY: "mitOverrideRestoredPmId" },
  },
};
