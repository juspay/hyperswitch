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

const without = (obj, key) => {
  const copy = { ...obj };
  delete copy[key];
  return copy;
};

export const pmCreate = {
  // --- duplicate card handling (spec 0004) ---
  // Same card + same customer resolves to the existing payment method; the
  // entries below share one card on purpose and chain through globalState ids.
  PmDuplicateFirst: {
    Request: cardPm("persistent", baseCard("4242424242424242")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "duplicatePmId" },
  },
  PmDuplicateSame: {
    Request: cardPm("persistent", baseCard("4242424242424242")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        saved_to_locker: true,
      }
    ),
    Configs: { SAME_PM_AS: "duplicatePmId" },
  },
  PmDuplicateWithoutCvc: {
    Request: cardPm(
      "persistent",
      without(baseCard("4242424242424242"), "card_cvc")
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        saved_to_locker: true,
      }
    ),
    Configs: { SAME_PM_AS: "duplicatePmId" },
  },
  // Changed holder name / nickname on a duplicate create keeps the PM id but
  // replaces the locker record with the new details.
  PmDuplicateUpdatedHolderAndNickName: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", {
        card_holder_name: "Updated Holder",
        nick_name: "updated-nickname",
      })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: {
          card: {
            card_holder_name: "Updated Holder",
            nick_name: "updated-nickname",
          },
        },
      },
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Updated Holder",
        card_network: "Visa",
        card_isin: "424242",
        nick_name: "updated-nickname",
        saved_to_locker: true,
      }
    ),
    Configs: { SAME_PM_AS: "duplicatePmId" },
  },
  // Billing sent on a duplicate-create resolve is not echoed back (null).
  PmDuplicateWithBilling: {
    Request: cardPm("persistent", baseCard("4242424242424242"), {
      billing: {
        address: {
          line1: "1467",
          city: "San Francisco",
          state: "California",
          zip: "94122",
          country: "US",
          first_name: "Venkata",
          last_name: "Karthik",
        },
      },
    }),
    Response: created(
      "persistent",
      { billing: null },
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        nick_name: "updated-nickname",
        saved_to_locker: true,
      }
    ),
    Configs: { SAME_PM_AS: "duplicatePmId" },
  },
  // After the payment method was paid with it is Active, so a duplicate create
  // resolves to it unchanged (payment_methods.rs, PaymentMethodResolution::Get):
  // the card holder name is not updated, and the response echoes the billing
  // sent in this request without storing it. Before any payment the same
  // request updates the PM (PmDuplicateUpdatedHolderAndNickName) and billing is
  // not echoed (PmDuplicateWithBilling).
  PmDuplicateAfterPayment: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_holder_name: "Post Payment Holder" }),
      {
        billing: {
          address: {
            line1: "1467",
            city: "San Francisco",
            country: "US",
            first_name: "Venkata",
            last_name: "Karthik",
          },
        },
      }
    ),
    Response: created(
      "persistent",
      {
        billing: {
          address: {
            line1: "1467",
            city: "San Francisco",
            country: "US",
            first_name: "Venkata",
            last_name: "Karthik",
          },
        },
      },
      { last4_digits: "4242", card_holder_name: "Venkata Karthik" }
    ),
    Configs: { SAME_PM_AS: "duplicatePmId" },
  },
  PmDuplicateDistinctCard: {
    Request: cardPm("persistent", baseCard("4000056655665564")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5564",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { DIFFERENT_PM_FROM: "duplicatePmId" },
  },
  PmDeleteDuplicate: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "duplicatePmId" },
  },
  // After a soft-delete, creating the same card yields a fresh payment method.
  PmDuplicateRecreatedAfterDelete: {
    Request: cardPm("persistent", baseCard("4242424242424242")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        saved_to_locker: true,
      }
    ),
    Configs: { DIFFERENT_PM_FROM: "duplicatePmId", SAVE_AS: "recreatedPmId" },
  },
  PmDuplicateResolvesToRecreated: {
    Request: cardPm("persistent", baseCard("4242424242424242")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        saved_to_locker: true,
      }
    ),
    Configs: { SAME_PM_AS: "recreatedPmId" },
  },
  PmDeleteRecreated: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "recreatedPmId" },
  },
  PmDuplicateRecreatedAgain: {
    Request: cardPm("persistent", baseCard("4242424242424242")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        saved_to_locker: true,
      }
    ),
    Configs: { DIFFERENT_PM_FROM: "recreatedPmId", SAVE_AS: "recreatedPmId" },
  },
  // The same card for a different customer is a distinct payment method.
  PmDuplicateOtherCustomer: {
    Request: cardPm("persistent", baseCard("4242424242424242")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4242",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "424242",
        saved_to_locker: true,
      }
    ),
    Configs: { DIFFERENT_PM_FROM: "recreatedPmId" },
  },
};
