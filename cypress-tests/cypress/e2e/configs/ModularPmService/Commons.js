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

// payment_method_subtype is not pinned: the service derives credit/debit from
// the card BIN, so it differs between test cards.
const created = (storageType, extraBody = {}) => ({
  status: 200,
  body: {
    payment_method_type: "card",
    storage_type: storageType,
    ...extraBody,
  },
});

export const pmCreate = {
  PmCreateNoBilling: {
    Request: cardPm(
      "persistent",
      card("4111111111111111", {
        card_holder_name: cardHolder,
        card_cvc: "123",
      })
    ),
    Response: created("persistent", { billing: null }),
  },
  PmCreatePartialBilling: {
    Request: cardPm(
      "persistent",
      card("4012888888881881", {
        card_holder_name: cardHolder,
        card_cvc: "123",
      }),
      { billing: { address: { city: "San Francisco", country: "US" } } }
    ),
    Response: created("persistent", {
      billing: {
        address: {
          city: "San Francisco",
          country: "US",
          line1: null,
          zip: null,
        },
      },
    }),
  },
  PmCreateNetworkTokenization: {
    Request: cardPm(
      "persistent",
      card("6011000990139424", {
        card_holder_name: cardHolder,
        card_cvc: "123",
        nick_name: "nt-card",
      }),
      { network_tokenization: { enable: "Enable" } }
    ),
    Response: created("persistent", {
      payment_method_data: { card: { nick_name: "nt-card" } },
    }),
  },
  PmCreateNoHolderName: {
    Request: cardPm(
      "persistent",
      card("3566002020360505", { card_cvc: "123" })
    ),
    Response: created("persistent", {
      payment_method_data: { card: { card_holder_name: null } },
    }),
  },
  PmCreateNoCvcNoHolderName: {
    Request: cardPm("persistent", card("378282246310005")),
    Response: created("persistent", {
      payment_method_data: { card: { card_holder_name: null } },
    }),
  },
  PmCreateNickNameWithoutHolderName: {
    Request: cardPm(
      "persistent",
      card("4000000000000002", { card_cvc: "123", nick_name: "primary" })
    ),
    Response: created("persistent", {
      payment_method_data: {
        card: { card_holder_name: null, nick_name: "primary" },
      },
    }),
  },
  PmCreateEmptyHolderName: {
    Request: cardPm(
      "persistent",
      card("2223003122003222", { card_holder_name: "", card_cvc: "123" })
    ),
    Response: created("persistent", {
      payment_method_data: { card: { card_holder_name: "" } },
    }),
  },
};
