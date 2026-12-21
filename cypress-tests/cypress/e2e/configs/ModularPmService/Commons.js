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

export const pmCreate = {
  // Source payment method for the MIT payments in spec 0006.
  PmCreateMitSource: {
    Request: cardPm("persistent", baseCard("4000056655665861")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5861",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitPaymentMethodId" },
  },
  PmCreateOtherCustomersPm: {
    Request: cardPm("persistent", baseCard("4000056655665945")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5945",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "otherCustomersPmId" },
  },
  PmCreateMitSourceToDelete: {
    Request: cardPm("persistent", baseCard("5555555555554444")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4444",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Mastercard",
        card_isin: "555555",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "deletedMitPaymentMethodId" },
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

  // With customer_acceptance the persistent storage request is honoured.
  PmSessionConfirmWithAcceptance: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "4242"),
  },
  PmSessionConfirmWithoutAcceptance: {
    Request: confirmCard("5555555555554444"),
    Response: confirmed("volatile", "4444"),
  },
};

export const pmPayment = {
  PmPaymentMitOffSessionRecurring: {
    Request: { ...mitPayment, off_session: true },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitWithoutOffSession: {
    Request: {
      ...mitPayment,
      payment_method_data: { card_token: { card_cvc: "100" } },
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_04",
          message: "Missing required param: off_session",
        },
      },
    },
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  // A saved payment method that no longer exists must answer 404 HE_02, as an
  // unknown id does. Known product bug: after a delete the service returns
  // 500 HE_00, so the "deleted" entry keeps failing until that is fixed.
  PmPaymentMitUnknownPm: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID: "0a_pm_does_not_exist_0000" },
  },
  PmPaymentMitDeletedPm: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID_KEY: "deletedMitPaymentMethodId" },
  },
  // A session token is a payment_token, not recurring_details, so it cannot
  // drive an off-session payment.
  PmPaymentOffSessionWithToken: {
    Request: {
      ...mitPayment,
      off_session: true,
      return_url: "https://hyperswitch.io",
    },
    Response: failed(400, "IR_16", "off_session requires recurring_details"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentMitOffSessionFalse: {
    Request: { ...mitPayment, off_session: false },
    Response: failed(
      400,
      "IR_16",
      "`off_session` should be `true` for mandates"
    ),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitOffSessionMissing: {
    Request: mitPayment,
    Response: failed(400, "IR_04", "Missing required param: off_session"),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitUnknownRecurringType: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "zzz", data: "x" },
    },
    Response: failed(400, "IR_06", "unknown variant `zzz`"),
  },
  PmPaymentMitRecurringDataNull: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "payment_method_id", data: null },
    },
    Response: failed(400, "IR_06", "invalid type: null, expected a string"),
  },
  PmPaymentMitRecurringDataNumeric: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "payment_method_id", data: 123 },
    },
    Response: failed(400, "IR_06", "invalid type: integer"),
  },
  PmPaymentMitRecurringDataMissing: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "payment_method_id" },
    },
    Response: failed(400, "IR_06", "missing field `data`"),
  },
  PmPaymentMitRecurringDetailsString: {
    Request: { ...mitPayment, off_session: true, recurring_details: "x" },
    Response: failed(
      400,
      "IR_06",
      "expected adjacently tagged enum RecurringDetails"
    ),
  },
  // An empty payment method id is treated as no payment method at all on
  // merchants using the modular path (the legacy path answers 404 HE_02).
  PmPaymentMitRecurringDataEmpty: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      400,
      "IR_04",
      "Missing required param: payment_method_data"
    ),
    Configs: { PM_ID: "" },
  },
  PmPaymentMitNoCustomer: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(400, "IR_04", "Missing required param: customer_id"),
    Configs: { NO_CUSTOMER: true, PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitUnknownCustomer: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: {
      CUSTOMER_ID: "unknown_customer_0000",
      PM_ID_KEY: "mitPaymentMethodId",
    },
  },
  // A payment method of another customer must not be chargeable.
  PmPaymentMitOtherCustomersPm: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID_KEY: "otherCustomersPmId" },
  },
  PmPaymentMitNegativeAmount: {
    Request: { ...mitPayment, off_session: true, amount: -5 },
    Response: failed(400, "IR_06", "expected a positive integer"),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitInvalidCurrency: {
    Request: { ...mitPayment, off_session: true, currency: "ZZZ" },
    Response: failed(400, "IR_06", "unknown variant `ZZZ`"),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitWithPaymentTokenAndRecurringDetails: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      400,
      "IR_16",
      "Expected one out of recurring_details and payment_token but got both"
    ),
    Configs: {
      PM_ID_KEY: "mitPaymentMethodId",
      PAYMENT_TOKEN_KEY: "mitPaymentMethodId",
    },
  },
  // A payment token the service does not know is a not-found (a 500 on merchants using the modular PM path until the retrieve error mapping is fixed).
  PmPaymentInvalidToken: {
    Request: { ...mitPayment, return_url: "https://hyperswitch.io" },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PAYMENT_TOKEN: "token_does_not_exist_0000" },
  },
  // A session token must not be usable for another customer.
  PmPaymentTokenOfAnotherCustomer: {
    Request: { ...mitPayment, return_url: "https://hyperswitch.io" },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: {
      CUSTOMER_ID: "unknown_customer_0000",
      PAYMENT_TOKEN_KEY: "paymentMethodToken",
    },
  },
  // A saved payment method can only be charged off-session once a payment has
  // given it something to reuse (a connector mandate id or a network
  // transaction id); without one routing finds no eligible connector (IR_39).
  PmPaymentCitForMit: {
    Request: citRequest,
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "mitPaymentMethodId" },
  },
};

export const pmDelete = {
  PmDeleteMitSource: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "deletedMitPaymentMethodId" },
  },
};
