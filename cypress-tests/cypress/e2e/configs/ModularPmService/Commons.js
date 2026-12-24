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
const without = (obj, key) => {
  const copy = { ...obj };
  delete copy[key];
  return copy;
};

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

// A session-confirm request for a Luhn-valid Visa; `overrides` changes card
// fields, `without` removes one.
const confirmRequest = (overrides = {}, removed = []) => {
  const request = confirmCard("4000056655665796", cardHolder, "123");
  Object.assign(request.payment_method_data.card, overrides);
  removed.forEach((key) => delete request.payment_method_data.card[key]);
  return request;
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
  PmSessionNoCustomer: {
    Request: {
      billing: sessionBilling,
      storage_type: "persistent",
      keep_alive: true,
    },
    Response: sessionCreated("persistent", true),
    Configs: { NO_CUSTOMER: true },
  },
  // Only storage_type is required; keep_alive then defaults to false.
  PmSessionMinimal: {
    Request: { storage_type: "persistent" },
    Response: {
      status: 200,
      body: { storage_type: "persistent", keep_alive: false, billing: null },
    },
  },
  PmSessionVolatile: {
    Request: {
      billing: sessionBilling,
      storage_type: "volatile",
      keep_alive: true,
    },
    Response: sessionCreated("volatile", true),
  },
  // tokenization_data: a customer session with it gets an associated token id at
  // confirm; a guest session, or one without it, does not.
  PmSessionGuestWithTokenizationData: {
    Request: {
      storage_type: "volatile",
      tokenization_data: { reference: "sg-qa-guest" },
    },
    Response: { status: 200, body: {} },
    Configs: { NO_CUSTOMER: true },
  },
  PmSessionVolatileNoTokenizationData: {
    Request: { storage_type: "volatile" },
    Response: {
      status: 200,
      body: { storage_type: "volatile", tokenization_data: null },
    },
  },
  PmSessionVolatileWithTokenizationData: {
    Request: {
      storage_type: "volatile",
      tokenization_data: { reference: "sg-qa-token" },
    },
    Response: {
      status: 200,
      body: { tokenization_data: { reference: "sg-qa-token" } },
    },
  },
  PmSessionVolatileNoCustomer: {
    Request: {
      billing: sessionBilling,
      storage_type: "volatile",
      keep_alive: true,
    },
    Response: sessionCreated("volatile", true),
    Configs: { NO_CUSTOMER: true },
  },
  PmSessionKeepAliveFalse: {
    Request: {
      billing: sessionBilling,
      storage_type: "persistent",
      keep_alive: false,
    },
    Response: sessionCreated("persistent", false),
  },
  PmSessionNoKeepAlive: {
    Request: { billing: sessionBilling, storage_type: "persistent" },
    Response: sessionCreated("persistent", false),
  },
  PmSessionStorageTypeMissing: {
    Request: { keep_alive: true },
    Response: failed(400, "IR_06", "missing field `storage_type`"),
  },
  PmSessionStorageTypeInvalid: {
    Request: { storage_type: "zzz", keep_alive: true },
    Response: failed(400, "IR_06", "unknown variant `zzz`"),
  },
  PmSessionStorageTypeNull: {
    Request: { storage_type: null, keep_alive: true },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmSessionStorageTypeNumeric: {
    Request: { storage_type: 1, keep_alive: true },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmSessionKeepAliveString: {
    Request: { storage_type: "persistent", keep_alive: "yes" },
    Response: failed(400, "IR_06", "expected a boolean"),
  },
  PmSessionUnknownCustomer: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "unknown_customer_0000" },
  },
  PmSessionEmptyCustomerId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "" },
  },
  PmSessionNumericCustomerId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(400, "IR_06", "invalid type: integer"),
    Configs: { CUSTOMER_ID: 123 },
  },
  PmSessionBillingString: {
    Request: { storage_type: "persistent", keep_alive: true, billing: "x" },
    Response: failed(400, "IR_06", "expected struct Address"),
  },
  PmSessionBillingInvalidCountry: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      billing: { address: { country: "ZZ" } },
    },
    Response: failed(400, "IR_06", "unknown variant `ZZ`"),
  },
  PmSessionBillingInvalidEmail: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      billing: { email: "not-an-email" },
    },
    Response: failed(400, "IR_06", "Failed to parse email"),
  },
  PmSessionNetworkTokenizationString: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      network_tokenization: "x",
    },
    Response: failed(400, "IR_06", "expected struct NetworkTokenization"),
  },
  PmSessionInvalidReturnUrl: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      return_url: "not a url",
    },
    Response: failed(400, "IR_06", "relative URL without a base"),
  },
  PmSessionNegativeExpiresIn: {
    Request: { storage_type: "persistent", keep_alive: true, expires_in: -5 },
    Response: failed(400, "IR_06", "expected u32"),
  },
  PmSessionEmptyBody: {
    Request: {},
    Response: failed(400, "IR_06", "missing field `storage_type`"),
    Configs: { NO_CUSTOMER: true },
  },
  PmSessionMalformedJson: {
    Request: {},
    Response: failed(400, "IR_06", "key must be a string"),
    Configs: { NO_CUSTOMER: true, RAW_BODY: "{bad" },
  },
  PmSessionNoApiKey: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { OMIT_API_KEY: true },
  },
  PmSessionInvalidApiKey: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { API_KEY: "invalid_api_key_0000" },
  },
  PmSessionNoProfileId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(422, "IR_06", "Missing header key: `X-Profile-Id`"),
    Configs: { OMIT_PROFILE_ID: true },
  },
  PmSessionInvalidProfileId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { PROFILE_ID: "pro_nonexistent_0000" },
  },
  PmSessionPublishableKeyAsAuth: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { USE_PUBLISHABLE_KEY: true },
  },
  PmSessionKeepAliveNull: {
    Request: { storage_type: "persistent", keep_alive: null },
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};

