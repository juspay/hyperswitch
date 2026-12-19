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
