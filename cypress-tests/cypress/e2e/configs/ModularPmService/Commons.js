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

const card = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "07",
  card_exp_year: "2030",
  ...overrides,
});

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

export const pmCreate = {
  PmCreatePersistent: {
    Request: cardPm(
      "persistent",
      card("4000056655665556", {
        card_holder_name: cardHolder,
        card_cvc: "123",
        nick_name: "primary",
      }),
      { billing: fullBilling }
    ),
    Response: created(
      "persistent",
      {
        billing: fullBilling,
        payment_method_data: {
          card: { card_holder_name: cardHolder, nick_name: "primary" },
        },
      },
      {
        last4_digits: "5556",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        nick_name: "primary",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoCvcNoHolderName: {
    Request: cardPm("persistent", card("4000056655665549")),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: null } },
      },
      {
        last4_digits: "5549",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoCvc: {
    Request: cardPm(
      "persistent",
      card("4000056655665713", { card_holder_name: "Venkata Karthik" })
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5713",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoCvcPayWithCvc: {
    Request: cardPm(
      "persistent",
      card("4000056655665721", { card_holder_name: "Venkata Karthik" })
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5721",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoCvcNoHolderNamePayWithCvc: {
    Request: cardPm("persistent", card("4000056655665739")),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: null } },
      },
      {
        last4_digits: "5739",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoCvcEmptyHolderName: {
    Request: cardPm(
      "persistent",
      card("4000056655665747", { card_holder_name: "" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: "" } },
      },
      {
        last4_digits: "5747",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoCvcEmptyHolderNamePayWithCvc: {
    Request: cardPm(
      "persistent",
      card("4000056655665754", { card_holder_name: "" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: "" } },
      },
      {
        last4_digits: "5754",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateWithCvcPayWithoutCvc: {
    Request: cardPm(
      "persistent",
      card("4000056655665762", {
        card_holder_name: "Venkata Karthik",
        card_cvc: "123",
      })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: "Venkata Karthik" } },
      },
      {
        last4_digits: "5762",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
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

const customerAcceptance = {
  acceptance_type: "offline",
  accepted_at: "1963-05-03T04:07:52.723Z",
  online: { ip_address: "in sit", user_agent: "amet irure esse" },
};

export const pmSessionConfirm = {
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
};
