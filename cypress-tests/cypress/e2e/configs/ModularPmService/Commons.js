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

const player = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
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
  PmSessionConfirm3dsChallenge: {
    Request: {
      ...confirmCard("4000027891380961", "CL-BRW1", "123", "10"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "0961", "CL-BRW1", "10"),
  },
};

export const pmPayment = {
  PmPaymentInvalidAuthenticationType: {
    Request: {
      ...mitPayment,
      amount: 0,
      confirm: false,
      capture_method: "manual",
      authentication_type: "four_ds",
    },
    Response: failed(
      400,
      "IR_06",
      "unknown variant `four_ds`, expected `three_ds` or `no_three_ds`"
    ),
  },
};

export const pmCustomer = {
  PmCustomerCaptureFlow: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "captureReferenceId" },
  },
  PmCustomerThreeDsNegative: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "threeDsNegativeReferenceId" },
  },
};

export const pmDeposit = {
  PmDepositZeroAmountIntent: {
    Request: { amount: 0, confirm: false },
    Response: { status: 200 },
    Configs: {},
  },
  PmDepositAmount1361: {
    Request: { amount: 1361, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1362: {
    Request: { amount: 1362, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1371: {
    Request: { amount: 1371, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositCaptureOverAmount: {
    Request: { amount_to_capture: 2000 },
    Response: { body: {} },
  },
  PmDepositCapturePartial500: {
    Request: { amount_to_capture: 500 },
    Response: { body: { amount_received: 500, status: "partially_captured" } },
  },
  PmDepositCaptureAgainAfterPartial: {
    Request: { amount_to_capture: 500 },
    Response: { body: {} },
  },
  PmDepositCaptureWithoutAmount: {
    Request: {},
    Response: { body: { amount_received: 1362, status: "succeeded" } },
  },
  PmDepositCaptureAlreadyCaptured: {
    Request: { amount_to_capture: 1362 },
    Response: { body: {} },
  },
  PmDepositCaptureWhile3dsPending: {
    Request: { amount_to_capture: 1371 },
    Response: { body: {} },
  },
  PmDepositRefundWhile3dsPending: {
    Request: { amount: 100, reason: "3ds pending refund attempt" },
    Response: { body: {} },
  },
  PmDepositVoidAbandoned3ds: {
    Request: { cancellation_reason: "player_cancelled_deposit" },
    Response: { body: { status: "cancelled" } },
  },
};
