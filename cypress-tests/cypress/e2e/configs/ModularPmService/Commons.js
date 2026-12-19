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

export const pmGet = {
  // A card saved by a deposit is persistent and owned by the player.
  PmGetPersistentOwnedByCustomer: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { CUSTOMER_MATCHES_STATE: true },
  },
};

export const pmCustomer = {
  PmCustomerPlayer: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "playerReferenceId" },
  },
  // Creating the same player id twice is rejected.
  PmCustomerPlayerDuplicate: {
    Request: player,
    Response: failed(
      400,
      "IR_12",
      "Customer with the given `customer_id` already exists"
    ),
    Configs: { REFERENCE_ID_KEY: "playerReferenceId" },
  },
  PmCustomerPlayerForVoid: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "playerVoidReferenceId" },
  },
};

export const pmDeposit = {
  PmDepositZeroAmountIntent: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  // The deposit confirm carries the player's consent: under pay-then-vault the
  // card is volatile until a payment with customer_acceptance promotes it.
  // A cancelled payment cannot be confirmed.
  PmDepositConfirmCancelled: {
    Response: failed(
      400,
      "IR_16",
      "You cannot confirm this payment because it has status cancelled"
    ),
  },
  PmDepositConfirmAcceptance: {
    Request: { customer_acceptance: customerAcceptance },
  },
  PmDepositAmount1311: {
    Request: { amount: 1311, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1312: {
    Request: { amount: 1312, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1342: {
    Request: { amount: 1342, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositCapture1311: {
    Request: { amount_to_capture: 1311 },
    Response: { body: {} },
  },
  PmDepositCapture1312: {
    Request: { amount_to_capture: 1312 },
    Response: { body: {} },
  },
  PmDepositCapture1342: {
    Request: { amount_to_capture: 1342 },
    Response: { body: {} },
  },
  PmDepositVoidBeforeConfirm: {
    Request: { cancellation_reason: "Player abandoned checkout" },
    Response: { body: { status: "cancelled" } },
  },
  PmDepositVoidAfterAuthorisation: {
    Request: { cancellation_reason: "Deposit abandoned after authorisation" },
    Response: { body: { status: "cancelled" } },
  },
  PmDepositRefundVoided: {
    Request: { amount: 1342, reason: "void refund attempt" },
    Response: { body: {} },
  },
};
