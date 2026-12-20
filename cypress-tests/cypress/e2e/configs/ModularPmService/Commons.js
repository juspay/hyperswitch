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
  // --- validations (spec 0003) ---
  PmCreateCardNumberNull: {
    Request: cardPm("persistent", baseCard(null)),
    Response: failed(400, "IR_06", "invalid type: null, expected a string"),
  },
  PmCreateCardNumberNumeric: {
    Request: cardPm("persistent", baseCard(4242424242424242)),
    Response: failed(400, "IR_06", "invalid type: integer"),
  },
  PmCreateCardNumberMissing: {
    Request: cardPm(
      "persistent",
      without(baseCard("4242424242424242"), "card_number")
    ),
    Response: failed(400, "IR_06", "missing field `card_number`"),
  },
  PmCreateCardNumberLetters: {
    Request: cardPm("persistent", baseCard("abcd424242424242")),
    Response: failed(400, "IR_06", "invalid character found in card number"),
  },
  PmCreateCardNumberDashes: {
    Request: cardPm("persistent", baseCard("4242-4242-4242-4242")),
    Response: failed(400, "IR_06", "invalid character found in card number"),
  },
  PmCreateCardNumberTooShort: {
    Request: cardPm("persistent", baseCard("400005665566")),
    Response: failed(400, "IR_06", "card number invalid"),
  },
  PmCreateCardNumberTooLong: {
    Request: cardPm("persistent", baseCard("42424242424242420000")),
    Response: failed(400, "IR_06", "invalid card number length"),
  },
  PmCreateExpiryMonthMissing: {
    Request: cardPm(
      "persistent",
      without(baseCard("4242424242424242"), "card_exp_month")
    ),
    Response: failed(400, "IR_06", "missing field `card_exp_month`"),
  },
  PmCreateExpiryMonthZero: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_exp_month: "00" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Month"),
  },
  PmCreateExpiryMonthLetters: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_exp_month: "ab" })
    ),
    Response: failed(400, "IR_07", "Invalid value provided: card_exp_month"),
  },
  PmCreateExpiryMonthNumeric: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_exp_month: 1 })
    ),
    Response: failed(400, "IR_06", "invalid type: integer"),
  },
  PmCreateExpiryYearMissing: {
    Request: cardPm(
      "persistent",
      without(baseCard("4242424242424242"), "card_exp_year")
    ),
    Response: failed(400, "IR_06", "missing field `card_exp_year`"),
  },
  PmCreateExpiryYearThreeDigits: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_exp_year: "203" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmCreateExpiryYearLetters: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_exp_year: "abcd" })
    ),
    Response: failed(400, "IR_07", "Invalid value provided: card_exp_year"),
  },
  PmCreateExpiryYearFarPast: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_exp_year: "1999" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmCreateCardEmptyObject: {
    Request: cardPm("persistent", {}),
    Response: failed(400, "IR_06", "missing field `card_number`"),
  },
  PmCreateCardAsString: {
    Request: cardPm("persistent", "x"),
    Response: failed(400, "IR_06", "expected struct CardDetail"),
  },
  PmCreatePaymentMethodDataNull: {
    Request: { ...validationBase, payment_method_data: null },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmCreatePaymentMethodDataEmptyObject: {
    Request: { ...validationBase, payment_method_data: {} },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmCreatePaymentMethodTypeNull: {
    Request: { ...validationBase, payment_method_type: null },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmCreateStorageTypeNull: {
    Request: { ...validationBase, storage_type: null },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmCreateInvalidSubtype: {
    Request: { ...validationBase, payment_method_subtype: "zzz" },
    Response: failed(400, "IR_06", "unknown variant `zzz`"),
  },
  PmCreateEmptyBody: {
    Request: {},
    Response: failed(400, "IR_06", "missing field `payment_method_type`"),
    Configs: { NO_CUSTOMER: true },
  },
  PmCreateMalformedJson: {
    Request: {},
    Response: failed(400, "IR_06", "key must be a string"),
    Configs: { NO_CUSTOMER: true, RAW_BODY: "{bad" },
  },
  PmCreateHolderNumeric: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { card_holder_name: 123 })
    ),
    Response: failed(400, "IR_06", "invalid type: integer"),
  },
  PmCreateNickNameNumeric: {
    Request: cardPm(
      "persistent",
      baseCard("4242424242424242", { nick_name: 5 })
    ),
    Response: failed(400, "IR_06", "invalid type: integer"),
  },
  PmCreateBillingAsString: {
    Request: { ...validationBase, billing: "x" },
    Response: failed(400, "IR_06", "expected struct Address"),
  },
  PmCreateBillingInvalidCountry: {
    Request: { ...validationBase, billing: { address: { country: "ZZ" } } },
    Response: failed(400, "IR_06", "unknown variant `ZZ`"),
  },
  PmCreateBillingInvalidEmail: {
    Request: { ...validationBase, billing: { email: "not-an-email" } },
    Response: failed(400, "IR_06", "Failed to parse email"),
  },
  PmCreateUnknownCustomer: {
    Request: validationBase,
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "unknown_customer_0000" },
  },
  PmCreateEmptyCustomerId: {
    Request: validationBase,
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "" },
  },
  PmCreateNumericCustomerId: {
    Request: validationBase,
    Response: failed(400, "IR_06", "invalid type: integer"),
    Configs: { CUSTOMER_ID: 123 },
  },
  PmCreateNoApiKey: {
    Request: validationBase,
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { OMIT_API_KEY: true },
  },
  PmCreateInvalidApiKey: {
    Request: validationBase,
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { API_KEY: "invalid_api_key_0000" },
  },
  PmCreateNoProfileId: {
    Request: validationBase,
    Response: failed(422, "IR_06", "Missing header key: `X-Profile-Id`"),
    Configs: { OMIT_PROFILE_ID: true },
  },
  PmCreateInvalidProfileId: {
    Request: validationBase,
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { PROFILE_ID: "pro_nonexistent_0000" },
  },
  PmCreatePublishableKeyAsAuth: {
    Request: validationBase,
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { USE_PUBLISHABLE_KEY: true },
  },
  // payment_method_subtype is optional: the service derives it from the card BIN.
  PmCreateSubtypeOmitted: {
    Request: without(
      cardPm("persistent", baseCard("4000056655665820")),
      "payment_method_subtype"
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5820",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateSubtypeDebit: {
    Request: {
      ...cardPm("persistent", baseCard("4000056655665838")),
      payment_method_subtype: "debit",
    },
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5838",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  // The CVC length is not validated at create time (Amex uses 4 digits).
  PmCreateFourDigitCvc: {
    Request: cardPm(
      "persistent",
      baseCard("4000056655665846", { card_cvc: "1234" })
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5846",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  // Spaces are stripped, while dashes are rejected (inconsistent; see MODULAR_PM_SERVICE_ISSUES.md).
  PmCreateCardNumberWithSpaces: {
    Request: cardPm("persistent", baseCard("4000 0566 5566 5812")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5812",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  // A single-digit month is accepted and stored unpadded (see MODULAR_PM_SERVICE_ISSUES.md).
  PmCreateExpiryMonthSingleDigit: {
    Request: cardPm(
      "persistent",
      baseCard("4000056655665853", { card_exp_month: "1" })
    ),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5853",
        expiry_month: "1",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  // A Luhn-valid card with an unknown BIN is stored as a private-label card; no connector takes it, so it is not paid.
  PmCreateUnknownBin: {
    Request: cardPm("persistent", baseCard("9999999999999995")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "9995",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "PrivateLabel",
        card_isin: "999999",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateDeletedCustomer: {
    Request: cardPm("persistent", baseCard("4000000000000028")),
    Response: failed(400, "IR_11", "Customer has already been redacted"),
  },
  // Customers belong to the merchant, so a card can be saved for one created
  // under another profile.
  PmCreateForOtherProfileCustomer: {
    Request: cardPm(
      "persistent",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};

const player = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
};

export const pmCustomer = {
  // Deleting a customer redacts it; later payment method creates for it fail.
  PmCustomerDelete: {
    Response: { status: 200, body: { customer_deleted: true } },
  },
  // A customer created under another profile of the same merchant.
  PmCustomerOtherProfile: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: {
      REFERENCE_ID_KEY: "otherProfileReferenceId",
      PROFILE_ID_KEY: "otherProfileId",
    },
  },
};
