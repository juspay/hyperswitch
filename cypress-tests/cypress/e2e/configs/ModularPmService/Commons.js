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
  PmCreatePersistentMinimal: {
    Request: cardPm(
      "persistent",
      card("5200828282828210", { card_cvc: "123" })
    ),
    Response: created(
      "persistent",
      { billing: null },
      {
        last4_digits: "8210",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Mastercard",
        card_isin: "520082",
        saved_to_locker: true,
      }
    ),
  },
  PmCreatePersistentNoCustomer: {
    Configs: { NO_CUSTOMER: true },
    Request: cardPm(
      "persistent",
      card("4242424242424242", { card_cvc: "123" })
    ),
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_04",
          message: "Missing required param: customer_id",
        },
      },
    },
  },
  PmCreateVolatile: {
    Request: cardPm(
      "volatile",
      card("5105105105105100", {
        card_holder_name: cardHolder,
        card_cvc: "123",
        nick_name: "primary",
      })
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "5100",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Mastercard",
        card_isin: "510510",
        nick_name: "primary",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileGuest: {
    Configs: { NO_CUSTOMER: true },
    Request: cardPm(
      "volatile",
      card("6011111111111117", {
        card_holder_name: cardHolder,
        card_cvc: "123",
      })
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "1117",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Discover",
        card_isin: "601111",
        saved_to_locker: true,
      }
    ),
  },
};
