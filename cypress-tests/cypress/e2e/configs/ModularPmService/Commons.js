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

export const pmCreate = {
  // The 3DS challenge test card; the holder name "CL-BRW1" is what the
  // connector's test environment keys the challenge flow on.
  PmCreate3dsChallenge: {
    Request: cardPm(
      "persistent",
      baseCard("4000027891380961", {
        card_exp_month: "10",
        card_holder_name: "CL-BRW1",
        card_cvc: "123",
        nick_name: "3ds-challenge-card",
      })
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "0961",
        expiry_month: "10",
        expiry_year: "2030",
        card_holder_name: "CL-BRW1",
        card_network: "Visa",
        card_isin: "400002",
        nick_name: "3ds-challenge-card",
        saved_to_locker: true,
      }
    ),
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
  PmSessionConfirm3dsChallenge: {
    Request: {
      ...confirmCard("4000027891380961", "CL-BRW1", "123", "10"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "0961", "CL-BRW1", "10"),
  },
};
