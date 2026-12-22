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

export const pmGet = {
  // A card saved by a deposit is persistent and owned by the player.
  PmGetPersistentOwnedByCustomer: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { CUSTOMER_MATCHES_STATE: true },
  },
  // After the update-saved-payment-method call in 0031 (holder name and nick name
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
  // How many cards the player has saved.
  PmSavedListOne: { Response: { status: 200 }, Configs: { EXPECT_COUNT: 1 } },
  PmSavedListTwo: { Response: { status: 200 }, Configs: { EXPECT_COUNT: 2 } },
};

const player = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
};

export const pmCustomer = {
  // 0031: a customer looked up by id and by reference id.
  PmCustomerUsagePattern: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "usageReferenceId" },
  },
  PmCustomerRetrieveById: { Response: { status: 200, body: {} } },
  PmCustomerRetrieveByReference: {
    Response: { status: 200, body: {} },
    Configs: { BY_REFERENCE_KEY: "usageReferenceId" },
  },
  PmCustomerRetrieveUnknownReference: {
    Response: { status: [400, 404], body: {} },
    Configs: { REFERENCE_ID: "no_such_reference_id_0000" },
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
  PmDepositConfirmAcceptance: {
    Request: { customer_acceptance: customerAcceptance },
  },
  PmDepositVoidAfterAuthorisation: {
    Request: { cancellation_reason: "Deposit abandoned after authorisation" },
    Response: { body: { status: "cancelled" } },
  },
  // Voiding twice, voiding after a full capture, and updating a cancelled
  // intent are rejected.
  PmDepositAmount1313: {
    Request: { amount: 1313 },
    Response: { status: 200, body: { amount: 1313 } },
  },
  PmDepositAmount1314: {
    Request: { amount: 1314 },
    Response: { status: 200, body: { amount: 1314 } },
  },
  PmDepositAmount1315: {
    Request: { amount: 1315 },
    Response: { status: 200, body: { amount: 1315 } },
  },
  PmDepositCapture1313: {
    Request: { amount_to_capture: 1313 },
    Response: { body: {} },
  },
  PmDepositCapture1314: {
    Request: { amount_to_capture: 1314 },
    Response: { body: {} },
  },
  PmDepositCapture1315: {
    Request: { amount_to_capture: 1315 },
    Response: { body: {} },
  },
  PmDepositConfirmedRequiresCapture: {
    Response: { status: 200, body: { status: "requires_capture" } },
  },
};

// 0031: the payment the eligibility check runs against, and the check itself.
export const pmEligibility = {
  Intent: {
    Request: {
      amount: 6500,
      currency: "USD",
      confirm: false,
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
