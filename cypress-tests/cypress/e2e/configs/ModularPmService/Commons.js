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

export const pmSessionConfirm = {
  PmSessionConfirmWithAcceptance: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "4242"),
  },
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

// Fields every payment on a saved card needs besides the amount and currency.
const volatilePayment = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "100" } },
};

export const pmGet = {
  // A card saved by a payment is persistent and owned by the customer.
  PmGetPersistentOwnedByCustomer: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { CUSTOMER_MATCHES_STATE: true },
  },
  // After the update-saved-payment-method call in 0002 (holder name and nick name
  // from the pm update fixture).
  PmGetAfterUpdate: {
    Response: {
      status: 200,
      body: {
        payment_method_data: {
          card: { card_holder_name: "Gaurav Rawat", nick_name: "Primary Card" },
        },
      },
    },
  },
  PmGetNotFound: {
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
  },
};

export const pmSavedList = {
  // How many cards the customer has saved.
  PmSavedListOne: { Response: { status: 200 }, Configs: { EXPECT_COUNT: 1 } },
  PmSavedListTwo: { Response: { status: 200 }, Configs: { EXPECT_COUNT: 2 } },
};

const customerDetails = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
};

export const pmCustomer = {
  // 0001, 0002: a customer looked up by id and by reference id.
  PmCustomerWithReferenceId: {
    Request: customerDetails,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "referenceId" },
  },
  PmCustomerRetrieveById: { Response: { status: 200, body: {} } },
  PmCustomerRetrieveByReference: {
    Response: { status: 200, body: {} },
    Configs: { BY_REFERENCE_KEY: "referenceId" },
  },
  PmCustomerRetrieveUnknownReference: {
    Response: { status: [400, 404], body: {} },
    Configs: { REFERENCE_ID: "no_such_reference_id_0000" },
  },
};

export const pmSessionPayment = {
  PmSessionPaymentZeroAmountIntent: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  PmSessionPaymentConfirmAcceptance: {
    Request: { customer_acceptance: customerAcceptance },
  },
  PmSessionPaymentVoidAfterAuthorisation: {
    // One of the reasons every connector takes; Stripe rejects free text.
    Request: { cancellation_reason: "requested_by_customer" },
    Response: { body: { status: "cancelled" } },
  },
  // Voiding twice, voiding after a full capture, and updating a cancelled
  // intent are rejected.
  PmSessionPaymentAmount1313: {
    Request: { amount: 1313 },
    Response: { status: 200, body: { amount: 1313 } },
  },
  PmSessionPaymentAmount1314: {
    Request: { amount: 1314 },
    Response: { status: 200, body: { amount: 1314 } },
  },
  PmSessionPaymentAmount1315: {
    Request: { amount: 1315 },
    Response: { status: 200, body: { amount: 1315 } },
  },
  PmSessionPaymentCapture1313: {
    Request: { amount_to_capture: 1313 },
    Response: { body: {} },
  },
  PmSessionPaymentCapture1314: {
    Request: { amount_to_capture: 1314 },
    Response: { body: {} },
  },
  PmSessionPaymentCapture1315: {
    Request: { amount_to_capture: 1315 },
    Response: { body: {} },
  },
  PmSessionPaymentConfirmedRequiresCapture: {
    Response: { status: 200, body: { status: "requires_capture" } },
  },
};

// 0007: refunds of a payment made with a saved card (1000), and the refund
// failures. The refund statuses accepted are succeeded and pending.
const refundExceeds = failed(
  400,
  "IR_13",
  "The refund amount exceeds the amount captured"
);
export const pmRefund = {
  PaySaved1000: {
    Request: { ...volatilePayment, amount: 1000 },
    Response: { status: 200, body: { status: "succeeded", amount: 1000 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // No amount refunds the whole payment.
  Full: {
    Request: { reason: "QA full refund", refund_type: "instant" },
    Response: { status: 200, body: { amount: 1000 } },
    Configs: { REFUND_STATUS_ONE_OF: ["succeeded", "pending"] },
  },
  Retrieve: { Response: { status: 200, body: {} } },
  AgainAfterFull: {
    Request: { amount: 100, refund_type: "instant" },
    Response: { ...refundExceeds, status: [400, 422] },
  },
  Partial300: {
    Request: { amount: 300, refund_type: "instant" },
    Response: { status: 200, body: { amount: 300 } },
    Configs: { REFUND_STATUS_ONE_OF: ["succeeded", "pending"] },
  },
  Exceeds500: {
    Request: { amount: 500, refund_type: "instant" },
    Response: { ...refundExceeds, status: [400, 422] },
  },
  Remaining400: {
    Request: { amount: 400, refund_type: "instant" },
    Response: { status: 200, body: { amount: 400 } },
    Configs: { REFUND_STATUS_ONE_OF: ["succeeded", "pending"] },
  },
  ListThree: {
    Response: { status: 200, body: {} },
    Configs: { EXPECT_COUNT: 3 },
  },
};

// 0001: the payment the eligibility check runs against, and the check itself.
export const pmEligibility = {
  Intent: {
    Request: {
      amount: 6500,
      currency: "USD",
      // Left out of the request: the fixture confirms, and an explicit `confirm: false`
      // reports no capturable amount, unlike an intent that never mentions `confirm`.
      confirm: undefined,
      payment_method: undefined,
      session_expiry: 900,
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  SavedCardAllowed: {
    Request: { payment_method_type: "card" },
    Response: { status: 200, body: {} },
  },
};

// Saved cards, card deletion and account reads (0001 to 0007).
const card = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "01",
  card_exp_year: "2030",
  card_holder_name: cardHolder,
  // American Express takes a four digit security code.
  card_cvc: number.startsWith("37") ? "1234" : "100",
  ...overrides,
});

const cardNetwork = (number) => {
  if (number.startsWith("37")) return "AmericanExpress";
  if (number.startsWith("5")) return "Mastercard";
  return "Visa";
};

// A persistent card for the customer, with the card block the service returns.
export const savedCard = (number, saveAs) => ({
  Request: {
    payment_method_type: "card",
    payment_method_subtype: "credit",
    storage_type: "persistent",
    payment_method_data: { card: card(number) },
  },
  Response: {
    status: 200,
    body: {
      payment_method_type: "card",
      storage_type: "persistent",
      payment_method_data: {
        card: {
          last4_digits: number.slice(-4),
          expiry_month: "01",
          expiry_year: "2030",
          card_holder_name: cardHolder,
          card_network: cardNetwork(number),
          card_isin: number.slice(0, 6),
          saved_to_locker: true,
        },
      },
    },
  },
  Configs: { SAVE_AS: saveAs },
});

export const pmCardDelete = {
  CheckoutCard: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "checkoutPmId" },
  },
};

// Merchant account reads: the connector list and the SDK payment methods list.
export const merchantAccount = {
  ConnectorList: {
    Response: {
      status: 200,
      body: { count: 1, connector_type: "payment_processor" },
    },
  },
  PaymentMethodsList: {
    Response: {
      status: 200,
      body: { currency: "USD", payment_methods: ["card"] },
    },
  },
};
