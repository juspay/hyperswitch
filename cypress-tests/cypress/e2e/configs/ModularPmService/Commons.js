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

// What a saved card is confirmed with: the CVC in card_token (none at all when
// `cvc` is null) and the outcome expected.
const cvcAtConfirm = (cvc, response) => ({
  Request: {
    payment_method_data:
      cvc === null ? undefined : { card_token: { card_cvc: cvc } },
  },
  Response: response,
});

const connectorRejectedCvc = {
  status: 200,
  body: { status: "failed", error_code: "1019" },
};

// 0019: what the service must answer when a saved card is paid with no CVC,
// an empty CVC or a CVC, under `payments.requires_cvv`. A missing CVC must be
// a 4xx, never the 500 HE_00 seen today.
export const pmCvcAtConfirm = {
  // Not sent at all, and sent as an empty string.
  MissingCvcRejected: cvcAtConfirm(null, { status: 400, body: {} }),
  // An empty string is sent on to the connector, which rejects it (1019): a
  // 200 whose payment has failed, unlike a missing CVC.
  EmptyCvcFailsAtConnector: cvcAtConfirm("", connectorRejectedCvc),
};
