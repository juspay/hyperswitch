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

export const pmCreate = {
  // The same card for a different customer is a distinct payment method.
  // Merchant-scoped fingerprint (org flag
  // vaulting.should_generate_merchant_scoped_payment_method_fingerprint): the
  // same card gets the same fingerprint_id even for different customers.
  PmFingerprintFirst: {
    Request: cardPm("persistent", baseCard("4000056655665903")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5903",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: {
      SAVE_AS: "fingerprintPmId",
      FINGERPRINT_SAVE_AS: "cardFingerprintId",
    },
  },
  PmFingerprintSameCardSameCustomer: {
    Request: cardPm("persistent", baseCard("4000056655665903")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5903",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: {
      SAME_PM_AS: "fingerprintPmId",
      FINGERPRINT_SAME_AS: "cardFingerprintId",
    },
  },
  PmFingerprintSameCardOtherCustomer: {
    Request: cardPm("persistent", baseCard("4000056655665903")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5903",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: {
      DIFFERENT_PM_FROM: "fingerprintPmId",
      FINGERPRINT_SAME_AS: "cardFingerprintId",
    },
  },
  PmFingerprintDifferentCard: {
    Request: cardPm("persistent", baseCard("4000056655665911")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5911",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { FINGERPRINT_DIFFERENT_FROM: "cardFingerprintId" },
  },
  // With the flag off the fingerprint is not returned.
  PmFingerprintDisabled: {
    Request: cardPm("persistent", baseCard("4000056655665929")),
    Response: created(
      "persistent",
      { fingerprint_id: null },
      {
        last4_digits: "5929",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: {},
  },
};
