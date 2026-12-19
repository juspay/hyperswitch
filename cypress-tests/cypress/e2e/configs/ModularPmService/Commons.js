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
const created = (storageType, extraBody = {}, card) => ({
  status: 200,
  body: {
    payment_method_type: "card",
    storage_type: storageType,
    ...extraBody,
    // Card details as returned by the service (captured live on integ,
    // 2026-12-19); merged over any card keys the entry already pins.
    ...(card
      ? {
          payment_method_data: {
            card: { ...extraBody.payment_method_data?.card, ...card },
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

const validationBase = cardPm("persistent", baseCard("4242424242424242"));

export const pmCreate = {
  // --- validations (spec 0003) ---
  PmCreateMissingPaymentMethodType: {
    Request: without(validationBase, "payment_method_type"),
    Response: failed(400, "IR_06", "missing field `payment_method_type`"),
  },
  PmCreateMissingPaymentMethodData: {
    Request: without(validationBase, "payment_method_data"),
    Response: failed(400, "IR_06", "missing field `payment_method_data`"),
  },
  PmCreateMissingStorageType: {
    Request: without(validationBase, "storage_type"),
    Response: failed(400, "IR_06", "missing field `storage_type`"),
  },
  PmCreateInvalidCardNumber: {
    Request: cardPm("persistent", baseCard("4242424242424241")),
    Response: failed(400, "IR_06", "card number invalid"),
  },
  // CVC is an opaque secret at this layer; it is only checked by the
  // connector at payment time, so even a non-numeric CVC is stored.
  PmCreateCvcNotValidated: {
    Request: cardPm(
      "persistent",
      baseCard("4000002500003155", { card_cvc: "abc" })
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "3155",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateInvalidExpiryMonth: {
    Request: cardPm(
      "persistent",
      baseCard("4000000000009995", { card_exp_month: "13" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Month"),
  },
  PmCreateInvalidExpiryYearFormat: {
    Request: cardPm(
      "persistent",
      baseCard("4000000000000069", { card_exp_year: "abcd" })
    ),
    Response: failed(400, "IR_07", "Invalid value provided: card_exp_year"),
  },
  // A valid 2-digit year is accepted as-is; pinned so a future tightening
  // shows up as a deliberate change.
  PmCreateTwoDigitExpiryYear: {
    Request: cardPm(
      "persistent",
      baseCard("4000000000000341", { card_exp_year: "30" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { expiry_year: "30" } },
      },
      {
        last4_digits: "0341",
        expiry_month: "01",
        expiry_year: "30",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateExpiredCard: {
    Request: cardPm(
      "persistent",
      baseCard("4000000000000119", { card_exp_year: "2020" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmCreateInvalidPaymentMethodType: {
    Request: {
      ...cardPm("persistent", baseCard("5555555555554444")),
      payment_method_type: "invalid_type",
    },
    Response: failed(400, "IR_06", "unknown variant `invalid_type`"),
  },
  PmCreateInvalidStorageType: {
    Request: cardPm("invalid", baseCard("5555555555554444")),
    Response: failed(
      400,
      "IR_06",
      "unknown variant `invalid`, expected `volatile` or `persistent`"
    ),
  },
  PmCreatePaymentMethodDataMismatch: {
    Request: {
      ...cardPm("persistent", baseCard("2223003122003222")),
      payment_method_type: "wallet",
    },
    Response: failed(422, "IR_06", "Invalid 'payment_method_type' provided"),
  },
  PmCreateVolatileCardAllowed: {
    Request: cardPm("volatile", baseCard("4000000000000010")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0010",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  // The volatile path only allows card, bank debit and decrypted wallets; an
  // undecrypted Apple Pay body is refused for the missing certificate.
  PmCreateVolatileWallet: {
    Request: {
      payment_method_type: "wallet",
      payment_method_subtype: "apple_pay",
      storage_type: "volatile",
      payment_method_data: {
        wallet: {
          apple_pay: {
            payment_data: "dummy_apple_pay_token",
            payment_method: {
              display_name: "Visa 1234",
              network: "visa",
              type: "debit",
            },
            transaction_identifier: "dummy_txn_id",
          },
        },
      },
    },
    Response: failed(
      422,
      "IR_06",
      "No Apple Pay certificate is configured for the profile or merchant"
    ),
  },
  PmCreateDeletedCustomer: {
    Request: cardPm("persistent", baseCard("4000000000000028")),
    Response: failed(400, "IR_11", "Customer has already been redacted"),
  },
};

export const pmCustomer = {
  // Deleting a customer redacts it; later payment method creates for it fail.
  PmCustomerDelete: {
    Response: { status: 200, body: { customer_deleted: true } },
  },
};
