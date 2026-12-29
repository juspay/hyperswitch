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

// 0028: billing on a saved card against the billing on the payment. The saved
// card carries fullBilling (San Francisco); the payment sends another address.
const toronto = {
  address: {
    line1: "1027 Sunset Dr",
    city: "Toronto",
    state: "ON",
    zip: "M5H2N2",
    country: "CA",
    first_name: "Venkata",
    last_name: "Karthik",
  },
  email: "venkata.karthik@example.com",
};
const savedBillingCard = (number) =>
  cardPm("persistent", baseCard(number, { card_holder_name: cardHolder }), {
    billing: fullBilling,
  });

export const pmCreate = {
  // Saved cards with billing, one per payment in 0028 (a card is paid once).
  PmCreateBillingSavedA: {
    Request: savedBillingCard("4000056655670101"),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateBillingSavedB: {
    Request: savedBillingCard("4000056655670200"),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateBillingSavedC: {
    Request: savedBillingCard("4000056655670507"),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateBillingSavedD: {
    Request: savedBillingCard("4000056655670606"),
    Response: { status: 200, body: { storage_type: "persistent" } },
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

// Fields every payment on a saved card needs besides the amount and currency.
const volatilePayment = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "100" } },
};

// With the flag on and a request billing that has an address, the saved billing
// is not used: the payment keeps the request's billing at the top level and
// payment_method_data carries none.
const pmBillingReplaced = (city) => ({
  status: 200,
  body: {
    status: "succeeded",
    billing: { address: { city } },
    payment_method_data: { billing: null },
  },
});

const pmBillingIs = (city) => ({
  status: 200,
  body: {
    status: "succeeded",
    payment_method_data: { billing: { address: { city } } },
  },
});

export const pmPayment = {
  // --- 0028: which billing the payment's payment method carries ---
  // Request billing with location details, saved card billing in San Francisco.
  PmPaymentBillingRequestWithLocation: {
    Request: { ...volatilePayment, billing: toronto },
    Response: pmBillingReplaced("Toronto"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentBillingSavedWins: {
    Request: { ...volatilePayment, billing: toronto },
    Response: pmBillingIs("San Francisco"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Request billing without location details never replaces the saved one.
  PmPaymentBillingRequestNameOnly: {
    Request: {
      ...volatilePayment,
      billing: { address: { first_name: "Other", last_name: "Person" } },
    },
    Response: pmBillingIs("San Francisco"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
};
