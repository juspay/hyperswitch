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
  // A volatile session stays volatile even with customer_acceptance.
  PmSessionConfirmVolatileSession: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("volatile", "4242"),
  },
};