export const pmSessionConfirm = {
  PmSessionConfirmWithAcceptance: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "4242"),
  },
  // A volatile session stays volatile even with customer_acceptance.
  PmSessionConfirmVolatileSession: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("volatile", "4242"),
  },
  PmSessionConfirmWrongClientSecret: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { CLIENT_SECRET: "wrong_client_secret" },
  },
  PmSessionConfirmWrongPublishableKey: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { PUBLISHABLE_KEY: "pk_wrong_0000" },
  },
  PmSessionConfirmApiKeyAsAuth: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { USE_API_KEY: true },
  },
  PmSessionConfirmNoAuth: {
    Request: confirmRequest(),
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { NO_AUTH: true },
  },
  PmSessionConfirmUnknownSession: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { SESSION_ID: "0a_pms_00000000000000000000000000000000" },
  },
  PmSessionConfirmMissingPaymentMethodData: {
    Request: { payment_method_type: "card", payment_method_subtype: "credit" },
    Response: failed(400, "IR_06", "missing field `payment_method_data`"),
  },
  PmSessionConfirmMissingPaymentMethodType: {
    Request: without(confirmRequest(), "payment_method_type"),
    Response: failed(400, "IR_06", "missing field `payment_method_type`"),
  },
  PmSessionConfirmEmptyBody: {
    Request: {},
    Response: failed(400, "IR_06", "missing field `payment_method_type`"),
  },
  PmSessionConfirmInvalidCardNumber: {
    Request: confirmRequest({ card_number: "4000056655665797" }),
    Response: failed(400, "IR_06", "card number invalid"),
  },
  PmSessionConfirmCardNumberMissing: {
    Request: confirmRequest({}, ["card_number"]),
    Response: failed(400, "IR_06", "missing field `card_number`"),
  },
  PmSessionConfirmExpiryMonthInvalid: {
    Request: confirmRequest({ card_exp_month: "13" }),
    Response: failed(400, "IR_16", "Invalid Expiry Month"),
  },
  PmSessionConfirmExpiryYearPast: {
    Request: confirmRequest({ card_exp_year: "1999" }),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmSessionConfirmExpiredCard: {
    Request: confirmRequest({ card_exp_year: "2020" }),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmSessionConfirmCustomerAcceptanceString: {
    Request: { ...confirmRequest(), customer_acceptance: "x" },
    Response: failed(400, "IR_06", "expected struct CustomerAcceptance"),
  },
  // Without customer_acceptance a persistent request is downgraded to volatile.
  // card_cvc is mandatory on a session confirm, unlike a direct PM create.
  PmSessionConfirmNoCvc: {
    Request: {
      payment_method_data: {
        card: {
          card_number: "4242424242424242",
          card_exp_month: "01",
          card_exp_year: "2030",
          card_holder_name: cardHolder,
        },
      },
      payment_method_type: "card",
      payment_method_subtype: "credit",
      customer_acceptance: customerAcceptance,
    },
    Response: failed(400, "IR_06", "missing field `card_cvc`"),
  },
  // A second card confirmed into the same session is accepted and gets its own token.
  PmSessionConfirmSecondCard: {
    Request: {
      ...confirmCard("4000056655665804", cardHolder, "123"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "5804", cardHolder, "01"),
  },

  // With customer_acceptance the persistent storage request is honoured.
  PmSessionConfirmNoAssociatedToken: {
    Request: confirmRequest(),
    Response: { status: 200, body: { associated_token_id: null } },
  },
  PmSessionConfirmAssociatedToken: {
    Request: confirmRequest(),
    Response: { status: 200, body: {} },
    Configs: { EXPECT_ASSOCIATED_TOKEN: true },
  },
};

export const pmSessionGet = {
  PmSessionRetrieveAfterConfirm: {
    Response: {
      status: 200,
      body: {
        storage_type: "persistent",
        keep_alive: true,
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  PmSessionListPaymentMethods: {
    Response: {
      status: 200,
      body: {
        customer_payment_methods: [{ payment_method_type: "card" }],
      },
    },
    Configs: { PATH: "/list-payment-methods" },
  },
  PmSessionRetrieveWrongClientSecret: {
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { CLIENT_SECRET: "wrong_client_secret" },
  },
  PmSessionRetrieveNoAuth: {
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { NO_AUTH: true },
  },
  PmSessionRetrieveUnknownSession: {
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { SESSION_ID: "0a_pms_00000000000000000000000000000000" },
  },
  PmSessionListNoAuth: {
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { PATH: "/list-payment-methods", NO_AUTH: true },
  },
  PmSessionListWrongClientSecret: {
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: {
      PATH: "/list-payment-methods",
      CLIENT_SECRET: "wrong_client_secret",
    },
  },
};
