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

const deserializeError = (message) =>
  failed(400, "IR_06", `Json deserialize error: ${message}`);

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

// 0028: billing on a saved card against the billing on the payment. The saved
// card carries fullBilling (San Francisco); the payment sends another address.
const toronto = {
  address: {
    line1: "1027 Sunset Dr",
    city: "Toronto",
    state: "ON",
    zip: "M5H2N2",
    country: "CA",
    first_name: "Venkata",
    last_name: "Karthik",
  },
  email: "venkata.karthik@example.com",
};
const savedBillingCard = (number) =>
  cardPm("persistent", baseCard(number, { card_holder_name: cardHolder }), {
    billing: fullBilling,
  });
const without = (obj, key) => {
  const copy = { ...obj };
  delete copy[key];
  return copy;
};

const validationBase = cardPm("persistent", baseCard("4242424242424242"));

export const pmCreate = {
  // Customers belong to the merchant, so a card can be saved for one created
  // under another profile.
  PmCreateForOtherProfileCustomer: {
    Request: cardPm(
      "persistent",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  // 0018: a saved card with a CVC, paid with a wrong CVC, then saved again with
  // its CVC: the duplicate is the same payment method and the CVC is stored
  // again.
  PmCreateSavedForWrongCvc: {
    Request: cardPm("persistent", baseCard("4000056655672008")),
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { SAVE_AS: "wrongCvcPmId" },
  },
  PmCreateSavedForWrongCvcAgain: {
    Request: cardPm("persistent", baseCard("4000056655672008")),
    Response: {
      status: 200,
      body: { card_cvc_token_storage: { is_stored: true } },
    },
    Configs: { SAME_PM_AS: "wrongCvcPmId" },
  },
  // Saved card for the refund tests. The card itself comes from the
  // connector's own config (card_pm.No3DSAutoCapture), like the legacy refund
  // specs, so the spec fills it in at run time.
  PmCreateRefund: {
    Request: cardPm("persistent", {}),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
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
      card("4000056655665515", { card_cvc: "123" })
    ),
    Response: created(
      "persistent",
      { billing: null },
      {
        last4_digits: "5515",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400005",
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
  PmCreateNoBilling: {
    Request: cardPm(
      "persistent",
      card("4111111111111111", {
        card_holder_name: cardHolder,
        card_cvc: "123",
      })
    ),
    Response: created(
      "persistent",
      { billing: null },
      {
        last4_digits: "1111",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "411111",
        saved_to_locker: true,
      }
    ),
  },
  PmCreatePartialBilling: {
    Request: cardPm(
      "persistent",
      card("4000056655665804", {
        card_holder_name: cardHolder,
        card_cvc: "123",
      }),
      { billing: { address: { city: "San Francisco", country: "US" } } }
    ),
    Response: created(
      "persistent",
      {
        billing: {
          address: {
            city: "San Francisco",
            country: "US",
            line1: null,
            zip: null,
          },
        },
      },
      {
        last4_digits: "5804",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNetworkTokenization: {
    Request: cardPm(
      "persistent",
      card("4000056655665523", {
        card_holder_name: cardHolder,
        card_cvc: "123",
        nick_name: "nt-card",
      }),
      { network_tokenization: { enable: "Enable" } }
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { nick_name: "nt-card" } },
      },
      {
        last4_digits: "5523",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        nick_name: "nt-card",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoHolderName: {
    Request: cardPm(
      "persistent",
      card("4000056655665531", { card_cvc: "123" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: null } },
      },
      {
        last4_digits: "5531",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400005",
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
  PmCreateNickNameWithoutHolderName: {
    Request: cardPm(
      "persistent",
      card("4000000000000002", { card_cvc: "123", nick_name: "primary" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: {
          card: { card_holder_name: null, nick_name: "primary" },
        },
      },
      {
        last4_digits: "0002",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400000",
        nick_name: "primary",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateEmptyHolderName: {
    Request: cardPm(
      "persistent",
      card("4000056655665705", { card_holder_name: "", card_cvc: "123" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: "" } },
      },
      {
        last4_digits: "5705",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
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
  // Source payment method for the MIT payments in spec 0006.
  PmCreateMitSource: {
    Request: cardPm("persistent", baseCard("4000056655665861")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5861",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitPaymentMethodId" },
  },
  PmCreateOtherCustomersPm: {
    Request: cardPm("persistent", baseCard("4000056655665945")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5945",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "otherCustomersPmId" },
  },
  // Saved cards for the setup_future_usage override spec (0022); one per phase
  // so a phase never reuses what an earlier one stored on the payment method.
  PmCreateMitOverrideOff: {
    Request: cardPm("persistent", baseCard("4000056655665960")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5960",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitOverrideOffPmId" },
  },
  PmCreateMitOverrideOn: {
    Request: cardPm("persistent", baseCard("4000056655665978")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5978",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitOverrideOnPmId" },
  },
  PmCreateMitOverrideRestored: {
    Request: cardPm("persistent", baseCard("4000056655665986")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "5986",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mitOverrideRestoredPmId" },
  },
  PmCreateMitSourceToDelete: {
    Request: cardPm("persistent", baseCard("5555555555554444")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "4444",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Mastercard",
        card_isin: "555555",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "deletedMitPaymentMethodId" },
  },
  // Source payment method for the mandate-establishing payment in spec 0008.
  // Mastercard source card for 0015 and 0017: the zero-auth CIT is known to
  // work with it. Persistent, volatile, and volatile for a guest (no customer;
  // the spec sets `NO_CUSTOMER` through its entry).
  PmCreateMastercardGuestVolatile: {
    Request: cardPm(
      "volatile",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "volatile" } },
    Configs: { NO_CUSTOMER: true },
  },
  PmCreateMastercardVolatile: {
    Request: cardPm(
      "volatile",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "volatile" } },
  },
  PmCreateMastercardPersistent: {
    Request: cardPm(
      "persistent",
      baseCard("5555555555554444", { card_cvc: "123" })
    ),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  // Saved cards with billing, one per payment in 0028 (a card is paid once).
  PmCreateBillingSavedA: {
    Request: savedBillingCard("4000056655670101"),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateBillingSavedB: {
    Request: savedBillingCard("4000056655670200"),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateBillingSavedC: {
    Request: savedBillingCard("4000056655670507"),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateBillingSavedD: {
    Request: savedBillingCard("4000056655670606"),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateMandateSource: {
    Request: cardPm("persistent", baseCard("4000000000000077")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "0077",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "mandatePaymentMethodId" },
  },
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
  // --- volatile storage (spec 0011) ---
  PmCreateVolatileNoBilling: {
    Request: cardPm("volatile", baseCard("4000000001000019")),
    Response: created(
      "volatile",
      { billing: null },
      {
        last4_digits: "0019",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatilePartialBilling: {
    Request: cardPm("volatile", baseCard("4000000001000027"), {
      billing: { address: { city: "San Francisco", country: "US" } },
    }),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0027",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileMinimal: {
    Request: cardPm(
      "volatile",
      without(baseCard("4000000001000035"), "card_holder_name")
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0035",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileNoCvcNoHolderName: {
    Request: cardPm(
      "volatile",
      without(
        without(baseCard("4000000001000050"), "card_holder_name"),
        "card_cvc"
      )
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0050",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileNickNameWithoutHolderName: {
    Request: cardPm(
      "volatile",
      without(
        baseCard("4000000001000068", { nick_name: "volatile-nick" }),
        "card_holder_name"
      )
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0068",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400000",
        nick_name: "volatile-nick",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileEmptyHolderName: {
    Request: cardPm(
      "volatile",
      baseCard("4000000001000076", { card_holder_name: "" })
    ),
    Response: created(
      "volatile",
      {
        payment_method_data: { card: { card_holder_name: "" } },
      },
      {
        last4_digits: "0076",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileNetworkTokenization: {
    Request: cardPm("volatile", baseCard("4000000001000084"), {
      network_tokenization: { enable: "Enable" },
    }),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0084",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileDuplicateFirst: {
    Request: cardPm("volatile", baseCard("4000000001000092")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0092",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "volatilePmId" },
  },
  PmCreateVolatileDuplicateSecond: {
    Request: cardPm("volatile", baseCard("4000000001000092")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0092",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
    Configs: { DIFFERENT_PM_FROM: "volatilePmId" },
  },
  PmCreatePersistentForVolatileDuplicate: {
    Request: cardPm("persistent", baseCard("4000000001000100")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "0100",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "persistentPmId" },
  },
  PmCreateVolatileAfterPersistentSameCard: {
    Request: cardPm("volatile", baseCard("4000000001000100")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0100",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
    Configs: { DIFFERENT_PM_FROM: "persistentPmId" },
  },
  PmCreateVolatileLifecycle: {
    Request: cardPm("volatile", baseCard("4000000001000118")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0118",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400000",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "volatileLifecyclePmId" },
  },
  PmCreateVolatileFor3dsAndMandate: {
    Request: cardPm(
      "volatile",
      baseCard("4000027891380961", {
        card_exp_month: "10",
        card_holder_name: "CL-BRW1",
      })
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0961",
        expiry_month: "10",
        expiry_year: "2030",
        card_holder_name: "CL-BRW1",
        card_network: "Visa",
        card_isin: "400002",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "volatileMandatePmId" },
  },
  // --- Volatile variations (0011) ---
  PmCreateVolatileMastercard: {
    Request: cardPm("volatile", baseCard("5200828282828210")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "8210",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Mastercard",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileAmex: {
    Request: cardPm(
      "volatile",
      baseCard("371449635398431", { card_cvc: "1234" })
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "8431",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "AmericanExpress",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileHolderAndNickName: {
    Request: cardPm(
      "volatile",
      baseCard("4000056655680100", { nick_name: "my card" })
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0100",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        nick_name: "my card",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileDebitSubtype: {
    Request: {
      ...cardPm("volatile", baseCard("4000056655680209")),
      payment_method_subtype: "debit",
    },
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0209",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
  },
  // Paid twice by pm id (second payment is the known 500).
  PmCreateVolatileForSecondPayment: {
    Request: cardPm("volatile", baseCard("4000056655680308")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0308",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "volatileTwicePmId" },
  },
  // Volatile card saved without a CVC.
  PmCreateVolatileNoCvcForPayment: {
    Request: cardPm(
      "volatile",
      without(baseCard("4000056655680407"), "card_cvc")
    ),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "0407",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
    Configs: { SAVE_AS: "volatileNoCvcPmId" },
  },
  // Volatile failures
  PmCreateVolatileCardNumberMissing: {
    Request: cardPm(
      "volatile",
      without(baseCard("4000056655680506"), "card_number")
    ),
    Response: failed(
      400,
      "IR_06",
      "Json deserialize error: missing field `card_number`"
    ),
  },
  PmCreateVolatileInvalidSubtype: {
    Request: {
      ...cardPm("volatile", baseCard("4000056655680605")),
      payment_method_subtype: "zzz",
    },
    Response: failed(
      400,
      "IR_06",
      "Json deserialize error: unknown variant `zzz`"
    ),
  },
  PmCreateVolatileNoApiKey: {
    Request: cardPm("volatile", baseCard("4000056655680704")),
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { OMIT_API_KEY: true },
  },
  PmCreateVolatileInvalidProfileId: {
    Request: cardPm("volatile", baseCard("4000056655680803")),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { PROFILE_ID: "pro_nonexistent" },
  },
  // Same known gap as the expiry month: volatile skips expiry validation, so a
  // three digit year is accepted (persistent answers 400 IR_16).
  PmCreateVolatileExpiryYearThreeDigits: {
    Request: cardPm(
      "volatile",
      baseCard("4000056655680902", { card_exp_year: "203" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  // --- Fingerprint with volatile storage (0026, own merchant) ---
  PmCreateVolatileFingerprintFirst: {
    Request: cardPm("volatile", baseCard("4000056655681009")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "1009",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
    Configs: { FINGERPRINT_SAVE_AS: "volatileFingerprint" },
  },
  PmCreatePersistentFingerprintSameCard: {
    Request: cardPm("persistent", baseCard("4000056655681009")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "1009",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
    Configs: { FINGERPRINT_SAME_AS: "volatileFingerprint" },
  },
  PmCreateVolatileFingerprintDifferentCard: {
    Request: cardPm("volatile", baseCard("4000056655681108")),
    Response: created(
      "volatile",
      {},
      {
        last4_digits: "1108",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
    Configs: { FINGERPRINT_DIFFERENT_FROM: "volatileFingerprint" },
  },
  PmCreateVolatileFingerprintDisabled: {
    Request: cardPm("volatile", baseCard("4000056655681207")),
    Response: created(
      "volatile",
      { fingerprint_id: null },
      {
        last4_digits: "1207",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
  },
  // PayThenVault only changes how sessions store a card; a direct persistent
  // create stays persistent.
  PmCreatePersistentUnderPayThenVault: {
    Request: cardPm("persistent", baseCard("4000056655681306")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "1306",
        expiry_month: "01",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateVolatileInvalidCardNumber: {
    Request: cardPm("volatile", baseCard("4242424242424241")),
    Response: failed(400, "IR_06", "card number invalid"),
  },
  PmCreateVolatileInvalidExpiryMonth: {
    Request: cardPm(
      "volatile",
      baseCard("4000000001000126", { card_exp_month: "13" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Month"),
  },
  PmCreateVolatileExpiredCard: {
    Request: cardPm(
      "volatile",
      baseCard("4000000001000134", { card_exp_year: "2020" })
    ),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmCreateVolatileDataMismatch: {
    Request: {
      ...cardPm("volatile", baseCard("4000000001000142")),
      payment_method_type: "wallet",
    },
    Response: failed(422, "IR_06", "Invalid 'payment_method_type' provided"),
  },
  PmCreateVolatileUnknownCustomer: {
    Request: cardPm("volatile", baseCard("4000000001000159")),
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "0a_cus_does_not_exist_0000000000000000" },
  },
  PmCreateDeletedCustomer: {
    Request: cardPm("persistent", baseCard("4000000000000028")),
    Response: failed(400, "IR_11", "Customer has already been redacted"),
  },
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
  PmSessionStorageTypeMissing: {
    Request: { keep_alive: true },
    Response: failed(400, "IR_06", "missing field `storage_type`"),
  },
  PmSessionStorageTypeInvalid: {
    Request: { storage_type: "zzz", keep_alive: true },
    Response: failed(400, "IR_06", "unknown variant `zzz`"),
  },
  PmSessionStorageTypeNull: {
    Request: { storage_type: null, keep_alive: true },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmSessionStorageTypeNumeric: {
    Request: { storage_type: 1, keep_alive: true },
    Response: failed(400, "IR_06", "expected value"),
  },
  PmSessionKeepAliveString: {
    Request: { storage_type: "persistent", keep_alive: "yes" },
    Response: failed(400, "IR_06", "expected a boolean"),
  },
  PmSessionUnknownCustomer: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "unknown_customer_0000" },
  },
  PmSessionEmptyCustomerId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "" },
  },
  PmSessionNumericCustomerId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(400, "IR_06", "invalid type: integer"),
    Configs: { CUSTOMER_ID: 123 },
  },
  PmSessionBillingString: {
    Request: { storage_type: "persistent", keep_alive: true, billing: "x" },
    Response: failed(400, "IR_06", "expected struct Address"),
  },
  PmSessionBillingInvalidCountry: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      billing: { address: { country: "ZZ" } },
    },
    Response: failed(400, "IR_06", "unknown variant `ZZ`"),
  },
  PmSessionBillingInvalidEmail: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      billing: { email: "not-an-email" },
    },
    Response: failed(400, "IR_06", "Failed to parse email"),
  },
  PmSessionNetworkTokenizationString: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      network_tokenization: "x",
    },
    Response: failed(400, "IR_06", "expected struct NetworkTokenization"),
  },
  PmSessionInvalidReturnUrl: {
    Request: {
      storage_type: "persistent",
      keep_alive: true,
      return_url: "not a url",
    },
    Response: failed(400, "IR_06", "relative URL without a base"),
  },
  PmSessionNegativeExpiresIn: {
    Request: { storage_type: "persistent", keep_alive: true, expires_in: -5 },
    Response: failed(400, "IR_06", "expected u32"),
  },
  PmSessionEmptyBody: {
    Request: {},
    Response: failed(400, "IR_06", "missing field `storage_type`"),
    Configs: { NO_CUSTOMER: true },
  },
  PmSessionMalformedJson: {
    Request: {},
    Response: failed(400, "IR_06", "key must be a string"),
    Configs: { NO_CUSTOMER: true, RAW_BODY: "{bad" },
  },
  PmSessionNoApiKey: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { OMIT_API_KEY: true },
  },
  PmSessionInvalidApiKey: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { API_KEY: "invalid_api_key_0000" },
  },
  PmSessionNoProfileId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(422, "IR_06", "Missing header key: `X-Profile-Id`"),
    Configs: { OMIT_PROFILE_ID: true },
  },
  PmSessionInvalidProfileId: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { PROFILE_ID: "pro_nonexistent_0000" },
  },
  PmSessionPublishableKeyAsAuth: {
    Request: { storage_type: "persistent", keep_alive: true },
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { USE_PUBLISHABLE_KEY: true },
  },
  PmSessionKeepAliveNull: {
    Request: { storage_type: "persistent", keep_alive: null },
    Response: { status: 200, body: { storage_type: "persistent" } },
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
  // tokenization_data: a customer session with it gets an associated token id at
  // confirm; a guest session, or one without it, does not.
  PmSessionGuestWithTokenizationData: {
    Request: {
      storage_type: "volatile",
      tokenization_data: { reference: "sg-qa-guest" },
    },
    Response: { status: 200, body: {} },
    Configs: { NO_CUSTOMER: true },
  },
  PmSessionVolatileNoTokenizationData: {
    Request: { storage_type: "volatile" },
    Response: {
      status: 200,
      body: { storage_type: "volatile", tokenization_data: null },
    },
  },
  PmSessionVolatileWithTokenizationData: {
    Request: {
      storage_type: "volatile",
      tokenization_data: { reference: "sg-qa-token" },
    },
    Response: {
      status: 200,
      body: { tokenization_data: { reference: "sg-qa-token" } },
    },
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

// A session-confirm request for a Luhn-valid Visa; `overrides` changes card
// fields, `without` removes one.
const confirmRequest = (overrides = {}, removed = []) => {
  const request = confirmCard("4000056655665796", cardHolder, "123");
  Object.assign(request.payment_method_data.card, overrides);
  removed.forEach((key) => delete request.payment_method_data.card[key]);
  return request;
};

export const pmSessionConfirm = {
  PmSessionConfirmWrongClientSecret: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { CLIENT_SECRET: "wrong_client_secret" },
  },
  PmSessionConfirmWrongPublishableKey: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { PUBLISHABLE_KEY: "pk_wrong_0000" },
  },
  PmSessionConfirmApiKeyAsAuth: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { USE_API_KEY: true },
  },
  PmSessionConfirmNoAuth: {
    Request: confirmRequest(),
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { NO_AUTH: true },
  },
  PmSessionConfirmUnknownSession: {
    Request: confirmRequest(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { SESSION_ID: "0a_pms_00000000000000000000000000000000" },
  },
  PmSessionConfirmMissingPaymentMethodData: {
    Request: { payment_method_type: "card", payment_method_subtype: "credit" },
    Response: failed(400, "IR_06", "missing field `payment_method_data`"),
  },
  PmSessionConfirmMissingPaymentMethodType: {
    Request: without(confirmRequest(), "payment_method_type"),
    Response: failed(400, "IR_06", "missing field `payment_method_type`"),
  },
  PmSessionConfirmEmptyBody: {
    Request: {},
    Response: failed(400, "IR_06", "missing field `payment_method_type`"),
  },
  PmSessionConfirmInvalidCardNumber: {
    Request: confirmRequest({ card_number: "4000056655665797" }),
    Response: failed(400, "IR_06", "card number invalid"),
  },
  PmSessionConfirmCardNumberMissing: {
    Request: confirmRequest({}, ["card_number"]),
    Response: failed(400, "IR_06", "missing field `card_number`"),
  },
  PmSessionConfirmExpiryMonthInvalid: {
    Request: confirmRequest({ card_exp_month: "13" }),
    Response: failed(400, "IR_16", "Invalid Expiry Month"),
  },
  PmSessionConfirmExpiryYearPast: {
    Request: confirmRequest({ card_exp_year: "1999" }),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmSessionConfirmExpiredCard: {
    Request: confirmRequest({ card_exp_year: "2020" }),
    Response: failed(400, "IR_16", "Invalid Expiry Year"),
  },
  PmSessionConfirmCustomerAcceptanceString: {
    Request: { ...confirmRequest(), customer_acceptance: "x" },
    Response: failed(400, "IR_06", "expected struct CustomerAcceptance"),
  },
  // A second card confirmed into the same session is accepted and gets its own token.
  PmSessionConfirmSecondCard: {
    Request: {
      ...confirmCard("4000056655665804", cardHolder, "123"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "5804", cardHolder, "01"),
  },
  PmSessionConfirmBillingFullPersistent: {
    Request: {
      payment_method_data: {
        card: {
          card_number: "4111111110020016",
          card_exp_month: "01",
          card_exp_year: "2030",
          card_holder_name: cardHolder,
          card_cvc: "100",
          billing: {
            address: {
              line1: "1027 Sunset Dr",
              city: "Toronto",
              state: "ON",
              zip: "M5H2N2",
              country: "CA",
              first_name: "Joseph",
              last_name: "Doe",
            },
          },
        },
      },
      payment_method_type: "card",
      payment_method_subtype: "credit",
      customer_acceptance: customerAcceptance,
    },
    Response: {
      status: 200,
      body: {
        storage_type: "persistent",
        payment_method_data: {
          card: {
            last4_digits: "0016",
            expiry_month: "01",
            expiry_year: "2030",
            card_holder_name: cardHolder,
            saved_to_locker: true,
          },
        },
      },
    },
  },
  PmSessionConfirmBillingPartialPersistent: {
    Request: {
      payment_method_data: {
        card: {
          card_number: "4111111110020024",
          card_exp_month: "01",
          card_exp_year: "2030",
          card_holder_name: cardHolder,
          card_cvc: "100",
          billing: { address: { country: "CA", zip: "M5H2N2" } },
        },
      },
      payment_method_type: "card",
      payment_method_subtype: "credit",
      customer_acceptance: customerAcceptance,
    },
    Response: {
      status: 200,
      body: {
        storage_type: "persistent",
        payment_method_data: {
          card: {
            last4_digits: "0024",
            expiry_month: "01",
            expiry_year: "2030",
            card_holder_name: cardHolder,
            saved_to_locker: true,
          },
        },
      },
    },
  },
  PmSessionConfirmBillingNonePersistent: {
    Request: {
      payment_method_data: {
        card: {
          card_number: "4111111110020032",
          card_exp_month: "01",
          card_exp_year: "2030",
          card_holder_name: cardHolder,
          card_cvc: "100",
        },
      },
      payment_method_type: "card",
      payment_method_subtype: "credit",
      customer_acceptance: customerAcceptance,
    },
    Response: {
      status: 200,
      body: {
        storage_type: "persistent",
        payment_method_data: {
          card: {
            last4_digits: "0032",
            expiry_month: "01",
            expiry_year: "2030",
            card_holder_name: cardHolder,
            saved_to_locker: true,
          },
        },
      },
    },
  },
  PmSessionConfirmBillingFullVolatile: {
    Request: {
      payment_method_data: {
        card: {
          card_number: "4111111110020040",
          card_exp_month: "01",
          card_exp_year: "2030",
          card_holder_name: cardHolder,
          card_cvc: "100",
          billing: {
            address: {
              line1: "1027 Sunset Dr",
              city: "Toronto",
              state: "ON",
              zip: "M5H2N2",
              country: "CA",
              first_name: "Joseph",
              last_name: "Doe",
            },
          },
        },
      },
      payment_method_type: "card",
      payment_method_subtype: "credit",
    },
    Response: {
      status: 200,
      body: {
        storage_type: "volatile",
        payment_method_data: {
          card: {
            last4_digits: "0040",
            expiry_month: "01",
            expiry_year: "2030",
            card_holder_name: cardHolder,
            saved_to_locker: true,
          },
        },
      },
    },
  },
  PmSessionConfirmBillingPartialVolatile: {
    Request: {
      payment_method_data: {
        card: {
          card_number: "4111111110020057",
          card_exp_month: "01",
          card_exp_year: "2030",
          card_holder_name: cardHolder,
          card_cvc: "100",
          billing: { address: { country: "CA", zip: "M5H2N2" } },
        },
      },
      payment_method_type: "card",
      payment_method_subtype: "credit",
    },
    Response: {
      status: 200,
      body: {
        storage_type: "volatile",
        payment_method_data: {
          card: {
            last4_digits: "0057",
            expiry_month: "01",
            expiry_year: "2030",
            card_holder_name: cardHolder,
            saved_to_locker: true,
          },
        },
      },
    },
  },
  PmSessionConfirmBillingNoneVolatile: {
    Request: {
      payment_method_data: {
        card: {
          card_number: "4111111110020065",
          card_exp_month: "01",
          card_exp_year: "2030",
          card_holder_name: cardHolder,
          card_cvc: "100",
        },
      },
      payment_method_type: "card",
      payment_method_subtype: "credit",
    },
    Response: {
      status: 200,
      body: {
        storage_type: "volatile",
        payment_method_data: {
          card: {
            last4_digits: "0065",
            expiry_month: "01",
            expiry_year: "2030",
            card_holder_name: cardHolder,
            saved_to_locker: true,
          },
        },
      },
    },
  },

  // With customer_acceptance the persistent storage request is honoured.
  PmSessionConfirmNoAssociatedToken: {
    Request: confirmRequest(),
    Response: { status: 200, body: { associated_token_id: null } },
  },
  PmSessionConfirmAssociatedToken: {
    Request: confirmRequest(),
    Response: { status: 200, body: {} },
    Configs: { EXPECT_ASSOCIATED_TOKEN: true },
  },
  PmSessionConfirmWithAcceptance: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "4242"),
  },
  PmSessionConfirm3dsChallenge: {
    Request: {
      ...confirmCard("4000027891380961", "CL-BRW1", "123", "10"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "0961", "CL-BRW1", "10"),
  },
  // Pay-then-vault: the PM is created volatile at confirm whatever storage
  // the session asked for, so only the token is pinned here.
  PmSessionConfirmPayThenVaultWithAcceptance: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  PmSessionConfirmPayThenVaultWithoutAcceptance: {
    Request: confirmCard("4111111111111111"),
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // --- PayThenVault promotion variations (0010). Each uses its own card so a
  // duplicate cannot resolve to a payment method promoted earlier. ---
  // Acceptance on the session only: the payment must carry it too.
  PmSessionConfirmPayThenVaultAcceptanceOnSessionOnly: {
    Request: {
      ...confirmCard("4000056655670101"),
      customer_acceptance: customerAcceptance,
    },
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // No acceptance on the session; the payment supplies it.
  PmSessionConfirmPayThenVaultAcceptanceOnPaymentOnly: {
    Request: confirmCard("4000056655670200"),
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // Manual capture payment with acceptance.
  PmSessionConfirmPayThenVaultForManualCapture: {
    Request: confirmCard("4000056655670507"),
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // VaultThenPay: the payment method is stored as asked at confirm.
  PmSessionConfirmVaultThenPayWithAcceptance: {
    Request: {
      ...confirmCard("4000056655670309"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("persistent", "0309"),
  },
  PmSessionConfirmVaultThenPayWithoutAcceptance: {
    Request: confirmCard("4000056655670408"),
    Response: confirmed("volatile", "0408"),
  },
  PmSessionConfirmPayThenVaultRestored: {
    Request: {
      ...confirmCard("4000056655670606"),
      customer_acceptance: customerAcceptance,
    },
    Response: {
      status: 200,
      body: {
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  // A volatile session stays volatile even with customer_acceptance.
  PmSessionConfirmVolatileSession: {
    Request: {
      ...confirmCard("4242424242424242"),
      customer_acceptance: customerAcceptance,
    },
    Response: confirmed("volatile", "4242"),
  },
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
  PmSessionConfirmWithoutAcceptance: {
    Request: confirmCard("5555555555554444"),
    Response: confirmed("volatile", "4444"),
  },
};

const mitPayment = {
  amount: 200,
  currency: "USD",
  confirm: true,
  capture_method: "automatic",
  authentication_type: "no_three_ds",
  payment_method: "card",
};

// Payment that establishes a mandate on a saved payment method.
// The payment that establishes a mandate must carry a billing address
// (400 IR_04 "Missing required param: billing" without it).
// Some connectors require browser_info on the payment that sets up the mandate
// (400 IR_04 "Missing required param: browser_info" without it); v1's
// create-mandate-cit.json fixture carries the same block.
const browserInfo = {
  ip_address: "129.0.0.1",
  user_agent:
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
  accept_header:
    "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/apng,*/*;q=0.8",
  language: "en-US",
  color_depth: 32,
  screen_height: 1117,
  screen_width: 1728,
  time_zone: -330,
  java_enabled: true,
  java_script_enabled: true,
};

const citRequest = {
  ...mitPayment,
  billing: fullBilling,
  browser_info: browserInfo,
  setup_future_usage: "off_session",
  payment_method_data: { card_token: { card_cvc: "100" } },
  mandate_data: {
    customer_acceptance: {
      acceptance_type: "offline",
      accepted_at: "1963-05-03T04:07:52.723Z",
      online: { ip_address: "127.0.0.1", user_agent: "cypress-test" },
    },
    mandate_type: { single_use: { amount: 200, currency: "USD" } },
  },
};

// Payment for a saved non-card method: no payment_method is sent, the saved
// method is referenced by the payment token.
const nonCardPayment = (confirm) => ({
  amount: 200,
  currency: "USD",
  confirm,
  capture_method: "automatic",
  authentication_type: "no_three_ds",
  billing: fullBilling,
});

// Zero-auth CIT: amount 0 with setup_future_usage and customer_acceptance. It
// carries billing and browser_info like any payment that sets up a mandate.
const zeroAuthCit = {
  ...mitPayment,
  amount: 0,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  setup_future_usage: "off_session",
  payment_method_data: { card_token: { card_cvc: "100" } },
  customer_acceptance: customerAcceptance,
};

// A MIT by pm id carries billing, browser_info and return_url too; without
// them the request is rejected for that instead of what an entry tests.
const mitByPmId = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  off_session: true,
};

// Fields every payment on a saved card needs besides the amount and currency.
const volatilePayment = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "100" } },
};

// With the flag on and a request billing that has an address, the saved billing
// is not used: the payment keeps the request's billing at the top level and
// payment_method_data carries none.
const pmBillingReplaced = (city) => ({
  status: 200,
  body: {
    status: "succeeded",
    billing: { address: { city } },
    payment_method_data: { billing: null },
  },
});

const pmBillingIs = (city) => ({
  status: 200,
  body: {
    status: "succeeded",
    payment_method_data: { billing: { address: { city } } },
  },
});

export const pmPayment = {
  // --- MIT on a mandate (recurring_details of type mandate_id) ---
  // A multi-use mandate: the payment that establishes it, then MITs against it.
  PmPaymentCitMultiUseMandate: {
    Request: {
      ...citRequest,
      mandate_data: {
        ...citRequest.mandate_data,
        mandate_type: { multi_use: { amount: 8000, currency: "USD" } },
      },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "mandatePaymentMethodId" },
  },
  // Raw-card CIT: the card is sent in the payment itself, so the payment
  // establishes the mandate through the mandate flow and returns a mandate_id
  // (EXPECT_MANDATE_ID). This is the setup the list / get / revoke / MIT tests
  // use.
  PmPaymentRawCardCitMultiUse: {
    Request: {
      ...citRequest,
      // The spec fills in the connector's own card (ModularPmCards.js)
      payment_method_data: { card: {} },
      mandate_data: {
        ...citRequest.mandate_data,
        mandate_type: { multi_use: { amount: 8000, currency: "USD" } },
      },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { EXPECT_MANDATE_ID: true },
  },
  PmPaymentRawCardCitSingleUse: {
    Request: {
      ...citRequest,
      // The spec fills in the connector's own card (ModularPmCards.js)
      payment_method_data: { card: {} },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { EXPECT_MANDATE_ID: true },
  },
  // Single-use mandate, manual capture. Observed on integ (2026-12-28, stripe,
  // modular service on): the CIT authorises (requires_capture) with no
  // mandate_id and no payment_method_id, and no mandate exists after the
  // capture either. The legacy flow returns a mandate here (the legacy CIT
  // helper asserts payment_method_id is set for off_session). Pinned as a
  // candidate gap, like PmPaymentSavedCitNoMandateId; flip to EXPECT_MANDATE_ID
  // if it is fixed.
  PmPaymentRawCardCitSingleUseManual: {
    Request: {
      ...citRequest,
      capture_method: "manual",
      payment_method_data: { card: {} },
    },
    Response: { status: 200, body: { status: "requires_capture" } },
    Configs: { EXPECT_NO_MANDATE_ID: true },
  },
  // A payment above the mandate amount is rejected
  // (payments/helpers.rs, "request amount is greater than mandate amount").
  PmPaymentMitAboveMandateAmount: {
    Request: { ...mitPayment, off_session: true, amount: 500 },
    Response: failed(400, "HE_03", "Mandate Validation Failed"),
    Configs: { MANDATE_ID_KEY: "mandateId" },
  },
  // Pins what a CIT on a SAVED payment method returns today: it succeeds but no
  // mandate object is created, so no mandate_id comes back (candidate bug, see
  // MODULAR_PM_SERVICE_ISSUES.md). Flip to EXPECT_MANDATE_ID if that is fixed.
  PmPaymentSavedCitNoMandateId: {
    Request: {
      ...citRequest,
      mandate_data: {
        ...citRequest.mandate_data,
        mandate_type: { multi_use: { amount: 8000, currency: "USD" } },
      },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: {
      PAYMENT_TOKEN_KEY: "mandatePaymentMethodId",
      EXPECT_NO_MANDATE_ID: true,
    },
  },
  PmPaymentMitWithMandate: {
    Request: { ...mitPayment, off_session: true },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { MANDATE_ID_KEY: "mandateId" },
  },
  // A revoked (or used-up single-use) mandate is not active
  // (payments/helpers.rs, precondition on the mandate status).
  PmPaymentMitMandateNotActive: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(400, "IR_16", "mandate is not active"),
    Configs: { MANDATE_ID_KEY: "mandateId" },
  },
  PmPaymentMitMandateUnknown: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(404, "HE_02", "Mandate does not exist in our records"),
    Configs: { MANDATE_ID: "man_nonexistent" },
  },
  PmPaymentMitMandateOtherCustomer: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      400,
      "IR_16",
      "customer_id must match mandate customer_id"
    ),
    Configs: { MANDATE_ID_KEY: "mandateId" },
  },
  PmPaymentMitMandateNoCustomer: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(400, "IR_04", "Missing required param: customer_id"),
    Configs: { MANDATE_ID_KEY: "mandateId", NO_CUSTOMER: true },
  },
  // A saved bank debit / bank redirect / wallet is referenced by pm id as the
  // payment token and the payment is created and confirmed in one call. The
  // connectors of this setup support none of these methods, so the payment is
  // rejected, differently per family:
  // bank debit finds no eligible connector, while bank redirect and wallet are
  // rejected earlier because no payment_method_data is sent.
  ...Object.fromEntries(
    [
      [
        "Ach",
        "achPayablePaymentMethodId",
        failed(
          400,
          "IR_39",
          "No eligible connector was found for the current payment method configuration"
        ),
      ],
      [
        "Bancontact",
        "bancontactPayablePaymentMethodId",
        failed(400, "IR_04", "Missing required param: payment_method_data"),
      ],
      [
        "Paypal",
        "paypalPayablePaymentMethodId",
        failed(400, "IR_04", "Missing required param: payment_method_data"),
      ],
    ].flatMap(([family, key, confirmResponse]) => [
      [
        `PmPaymentConfirmWith${family}Token`,
        {
          Request: nonCardPayment(true),
          Response: confirmResponse,
          Configs: { PAYMENT_TOKEN_KEY: key },
        },
      ],
    ])
  ),
  PmPaymentInvalidAuthenticationType: {
    Request: {
      ...mitPayment,
      amount: 0,
      confirm: false,
      capture_method: "manual",
      authentication_type: "four_ds",
    },
    Response: failed(
      400,
      "IR_06",
      "unknown variant `four_ds`, expected `three_ds` or `no_three_ds`"
    ),
  },
  // --- Volatile payments (0011) ---
  // The same volatile PM paid twice: the first succeeds, the second hits the
  // known 500 (vault store of the fetched card fails) until it is fixed.
  PmPaymentVolatileFirst: {
    Request: { ...volatilePayment },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "volatileTwicePmId" },
  },
  PmPaymentVolatileSecond: {
    Request: { ...volatilePayment },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "volatileTwicePmId" },
  },
  // A volatile card saved without a CVC: with the CVC sent at confirm, and
  // without it (the saved-card-without-CVC bug).
  PmPaymentVolatileNoCvcWithConfirmCvc: {
    Request: { ...volatilePayment },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "volatileNoCvcPmId" },
  },
  PmPaymentVolatileNoCvcAtConfirm: {
    Request: (() => {
      const request = { ...volatilePayment };
      delete request.payment_method_data;
      return request;
    })(),
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "volatileNoCvcPmId" },
  },
  // A payment against a direct-created volatile PM needs the same fields as one
  // against a saved card: billing, browser_info, a return_url and the CVC at
  // confirm (without them the request fails with 400 IR_04 before the payment
  // method is looked up). With those fields the PM-service answers the payment:
  // the CIT below was observed to succeed and leave the payment method Active,
  // so a volatile PM is payable by pm_id. Whether it should be is open (see the
  // issues doc); these entries pin the observed behaviour.
  PmPaymentVolatileByPmId: {
    Request: { ...volatilePayment },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "volatileLifecyclePmId" },
  },
  PmPaymentVolatileCitMandate: {
    Request: citRequest,
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "volatileMandatePmId" },
  },
  PmPaymentVolatileThreeDs: {
    Request: {
      ...volatilePayment,
      authentication_type: "three_ds",
      payment_method_data: { card_token: { card_cvc: "100" } },
    },
    Response: { status: 200, body: { status: "requires_customer_action" } },
    Configs: { PAYMENT_TOKEN_KEY: "volatileMandatePmId" },
  },
  // A plain on_session payment against the saved payment method, carrying
  // mandate_data; recurring_details is only for later MITs on the mandate.
  PmPaymentCitEstablishMandate: {
    Request: citRequest,
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "mandatePaymentMethodId" },
  },
  // A saved payment method can only be charged off-session once a payment has
  // given it something to reuse (a connector mandate id or a network
  // transaction id); without one routing finds no eligible connector (IR_39).
  PmPaymentCitForMit: {
    Request: citRequest,
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitOffSessionRecurring: {
    Request: { ...mitPayment, off_session: true },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  // recurring_details without the off_session flag is not a valid MIT.
  // The promotion gate reads the request's TOP-LEVEL customer_acceptance, not
  // mandate_data.customer_acceptance, so it is repeated at the top level here.
  PmPaymentCitWithAcceptance: {
    Request: { ...citRequest, customer_acceptance: customerAcceptance },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  // --- PayThenVault promotion variations (0010) ---
  // A saved method is paid again once it has been promoted: its pm id is the
  // payment token, and the card's CVC is sent at confirm.
  // Manual capture on a saved card paid by pm id: authorised only, captured by
  // a later call (0013 variations).
  PmPaymentManualCaptureWithPmId: {
    Request: { ...volatilePayment, capture_method: "manual" },
    Response: { status: 200, body: { status: "requires_capture" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // --- 0028: which billing the payment's payment method carries ---
  // Request billing with location details, saved card billing in San Francisco.
  PmPaymentBillingRequestWithLocation: {
    Request: { ...volatilePayment, billing: toronto },
    Response: pmBillingReplaced("Toronto"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentBillingSavedWins: {
    Request: { ...volatilePayment, billing: toronto },
    Response: pmBillingIs("San Francisco"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Request billing without location details never replaces the saved one.
  PmPaymentBillingRequestNameOnly: {
    Request: {
      ...volatilePayment,
      billing: { address: { first_name: "Other", last_name: "Person" } },
    },
    Response: pmBillingIs("San Francisco"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // --- 0015: zero-auth CIT (amount 0) on a saved card, and its failures ---
  PmPaymentZeroAuthCit: {
    Request: zeroAuthCit,
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Zero-auth with the payment type the v1 collection sends for a mandate
  // setup, and through a payment method session token.
  PmPaymentZeroAuthSetupMandateType: {
    Request: { ...zeroAuthCit, payment_type: "setup_mandate" },
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthCitWithToken: {
    Request: zeroAuthCit,
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentZeroAuthNoBilling: {
    Request: without(zeroAuthCit, "billing"),
    Response: failed(400, "IR_04", "Missing required param: billing"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthNoBrowserInfo: {
    Request: without(zeroAuthCit, "browser_info"),
    Response: failed(400, "IR_04", "Missing required param: browser_info"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthInvalidCurrency: {
    Request: { ...zeroAuthCit, currency: "ZZZ" },
    Response: deserializeError("unknown variant `ZZZ`"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthAmountString: {
    Request: { ...zeroAuthCit, amount: "abc" },
    Response: deserializeError('invalid type: string "abc"'),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // A zero-auth CIT with a raw card and mandate_data. On Nuvei it succeeds and
  // returns a network transaction id but no mandate (the connector returns no
  // mandate id for an amount of 0), so the pm-id MIT cannot use a mandate.
  PmPaymentRawCardZeroAuth: {
    Request: {
      ...citRequest,
      amount: 0,
      payment_method_data: { card: baseCard("4000056655670101") },
      mandate_data: {
        ...citRequest.mandate_data,
        mandate_type: { multi_use: { amount: 8000, currency: "USD" } },
      },
    },
    Response: { status: 200, body: { status: "succeeded", amount: 0 } },
    Configs: { EXPECT_NTID: true, EXPECT_NO_MANDATE_ID: true },
  },
  // The network transaction id from that zero-auth CIT is enough for a MIT
  // that sends the card details with it.
  PmPaymentMitNtidAfterZeroAuth: {
    Request: {
      ...volatilePayment,
      amount: 1000,
      payment_method_data: undefined,
      off_session: true,
    },
    Response: { status: 200, body: { status: "succeeded", amount: 1000 } },
    Configs: { NTID_CARD: baseCard("4000056655670101") },
  },
  // --- 0015, 0017: MITs by pm id (recurring_details of type payment_method_id) ---
  PmPaymentMitByPmId1000: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: { status: 200, body: { status: "succeeded", amount: 1000 } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentMitByPmId2550: {
    Request: { ...mitByPmId, amount: 2550 },
    Response: { status: 200, body: { status: "succeeded", amount: 2550 } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  // The same MIT with the customer's merchant reference id as the customer.
  PmPaymentMitByPmIdReferenceCustomer: {
    Request: { ...mitByPmId, amount: 1504 },
    Response: { status: 200, body: { status: "succeeded", amount: 1504 } },
    Configs: {
      PM_ID_KEY: "paymentMethodId",
      CUSTOMER_ID_KEY: "ntidReferenceId",
    },
  },
  PmPaymentMitByPmId1503: {
    Request: { ...mitByPmId, amount: 1503 },
    Response: { status: 200, body: { status: "succeeded", amount: 1503 } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentMitByPmIdManual: {
    Request: { ...mitByPmId, amount: 1000, capture_method: "manual" },
    Response: { status: 200, body: { status: "requires_capture" } },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentCapture1000: {
    Request: { amount_to_capture: 1000 },
    Response: { status: 200, body: { status: "succeeded" } },
  },
  PmPaymentRefund1000: {
    Request: { amount: 1000, reason: "QA refund of MIT" },
    Response: { status: 200, body: { status: "succeeded" } },
  },
  // Nothing is charged by a zero-auth payment, so there is nothing to refund.
  PmPaymentRefundZeroAuth: {
    Request: { reason: "zero-auth refund attempt" },
    Response: { body: {} },
  },
  // The card belongs to another customer than the one paying.
  PmPaymentMitByPmIdOtherCustomer: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentMitByPmIdNoCustomer: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: failed(400, "IR_04", "Missing required param: customer_id"),
    Configs: { NO_CUSTOMER: true, PM_ID_KEY: "paymentMethodId" },
  },
  // Zero-auth requests the service must reject.
  PmPaymentZeroAuthAmountToCapture: {
    Request: { ...zeroAuthCit, amount_to_capture: 100 },
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthNoAcceptance: {
    Request: without(zeroAuthCit, "customer_acceptance"),
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentZeroAuthNoSetupFutureUsage: {
    Request: without(zeroAuthCit, "setup_future_usage"),
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // --- 0017: MIT request shapes, consented CIT, NTID MIT ---
  PmPaymentMitNoRecurringDetails: {
    Request: { ...mitPayment, amount: 1000, off_session: true },
    Response: { status: 400, body: {} },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Not pinned by the service's contract: either answer is clean, a 5xx is not.
  PmPaymentMitByPmIdWithoutOffSession: {
    Request: { ...mitPayment, amount: 1000 },
    Response: { status: [200, 400], body: {} },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  // A volatile card that was never paid or consented is not eligible.
  PmPaymentMitFreshVolatile: {
    Request: { ...mitByPmId, amount: 1000 },
    Response: { status: [400, 404, 422], body: {} },
    Configs: { PM_ID_KEY: "paymentMethodId" },
  },
  PmPaymentGuestVolatile: {
    Request: { ...mitPayment, amount: 1000 },
    Response: { status: 200, body: {} },
    Configs: { NO_CUSTOMER: true, PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // The consented CIT after which the saved card carries the network
  // transaction id.
  PmPaymentConsentedCit1501: {
    Request: { ...zeroAuthCit, amount: 1501 },
    Response: { status: 200, body: { status: "succeeded", amount: 1501 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  PmPaymentNtidMitWithoutNtid: {
    Request: {
      ...mitPayment,
      amount: 1506,
      off_session: true,
      recurring_details: {
        type: "network_transaction_id_and_card_details",
        data: {
          card_number: "4242424242424242",
          card_exp_month: "01",
          card_exp_year: "30",
          card_holder_name: "Joseph Doe",
        },
      },
    },
    Response: { status: 400, body: {} },
  },
  // --- 0029: MIT with limited card data (card number + NTID, no pm id) ---
  // The CIT keeps the network transaction id the MIT is sent with.
  PmPaymentRawCardCitForNtid: {
    Request: {
      ...citRequest,
      payment_method_data: { card: baseCard("4000056655665556") },
      mandate_data: undefined,
      customer_acceptance: citRequest.mandate_data.customer_acceptance,
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { EXPECT_NTID: true },
  },
  // Rejected unless payments.should_enable_mit_with_limited_card_data is on.
  PmPaymentMitLimitedCardNotEnabled: {
    Request: {
      ...volatilePayment,
      payment_method_data: undefined,
      off_session: true,
    },
    Response: failed(400, "IR_19", "Payment method type not supported"),
    Configs: { LIMITED_CARD: baseCard("4000056655665556") },
  },
  // With the flag on the request gets past that check. Nuvei does not
  // implement card_with_limited_data, so the connector answers 501; a
  // connector that does would answer 200.
  PmPaymentMitLimitedCardEnabled: {
    Request: {
      ...volatilePayment,
      payment_method_data: undefined,
      off_session: true,
    },
    Response: failed(
      501,
      "IR_00",
      "Selected payment method through nuvei is not implemented"
    ),
    Configs: { LIMITED_CARD: baseCard("4000056655665556") },
  },
  PmPaymentPlainWithPmId: {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      browser_info: browserInfo,
      payment_method_data: { card_token: { card_cvc: "100" } },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // Manual capture authorizes the payment, which is enough to promote.
  PmPaymentCitManualCaptureWithAcceptance: {
    Request: {
      ...citRequest,
      capture_method: "manual",
      customer_acceptance: customerAcceptance,
    },
    Response: { status: 200, body: { status: "requires_capture" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentAcceptanceAsString: {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      browser_info: browserInfo,
      customer_acceptance: "x",
    },
    Response: failed(
      400,
      "IR_06",
      "Json deserialize error: invalid type: string"
    ),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentPlainWithToken: {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      browser_info: browserInfo,
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  // A saved payment method that no longer exists must answer 404 HE_02, as an
  // unknown id does. Known product bug: after a delete the service returns
  // 500 HE_00, so the "deleted" entry keeps failing until that is fixed.
  PmPaymentMitUnknownPm: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID: "0a_pm_does_not_exist_0000" },
  },
  PmPaymentMitDeletedPm: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID_KEY: "deletedMitPaymentMethodId" },
  },
  // A session token is a payment_token, not recurring_details, so it cannot
  // drive an off-session payment.
  PmPaymentOffSessionWithToken: {
    Request: {
      ...mitPayment,
      off_session: true,
      return_url: "https://hyperswitch.io",
    },
    Response: failed(400, "IR_16", "off_session requires recurring_details"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodToken" },
  },
  PmPaymentMitOffSessionFalse: {
    Request: { ...mitPayment, off_session: false },
    Response: failed(
      400,
      "IR_16",
      "`off_session` should be `true` for mandates"
    ),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitOffSessionMissing: {
    Request: mitPayment,
    Response: failed(400, "IR_04", "Missing required param: off_session"),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitUnknownRecurringType: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "zzz", data: "x" },
    },
    Response: failed(400, "IR_06", "unknown variant `zzz`"),
  },
  PmPaymentMitRecurringDataNull: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "payment_method_id", data: null },
    },
    Response: failed(400, "IR_06", "invalid type: null, expected a string"),
  },
  PmPaymentMitRecurringDataNumeric: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "payment_method_id", data: 123 },
    },
    Response: failed(400, "IR_06", "invalid type: integer"),
  },
  PmPaymentMitRecurringDataMissing: {
    Request: {
      ...mitPayment,
      off_session: true,
      recurring_details: { type: "payment_method_id" },
    },
    Response: failed(400, "IR_06", "missing field `data`"),
  },
  PmPaymentMitRecurringDetailsString: {
    Request: { ...mitPayment, off_session: true, recurring_details: "x" },
    Response: failed(
      400,
      "IR_06",
      "expected adjacently tagged enum RecurringDetails"
    ),
  },
  // An empty payment method id is treated as no payment method at all on
  // merchants using the modular path (the legacy path answers 404 HE_02).
  PmPaymentMitRecurringDataEmpty: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      400,
      "IR_04",
      "Missing required param: payment_method_data"
    ),
    Configs: { PM_ID: "" },
  },
  PmPaymentMitNoCustomer: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(400, "IR_04", "Missing required param: customer_id"),
    Configs: { NO_CUSTOMER: true, PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitUnknownCustomer: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: {
      CUSTOMER_ID: "unknown_customer_0000",
      PM_ID_KEY: "mitPaymentMethodId",
    },
  },
  // A payment method of another customer must not be chargeable.
  PmPaymentMitOtherCustomersPm: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID_KEY: "otherCustomersPmId" },
  },
  PmPaymentMitNegativeAmount: {
    Request: { ...mitPayment, off_session: true, amount: -5 },
    Response: failed(400, "IR_06", "expected a positive integer"),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitInvalidCurrency: {
    Request: { ...mitPayment, off_session: true, currency: "ZZZ" },
    Response: failed(400, "IR_06", "unknown variant `ZZZ`"),
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
  PmPaymentMitWithPaymentTokenAndRecurringDetails: {
    Request: { ...mitPayment, off_session: true },
    Response: failed(
      400,
      "IR_16",
      "Expected one out of recurring_details and payment_token but got both"
    ),
    Configs: {
      PM_ID_KEY: "mitPaymentMethodId",
      PAYMENT_TOKEN_KEY: "mitPaymentMethodId",
    },
  },
  // A payment token the service does not know is a not-found (a 500 on merchants using the modular PM path until the retrieve error mapping is fixed).
  PmPaymentInvalidToken: {
    Request: { ...mitPayment, return_url: "https://hyperswitch.io" },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PAYMENT_TOKEN: "token_does_not_exist_0000" },
  },
  // A session token must not be usable for another customer.
  PmPaymentTokenOfAnotherCustomer: {
    Request: { ...mitPayment, return_url: "https://hyperswitch.io" },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: {
      CUSTOMER_ID: "unknown_customer_0000",
      PAYMENT_TOKEN_KEY: "paymentMethodToken",
    },
  },
  // A payment method only keeps what an off-session MIT needs (a connector
  // mandate id or a network transaction id) when the payment that used it had
  // setup_future_usage_applied = off_session (payment_response.rs). Without it
  // routing finds no eligible connector.
  PmPaymentMitNothingStored: {
    Request: mitByPmId,
    Response: failed(
      400,
      "IR_39",
      "No eligible connector was found for the current payment method configuration"
    ),
    Configs: { PM_ID_KEY: "mitOverrideOffPmId" },
  },
  PmPaymentMitAfterOverride: {
    Request: mitByPmId,
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PM_ID_KEY: "mitOverrideOnPmId" },
  },
  PmPaymentMitAfterOverrideRestored: {
    Request: mitByPmId,
    Response: failed(
      400,
      "IR_39",
      "No eligible connector was found for the current payment method configuration"
    ),
    Configs: { PM_ID_KEY: "mitOverrideRestoredPmId" },
  },
  PmPaymentMitWithoutOffSession: {
    Request: {
      ...mitPayment,
      payment_method_data: { card_token: { card_cvc: "100" } },
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_04",
          message: "Missing required param: off_session",
        },
      },
    },
    Configs: { PM_ID_KEY: "mitPaymentMethodId" },
  },
};

// Builders for the non-card families in `pmCreateAdditional`.
const achPm = (data = {}, extra = {}) => ({
  payment_method_type: "bank_debit",
  payment_method_subtype: "ach",
  payment_method_data: {
    bank_debit: {
      ach: {
        account_number: "000123456789",
        routing_number: "110000000",
        ...data,
      },
    },
  },
  storage_type: "persistent",
  ...extra,
});
const bancontactPm = (extra = {}) => ({
  payment_method_type: "bank_redirect",
  payment_method_subtype: "bancontact_card",
  payment_method_data: { bank_redirect: { bancontact_card: {} } },
  storage_type: "persistent",
  ...extra,
});
const paypalPm = (extra = {}) => ({
  payment_method_type: "wallet",
  payment_method_subtype: "paypal",
  payment_method_data: { wallet: { pay_pal: {} } },
  storage_type: "persistent",
  ...extra,
});
const proxyCardPm = (data = {}, extra = {}) => ({
  payment_method_type: "card",
  payment_method_subtype: "credit",
  payment_method_data: {
    proxy_card: {
      card_number: "tok_abc123",
      card_exp_month: "07",
      card_exp_year: "2030",
      ...data,
    },
  },
  storage_type: "volatile",
  ...extra,
});
const achWithout = (key) => {
  const request = achPm();
  delete request.payment_method_data.bank_debit.ach[key];
  return request;
};
const proxyWithout = (key) => {
  const request = proxyCardPm();
  delete request.payment_method_data.proxy_card[key];
  return request;
};
const wrongType = failed(
  422,
  "IR_06",
  "Invalid 'payment_method_type' provided"
);

export const pmCreateAdditional = {
  PmCreateBankDebitAchPersistent: {
    Request: {
      payment_method_type: "bank_debit",
      payment_method_subtype: "ach",
      payment_method_data: {
        bank_debit: {
          ach: { account_number: "000123456789", routing_number: "110000000" },
        },
      },
      storage_type: "persistent",
    },
    Response: {
      status: 200,
      body: {
        payment_method_type: "bank_debit",
        payment_method_subtype: "ach",
        storage_type: "persistent",
      },
    },
  },
  PmCreateBankDebitAchVolatile: {
    Request: {
      payment_method_type: "bank_debit",
      payment_method_subtype: "ach",
      payment_method_data: {
        bank_debit: {
          ach: { account_number: "000123456789", routing_number: "110000000" },
        },
      },
      storage_type: "volatile",
    },
    Response: {
      status: 200,
      body: {
        payment_method_type: "bank_debit",
        payment_method_subtype: "ach",
        storage_type: "volatile",
      },
    },
  },
  PmCreateBankRedirectBancontactCardPersistent: {
    Request: {
      payment_method_type: "bank_redirect",
      payment_method_subtype: "bancontact_card",
      payment_method_data: { bank_redirect: { bancontact_card: {} } },
      storage_type: "persistent",
    },
    Response: {
      status: 200,
      body: {
        payment_method_type: "bank_redirect",
        payment_method_subtype: "bancontact_card",
        storage_type: "persistent",
      },
    },
  },
  PmCreateBankRedirectBancontactCardVolatile: {
    Request: {
      payment_method_type: "bank_redirect",
      payment_method_subtype: "bancontact_card",
      payment_method_data: { bank_redirect: { bancontact_card: {} } },
      storage_type: "volatile",
    },
    Response: {
      status: 422,
      body: {
        error: {
          code: "IR_29",
          message: "Bank redirect payment method cannot be created as volatile",
        },
      },
    },
  },
  // A proxy card lives in an external vault, so the profile must have
  // `external_vault_connector_details`. Without it the service answers 500
  // (payment_methods.rs, create_payment_method_proxy_card_core) instead of a
  // 4xx like the sibling volatile rejection, so this keeps failing until that
  // is fixed. With an external vault configured the same request returns 200.
  PmCreateProxyCardPersistent: {
    Request: {
      payment_method_type: "card",
      payment_method_subtype: "credit",
      payment_method_data: {
        proxy_card: {
          card_number: "tok_abc123",
          card_exp_month: "07",
          card_exp_year: "2030",
        },
      },
      storage_type: "persistent",
    },
    Response: {
      status: 422,
      body: { error: { code: "IR_29" } },
    },
  },

  PmCreateProxyCardVolatile: {
    Request: {
      payment_method_type: "card",
      payment_method_subtype: "credit",
      payment_method_data: {
        proxy_card: {
          card_number: "tok_abc123",
          card_exp_month: "07",
          card_exp_year: "2030",
        },
      },
      storage_type: "volatile",
    },
    Response: {
      status: 422,
      body: {
        error: {
          code: "IR_29",
          message: "Proxy card payment method cannot be created as volatile",
        },
      },
    },
  },
  PmCreateWalletPaypalPersistent: {
    Request: {
      payment_method_type: "wallet",
      payment_method_subtype: "paypal",
      payment_method_data: { wallet: { pay_pal: {} } },
      storage_type: "persistent",
    },
    Response: {
      status: 200,
      body: {
        payment_method_type: "wallet",
        payment_method_subtype: "paypal",
        storage_type: "persistent",
      },
    },
  },
  PmCreateWalletPaypalVolatile: {
    Request: {
      payment_method_type: "wallet",
      payment_method_subtype: "paypal",
      payment_method_data: { wallet: { pay_pal: {} } },
      storage_type: "volatile",
    },
    Response: {
      status: 422,
      body: {
        error: {
          code: "IR_29",
          message: "Wallet payment method cannot be created as volatile",
        },
      },
    },
  },
  PmCreateUnsupportedBankTransferAchPersistent: {
    Request: {
      payment_method_type: "bank_transfer",
      payment_method_subtype: "ach",
      payment_method_data: { bank_transfer: { ach_bank_transfer: {} } },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `bank_transfer`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedBankTransferAchVolatile: {
    Request: {
      payment_method_type: "bank_transfer",
      payment_method_subtype: "ach",
      payment_method_data: { bank_transfer: { ach_bank_transfer: {} } },
      storage_type: "volatile",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `bank_transfer`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedUpiCollectPersistent: {
    Request: {
      payment_method_type: "upi",
      payment_method_subtype: "upi_collect",
      payment_method_data: { upi: { upi_collect: { vpa_id: "test@upi" } } },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `upi`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedUpiCollectVolatile: {
    Request: {
      payment_method_type: "upi",
      payment_method_subtype: "upi_collect",
      payment_method_data: { upi: { upi_collect: { vpa_id: "test@upi" } } },
      storage_type: "volatile",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `upi`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedCryptoPersistent: {
    Request: {
      payment_method_type: "crypto",
      payment_method_subtype: "crypto_currency",
      payment_method_data: { crypto: { pay_currency: "BTC" } },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `crypto`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedCryptoVolatile: {
    Request: {
      payment_method_type: "crypto",
      payment_method_subtype: "crypto_currency",
      payment_method_data: { crypto: { pay_currency: "BTC" } },
      storage_type: "volatile",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `crypto`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedVoucherBoletoPersistent: {
    Request: {
      payment_method_type: "voucher",
      payment_method_subtype: "boleto",
      payment_method_data: { voucher: { boleto: {} } },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `voucher`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedVoucherBoletoVolatile: {
    Request: {
      payment_method_type: "voucher",
      payment_method_subtype: "boleto",
      payment_method_data: { voucher: { boleto: {} } },
      storage_type: "volatile",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `voucher`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedCardRedirectKnetPersistent: {
    Request: {
      payment_method_type: "card_redirect",
      payment_method_subtype: "knet",
      payment_method_data: { card_redirect: { knet: {} } },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `card_redirect`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedCardRedirectKnetVolatile: {
    Request: {
      payment_method_type: "card_redirect",
      payment_method_subtype: "knet",
      payment_method_data: { card_redirect: { knet: {} } },
      storage_type: "volatile",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `card_redirect`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedGiftCardGivexPersistent: {
    Request: {
      payment_method_type: "gift_card",
      payment_method_subtype: "givex",
      payment_method_data: {
        gift_card: { givex: { number: "4444444444444444", cvc: "123" } },
      },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `gift_card`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedGiftCardGivexVolatile: {
    Request: {
      payment_method_type: "gift_card",
      payment_method_subtype: "givex",
      payment_method_data: {
        gift_card: { givex: { number: "4444444444444444", cvc: "123" } },
      },
      storage_type: "volatile",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `gift_card`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedPayLaterKlarnaPersistent: {
    Request: {
      payment_method_type: "pay_later",
      payment_method_subtype: "klarna",
      payment_method_data: { pay_later: { klarna_redirect: {} } },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `pay_later`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateUnsupportedPayLaterKlarnaVolatile: {
    Request: {
      payment_method_type: "pay_later",
      payment_method_subtype: "klarna",
      payment_method_data: { pay_later: { klarna_redirect: {} } },
      storage_type: "volatile",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message:
            "unknown variant `pay_later`, expected one of `card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`",
        },
      },
    },
  },
  PmCreateBankRedirectIdealPersistent: {
    Request: {
      payment_method_type: "bank_redirect",
      payment_method_subtype: "ideal",
      payment_method_data: { bank_redirect: { ideal: { bank_name: "ing" } } },
      storage_type: "persistent",
    },
    Response: {
      status: 400,
      body: {
        error: {
          code: "IR_06",
          message: "unknown variant `ideal`, expected `bancontact_card`",
        },
      },
    },
  },
  PmCreateUnconfiguredGooglePay: {
    Request: {
      payment_method_type: "wallet",
      payment_method_subtype: "google_pay",
      payment_method_data: {
        wallet: {
          google_pay: {
            type: "CARD",
            description: "Visa1234",
            info: { card_network: "VISA", card_details: "1234" },
            tokenization_data: {
              type: "DIRECT",
              token: "dummy_google_pay_token",
            },
          },
        },
      },
      storage_type: "persistent",
    },
    Response: {
      status: 422,
      body: {
        error: {
          code: "IR_06",
          message:
            "No Google Pay resource is configured for the profile or merchant",
        },
      },
    },
  },
  PmCreateUnconfiguredApplePay: {
    Request: {
      payment_method_type: "wallet",
      payment_method_subtype: "apple_pay",
      payment_method_data: {
        wallet: { apple_pay: { payment_data: "dummy_apple_pay_token" } },
      },
      storage_type: "persistent",
    },
    Response: {
      status: 422,
      body: {
        error: {
          code: "IR_06",
          message:
            "No Apple Pay certificate is configured for the profile or merchant",
        },
      },
    },
  },
  // --- ACH bank debit: field validations ---
  PmCreateAchAccountNumberMissing: {
    Request: achWithout("account_number"),
    Response: deserializeError("missing field `account_number`"),
  },
  PmCreateAchRoutingNumberMissing: {
    Request: achWithout("routing_number"),
    Response: deserializeError("missing field `routing_number`"),
  },
  PmCreateAchAccountNumberNumeric: {
    Request: achPm({ account_number: 123456789 }),
    Response: deserializeError(
      "invalid type: integer `123456789`, expected a string"
    ),
  },
  PmCreateAchEmptyDetails: {
    Request: { ...achPm(), payment_method_data: { bank_debit: { ach: {} } } },
    Response: deserializeError("missing field `account_number`"),
  },
  PmCreateAchEmptyBankDebit: {
    Request: { ...achPm(), payment_method_data: { bank_debit: {} } },
    Response: deserializeError("expected value"),
  },
  PmCreateAchInvalidBankType: {
    Request: achPm({ bank_type: "zzz" }),
    Response: deserializeError(
      "unknown variant `zzz`, expected one of `checking`, `savings`"
    ),
  },
  PmCreateAchSepaData: {
    Request: {
      ...achPm(),
      payment_method_subtype: "sepa",
      payment_method_data: {
        bank_debit: { sepa: { iban: "DE89370400440532013000" } },
      },
    },
    Response: deserializeError("unknown variant `sepa`, expected `ach`"),
  },
  PmCreateAchBacsData: {
    Request: {
      ...achPm(),
      payment_method_subtype: "bacs",
      payment_method_data: {
        bank_debit: {
          bacs: { account_number: "00012345", sort_code: "108800" },
        },
      },
    },
    Response: deserializeError("unknown variant `bacs`, expected `ach`"),
  },
  PmCreateAchAsCardType: {
    Request: achPm({}, { payment_method_type: "card" }),
    Response: wrongType,
  },
  PmCreateAchCheckingWithHolder: {
    Request: achPm({
      bank_account_holder_name: "Venkata Karthik",
      bank_type: "checking",
    }),
    Response: {
      status: 200,
      body: { payment_method_type: "bank_debit", storage_type: "persistent" },
    },
  },
  // --- Bancontact ---
  PmCreateBancontactWithCardFields: {
    Request: {
      ...bancontactPm(),
      payment_method_data: {
        bank_redirect: { bancontact_card: { card_number: "4000056655665556" } },
      },
    },
    Response: deserializeError("unknown field `card_number`"),
  },
  PmCreateBancontactNullData: {
    Request: {
      ...bancontactPm(),
      payment_method_data: { bank_redirect: { bancontact_card: null } },
    },
    Response: deserializeError("invalid type: null"),
  },
  PmCreateBancontactAsWalletType: {
    Request: bancontactPm({ payment_method_type: "wallet" }),
    Response: wrongType,
  },
  PmCreateBancontactIdealData: {
    Request: {
      ...bancontactPm(),
      payment_method_subtype: "ideal",
      payment_method_data: { bank_redirect: { ideal: {} } },
    },
    Response: deserializeError(
      "unknown variant `ideal`, expected `bancontact_card`"
    ),
  },
  // --- PayPal ---
  PmCreatePaypalDataString: {
    Request: {
      ...paypalPm(),
      payment_method_data: { wallet: { pay_pal: "x" } },
    },
    Response: deserializeError(
      'invalid type: string "x", expected struct PaypalRedirection'
    ),
  },
  PmCreatePaypalEmptyWallet: {
    Request: { ...paypalPm(), payment_method_data: { wallet: {} } },
    Response: deserializeError("expected value"),
  },
  PmCreatePaypalUnknownWallet: {
    Request: { ...paypalPm(), payment_method_data: { wallet: { zzz: {} } } },
    Response: deserializeError(
      "unknown variant `zzz`, expected one of `apple_pay`"
    ),
  },
  PmCreatePaypalStorageTypeMissing: {
    Request: (() => {
      const request = paypalPm();
      delete request.storage_type;
      return request;
    })(),
    Response: deserializeError("missing field `storage_type`"),
  },
  PmCreatePaypalAsCardType: {
    Request: paypalPm({ payment_method_type: "card" }),
    Response: wrongType,
  },
  // --- Proxy card ---
  PmCreateProxyCardNumberMissing: {
    Request: proxyWithout("card_number"),
    Response: deserializeError("missing field `card_number`"),
  },
  PmCreateProxyCardExpiryMonthMissing: {
    Request: proxyWithout("card_exp_month"),
    Response: deserializeError("missing field `card_exp_month`"),
  },
  PmCreateProxyCardExpiryYearMissing: {
    Request: proxyWithout("card_exp_year"),
    Response: deserializeError("missing field `card_exp_year`"),
  },
  PmCreateProxyCardEmptyDetails: {
    Request: { ...proxyCardPm(), payment_method_data: { proxy_card: {} } },
    Response: deserializeError("missing field `card_number`"),
  },
  PmCreateProxyCardDebitVolatile: {
    Request: proxyCardPm({}, { payment_method_subtype: "debit" }),
    Response: failed(
      422,
      "IR_29",
      "Proxy card payment method cannot be created as volatile"
    ),
  },
  PmCreateProxyCardPersistentNumberMissing: {
    Request: { ...proxyWithout("card_number"), storage_type: "persistent" },
    Response: deserializeError("missing field `card_number`"),
  },
  // --- Duplicates: the same details for the same customer resolve to the
  // existing payment method, another customer gets a new one. ---
  PmCreateAchFirst: {
    Request: achPm(),
    Response: {
      status: 200,
      body: { payment_method_type: "bank_debit", storage_type: "persistent" },
    },
    Configs: { SAVE_AS: "achPaymentMethodId" },
  },
  PmCreateAchSameCustomerAgain: {
    Request: achPm(),
    Response: {
      status: 200,
      body: { payment_method_type: "bank_debit", storage_type: "persistent" },
    },
    Configs: { SAME_PM_AS: "achPaymentMethodId" },
  },
  PmCreateAchOtherCustomer: {
    Request: achPm(),
    Response: {
      status: 200,
      body: { payment_method_type: "bank_debit", storage_type: "persistent" },
    },
    Configs: { DIFFERENT_PM_FROM: "achPaymentMethodId" },
  },
  PmCreateAchDifferentAccount: {
    Request: achPm({ account_number: "000987654321" }),
    Response: {
      status: 200,
      body: { payment_method_type: "bank_debit", storage_type: "persistent" },
    },
    Configs: { DIFFERENT_PM_FROM: "achPaymentMethodId" },
  },
  PmCreatePaypalFirst: {
    Request: paypalPm(),
    Response: {
      status: 200,
      body: { payment_method_type: "wallet", storage_type: "persistent" },
    },
    Configs: { SAVE_AS: "paypalPaymentMethodId" },
  },
  PmCreatePaypalSameCustomerAgain: {
    Request: paypalPm(),
    Response: {
      status: 200,
      body: { payment_method_type: "wallet", storage_type: "persistent" },
    },
    Configs: { SAME_PM_AS: "paypalPaymentMethodId" },
  },
  PmCreateBancontactFirst: {
    Request: bancontactPm(),
    Response: {
      status: 200,
      body: {
        payment_method_type: "bank_redirect",
        storage_type: "persistent",
      },
    },
    Configs: { SAVE_AS: "bancontactPaymentMethodId" },
  },
  PmCreateBancontactSameCustomerAgain: {
    Request: bancontactPm(),
    Response: {
      status: 200,
      body: {
        payment_method_type: "bank_redirect",
        storage_type: "persistent",
      },
    },
    Configs: { SAME_PM_AS: "bancontactPaymentMethodId" },
  },
  // Non-card payment methods carry no fingerprint.
  PmCreateAchNoFingerprint: {
    Request: achPm(),
    Response: {
      status: 200,
      body: { payment_method_type: "bank_debit", fingerprint_id: null },
    },
  },
  // --- Auth and customer ---
  PmCreateAchNoApiKey: {
    Request: achPm(),
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { OMIT_API_KEY: true },
  },
  PmCreateAchInvalidProfileId: {
    Request: achPm(),
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { PROFILE_ID: "pro_nonexistent" },
  },
  PmCreateAchUnknownCustomer: {
    Request: achPm(),
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "cus_nonexistent" },
  },
  PmCreatePaypalUnknownCustomer: {
    Request: paypalPm(),
    Response: failed(404, "HE_02", "Customer does not exist in our records"),
    Configs: { CUSTOMER_ID: "cus_nonexistent" },
  },
  // --- Saved non-card methods are referenced by the payment token; the
  // intent is created but cannot be confirmed without a payment_method. ---
  PmCreateAchForPayment: {
    Request: achPm({ account_number: "000555666777" }),
    Response: {
      status: 200,
      body: { payment_method_type: "bank_debit", storage_type: "persistent" },
    },
    Configs: { SAVE_AS: "achPayablePaymentMethodId" },
  },
  PmCreateBancontactForPayment: {
    Request: bancontactPm(),
    Response: {
      status: 200,
      body: {
        payment_method_type: "bank_redirect",
        storage_type: "persistent",
      },
    },
    Configs: { SAVE_AS: "bancontactPayablePaymentMethodId" },
  },
  PmCreatePaypalForPayment: {
    Request: paypalPm(),
    Response: {
      status: 200,
      body: { payment_method_type: "wallet", storage_type: "persistent" },
    },
    Configs: { SAVE_AS: "paypalPayablePaymentMethodId" },
  },
};

// 3DS payments on a saved card. The challenge card and amount match the
// Nuvei 3DS configs (a generic test card completes 3DS frictionlessly).
const threeDsPayment = {
  amount: 11500,
  currency: "USD",
  confirm: true,
  capture_method: "automatic",
  authentication_type: "three_ds",
  return_url: "https://hyperswitch.io",
  payment_method: "card",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "123" } },
};

export const pmThreeDs = {
  // return_url is parsed as a URL before anything else runs.
  PmThreeDsInvalidReturnUrl: {
    Request: { ...threeDsPayment, return_url: "not a url" },
    Response: failed(
      400,
      "IR_06",
      "Json deserialize error: relative URL without a base"
    ),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // 3DS needs the browser details; the payment that sets up a mandate was
  // already seen to require them.
  PmThreeDsNoBrowserInfo: {
    Request: (() => {
      const request = { ...threeDsPayment };
      delete request.browser_info;
      return request;
    })(),
    Response: failed(400, "IR_04", "Missing required param: browser_info"),
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
};

const mandateNotFound = failed(
  404,
  "HE_02",
  "Mandate does not exist in our records"
);
const noApiKey = failed(
  401,
  "IR_01",
  "API key not provided or invalid API key used"
);

export const pmMandate = {
  // --- get ---
  PmMandateActive: {
    Response: {
      status: 200,
      body: { status: "active", payment_method: "card" },
    },
  },
  PmMandateRevoked: {
    Response: { status: 200, body: { status: "revoked" } },
  },
  PmMandateUnknown: {
    Response: mandateNotFound,
    Configs: { MANDATE_ID: "man_nonexistent" },
  },
  PmMandateNoAuth: {
    Response: noApiKey,
    Configs: { NO_AUTH: true },
  },
  // --- list: the mandate under test must be in the list ---
  PmMandateListCustomer: {
    Response: {
      status: 200,
      body: { status: "active", payment_method: "card" },
    },
  },
  PmMandateListCustomerRevoked: {
    Response: { status: 200, body: { status: "revoked" } },
  },
  // The customer in global state has no mandate
  PmMandateListNone: {
    Response: mandateNotFound,
  },
  PmMandateListUnknownCustomer: {
    Response: mandateNotFound,
    Configs: { CUSTOMER_ID: "cus_nonexistent" },
  },
  PmMandateListNoAuth: {
    Response: noApiKey,
    Configs: { NO_AUTH: true },
  },
  PmMandateListFilterActive: {
    Response: { status: 200, body: { status: "active" } },
    Configs: { LIST_QUERY: "mandate_status=active&limit=100" },
  },
  PmMandateListFilterActiveAbsent: {
    Response: { status: 200, body: {} },
    Configs: { LIST_QUERY: "mandate_status=active&limit=100", ABSENT: true },
  },
  PmMandateListFilterRevoked: {
    Response: { status: 200, body: { status: "revoked" } },
    Configs: { LIST_QUERY: "mandate_status=revoked&limit=100" },
  },
  // Known product bug: a negative limit answers 500 HE_00 instead of a 4xx, so
  // this keeps failing until it is fixed. The error code expected is a guess.
  PmMandateListNegativeLimit: {
    Response: failed(400, "IR_06", "limit must not be negative"),
    Configs: { LIST_QUERY: "limit=-1" },
  },
  // --- revoke ---
  PmMandateRevoke: {
    Response: { status: 200, body: { status: "revoked" } },
  },
  PmMandateRevokeAgain: {
    Response: {
      status: 400,
      body: {
        error: {
          code: "HE_03",
          message: "Mandate Validation Failed",
          reason: "Mandate has already been revoked",
        },
      },
    },
  },
  PmMandateRevokeUnknown: {
    Response: mandateNotFound,
    Configs: { MANDATE_ID: "man_nonexistent" },
  },
  PmMandateRevokeNoAuth: {
    Response: noApiKey,
    Configs: { NO_AUTH: true },
  },
};

export const pmGet = {
  // A card saved by a deposit is persistent and owned by the player.
  PmGetPersistentOwnedByCustomer: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { CUSTOMER_MATCHES_STATE: true },
  },
  // The card typed again in a session is the card already saved.
  PmGetFirstCardAgain: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { SAME_PM_AS: "playerCard1PmId" },
  },
  PmGetNotFound: {
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
  },
  PmGetVolatile: {
    Response: { status: 200, body: { storage_type: "volatile" } },
  },
  // After a consented CIT the saved card carries the network transaction id.
  PmGetCarriesNtid: {
    Response: { status: 200, body: {} },
    Configs: { EXPECT_NTID: true },
  },
  // network_tokenization_data is filled asynchronously, so only the field's
  // presence is part of the contract at the first read.
  PmGetNetworkTokenizationField: {
    Response: { status: 200, body: {} },
    Configs: { EXPECT_PROPERTY: "network_tokenization_data" },
  },
  PmGetPersistent: {
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};

export const pmDelete = {
  PmDeleteMitSource: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "deletedMitPaymentMethodId" },
  },
  // Known product gap: a volatile PM can be retrieved but DELETE answers 404,
  // so it cannot be deleted. The correct 200 is expected so this keeps
  // failing until that is fixed.
  PmDeleteVolatileLifecycle: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "volatileLifecyclePmId" },
  },
  PmDeleteVolatileAlreadyDeleted: {
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PM_ID_KEY: "volatileLifecyclePmId" },
  },
};

export const pmSavedList = {
  // How many cards the player has saved.
  PmSavedListOne: { Response: { status: 200 }, Configs: { EXPECT_COUNT: 1 } },
  PmSavedListTwo: { Response: { status: 200 }, Configs: { EXPECT_COUNT: 2 } },
  // Volatile PMs never appear as saved methods.
  PmSavedListWithoutVolatile: {
    Response: { status: 200 },
    Configs: { NOT_LISTED_KEY: "volatileLifecyclePmId" },
  },
};

export const pmTokenDetails = {
  PmTokenDetailsUnknownToken: {
    Response: failed(
      404,
      "IR_37",
      "Payment method token either expired or does not exist"
    ),
    Configs: { TOKEN: "token_does_not_exist_0000" },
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
  PmCustomerBillingPersistent: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "billingPersistentReferenceId" },
  },
  PmCustomerBillingVolatile: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "billingVolatileReferenceId" },
  },
  PmCustomerCaptureFlow: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "captureReferenceId" },
  },
  PmCustomerThreeDsNegative: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "threeDsNegativeReferenceId" },
  },
  PmCustomerCardValidation: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "cardValidationReferenceId" },
  },
  PmCustomerPlayer: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "playerReferenceId" },
  },
  // Creating the same player id twice is rejected.
  PmCustomerPlayerDuplicate: {
    Request: player,
    Response: failed(
      400,
      "IR_12",
      "Customer with the given `customer_id` already exists"
    ),
    Configs: { REFERENCE_ID_KEY: "playerReferenceId" },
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
  PmCustomerNtidReference: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "ntidReferenceId" },
  },
  PmCustomerPlayerForUpdate: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "playerUpdateReferenceId" },
  },
  PmCustomerPlayerForVoid: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "playerVoidReferenceId" },
  },
};

// Deposit flow requests/responses for the v1 payment commands; the deposit
// amount is only known once the player picks it, so the intent starts at 0.
// A capture is only allowed from these states (payments/helpers.rs).
const notCapturable = (status) =>
  failed(
    400,
    "IR_14",
    `This Payment could not be captured because it has a payment.status of ${status}. The expected state is requires_capture, partially_captured_and_capturable, processing`
  );

export const pmDeposit = {
  PmDepositIntentBillingFullPersistent: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
      billing: {
        address: {
          line1: "1027 Sunset Dr",
          city: "Toronto",
          state: "ON",
          zip: "M5H2N2",
          country: "CA",
          first_name: "Joseph",
          last_name: "Doe",
        },
        phone: { number: "4165550100", country_code: "+1" },
        email: "qa.supergroup@example.com",
      },
      setup_future_usage: "on_session",
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  // Failures: a billing country that is not a country code is rejected when
  // the intent is created and when the payment is confirmed.
  PmDepositIntentBillingInvalidCountry: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
      billing: { address: { country: "ZZ" } },
    },
    Response: failed(400, "IR_06", "unknown variant `ZZ`"),
    Configs: {},
  },
  PmDepositConfirmInvalidBillingCountry: {
    Response: failed(400, "IR_06", "unknown variant `ZZ`"),
  },
  PmDepositIntentBillingPartialPersistent: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
      billing: { address: { country: "CA", zip: "M5H2N2" } },
      setup_future_usage: "on_session",
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  PmDepositIntentBillingNonePersistent: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
      setup_future_usage: "on_session",
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  PmDepositIntentBillingFullVolatile: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
      billing: {
        address: {
          line1: "1027 Sunset Dr",
          city: "Toronto",
          state: "ON",
          zip: "M5H2N2",
          country: "CA",
          first_name: "Joseph",
          last_name: "Doe",
        },
        phone: { number: "4165550100", country_code: "+1" },
        email: "qa.supergroup@example.com",
      },
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  PmDepositIntentBillingPartialVolatile: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
      billing: { address: { country: "CA", zip: "M5H2N2" } },
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  PmDepositIntentBillingNoneVolatile: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  PmDepositAmount1331: {
    Request: { amount: 1331, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1332: {
    Request: { amount: 1332, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1333: {
    Request: { amount: 1333, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1334: {
    Request: { amount: 1334, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1335: {
    Request: { amount: 1335, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1336: {
    Request: { amount: 1336, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositCapture1331: {
    Request: { amount_to_capture: 1331 },
    Response: { body: { status: "succeeded" } },
  },
  PmDepositCapture1332: {
    Request: { amount_to_capture: 1332 },
    Response: { body: { status: "succeeded" } },
  },
  PmDepositCapture1333: {
    Request: { amount_to_capture: 1333 },
    Response: { body: { status: "succeeded" } },
  },
  PmDepositCapture1334: {
    Request: { amount_to_capture: 1334 },
    Response: { body: { status: "succeeded" } },
  },
  PmDepositCapture1335: {
    Request: { amount_to_capture: 1335 },
    Response: { body: { status: "succeeded" } },
  },
  PmDepositCapture1336: {
    Request: { amount_to_capture: 1336 },
    Response: { body: { status: "succeeded" } },
  },
  PmDepositAmount1361: {
    Request: { amount: 1361, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1362: {
    Request: { amount: 1362, currency: "USD" },
    Response: { status: 200 },
  },
  // Nuvei's sandbox only challenges 3DS on larger amounts (0009 uses the same
  // 11500); a small amount completes frictionlessly.
  PmDepositAmount3dsChallenge: {
    Request: { amount: 11500, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositCaptureOverAmount: {
    Request: { amount_to_capture: 2000 },
    Response: { body: {} },
  },
  PmDepositCapturePartial500: {
    Request: { amount_to_capture: 500 },
    Response: { body: { amount_received: 500, status: "partially_captured" } },
  },
  PmDepositCaptureAgainAfterPartial: {
    Request: { amount_to_capture: 500 },
    Response: notCapturable("partially_captured"),
  },
  PmDepositCaptureWithoutAmount: {
    Request: {},
    Response: { body: { amount_received: 1362, status: "succeeded" } },
  },
  PmDepositCaptureAlreadyCaptured: {
    Request: { amount_to_capture: 1362 },
    Response: notCapturable("succeeded"),
  },
  PmDepositCaptureWhile3dsPending: {
    Request: { amount_to_capture: 11500 },
    Response: notCapturable("requires_customer_action"),
  },
  PmDepositRefundWhile3dsPending: {
    Request: { amount: 100, reason: "3ds pending refund attempt" },
    Response: { body: {} },
  },
  PmDepositVoidAbandoned3ds: {
    Response: { body: { status: "cancelled" } },
  },
  // --- 0013 variations: capture failures (payment at requires_capture) ---
  PmDepositCaptureUnknownPayment: {
    Request: { amount_to_capture: 100 },
    Response: failed(404, "HE_02", "Payment does not exist in our records"),
    Configs: { PAYMENT_ID: "pay_nonexistent" },
  },
  PmDepositCaptureNoApiKey: {
    Request: { amount_to_capture: 100 },
    Response: noApiKey,
    Configs: { NO_AUTH: true },
  },
  PmDepositCaptureWrongType: {
    Request: { amount_to_capture: "abc" },
    Response: deserializeError('invalid type: string "abc"'),
  },
  PmDepositCapture1363: {
    Request: { amount_to_capture: 1363 },
    Response: { body: { amount_received: 1363, status: "succeeded" } },
  },
  PmDepositAmount1363: {
    Request: { amount: 1363, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1364: {
    Request: { amount: 1364, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositCapture1364: {
    Request: { amount_to_capture: 1364 },
    Response: { body: { amount_received: 1364, status: "succeeded" } },
  },
  // --- void and refund state checks ---
  // The service accepts a cancel on a partially captured payment (200).
  PmDepositVoidAfterPartial: {
    Response: { status: 200, body: {} },
  },
  PmDepositRefundBeforeCapture: {
    Request: { amount: 100, reason: "refund before capture" },
    Response: failed(
      400,
      "IR_14",
      "This Payment could not be refund because it has a status of requires_capture. The expected state is succeeded, partially_captured"
    ),
  },
  PmDepositRefundPartial500: {
    Request: { amount: 500, reason: "partial refund after capture" },
    Response: { body: {} },
  },
  PmDepositRefundExceedsCaptured: {
    Request: { amount: 5000, reason: "refund above the captured amount" },
    Response: {
      status: 400,
      body: {
        error: { message: "The refund amount exceeds the amount captured" },
      },
    },
  },
  // --- saved card (pm id), manual capture, 200 ---
  PmDepositCapture1381: {
    Request: { amount_to_capture: 1381 },
    Response: { body: { amount_received: 1381, status: "succeeded" } },
  },
  PmDepositCapture1382: {
    Request: { amount_to_capture: 1382 },
    Response: { body: { amount_received: 1382, status: "succeeded" } },
  },
  PmDepositCapture1383: {
    Request: { amount_to_capture: 1383 },
    Response: { body: { amount_received: 1383, status: "succeeded" } },
  },
  PmDepositCaptureSaved200: {
    Request: { amount_to_capture: 200 },
    Response: { body: { amount_received: 200, status: "succeeded" } },
  },
  PmDepositCaptureSavedPartial100: {
    Request: { amount_to_capture: 100 },
    Response: { body: { amount_received: 100, status: "partially_captured" } },
  },
  PmDepositZeroAmountIntent: {
    Request: {
      amount: 0,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  // The deposit confirm carries the player's consent: under pay-then-vault the
  // card is volatile until a payment with customer_acceptance promotes it.
  // A cancelled payment cannot be confirmed.
  PmDepositConfirmCancelled: {
    Response: failed(
      400,
      "IR_16",
      "You cannot confirm this payment because it has status cancelled"
    ),
  },
  // A second confirm while the 3DS challenge is pending is not allowed.
  PmDepositConfirmWhile3dsPending: {
    Response: failed(
      400,
      "IR_16",
      "You cannot confirm this payment because it has status requires_customer_action"
    ),
  },
  PmDepositConfirmAcceptance: {
    Request: { customer_acceptance: customerAcceptance },
  },
  PmDepositAmount1311: {
    Request: { amount: 1311, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1312: {
    Request: { amount: 1312, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositAmount1342: {
    Request: { amount: 1342, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositCaptureSingleUseMandate: {
    Request: { amount_to_capture: 200 },
    Response: { body: { amount_received: 200, status: "succeeded" } },
  },
  PmDepositCapture1311: {
    Request: { amount_to_capture: 1311 },
    Response: { body: {} },
  },
  PmDepositCapture1312: {
    Request: { amount_to_capture: 1312 },
    Response: { body: {} },
  },
  PmDepositCapture1342: {
    Request: { amount_to_capture: 1342 },
    Response: { body: {} },
  },
  PmDepositVoidBeforeConfirm: {
    Response: { body: { status: "cancelled" } },
  },
  PmDepositVoidAfterAuthorisation: {
    Response: { body: { status: "cancelled" } },
  },
  // Voiding twice, voiding after a full capture, and updating a cancelled
  // intent are rejected.
  PmDepositAmount1313: {
    Request: { amount: 1313 },
    Response: { status: 200, body: { amount: 1313 } },
  },
  PmDepositAmount1314: {
    Request: { amount: 1314 },
    Response: { status: 200, body: { amount: 1314 } },
  },
  PmDepositAmount1315: {
    Request: { amount: 1315 },
    Response: { status: 200, body: { amount: 1315 } },
  },
  PmDepositAmount1316: {
    Request: { amount: 1316 },
    Response: { status: 200, body: { amount: 1316 } },
  },
  PmDepositCapture1313: {
    Request: { amount_to_capture: 1313 },
    Response: { body: {} },
  },
  PmDepositCapture1314: {
    Request: { amount_to_capture: 1314 },
    Response: { body: {} },
  },
  PmDepositCapture1315: {
    Request: { amount_to_capture: 1315 },
    Response: { body: {} },
  },
  PmDepositConfirmedRequiresCapture: {
    Response: { status: 200, body: { status: "requires_capture" } },
  },
  PmDepositVoidAgain: {
    Request: { cancellation_reason: "requested_by_customer" },
    Response: { status: [400, 422], body: {} },
  },
  PmDepositVoidAfterCapture: {
    Request: { cancellation_reason: "requested_by_customer" },
    Response: { status: [400, 422], body: {} },
  },
  PmDepositUpdateCancelled: {
    Request: { amount: 1342 },
    Response: { status: [400, 422], body: {} },
  },
  PmDepositAmount1344: {
    Request: { amount: 1344, currency: "USD" },
    Response: { status: 200 },
  },
  PmDepositCapture1344: {
    Request: { amount_to_capture: 1344 },
    Response: { body: {} },
  },
  // The vault token was used by another deposit.
  PmDepositConfirmUsedToken: {
    Response: { status: [400, 404, 422], body: {} },
  },
  PmDepositRefundVoided: {
    Request: { amount: 1342, reason: "void refund attempt" },
    Response: { body: {} },
  },
  // --- Update the deposit intent (POST /payments/{id}) ---
  PmDepositUpdateAmount1351: {
    Request: { amount: 1351 },
    Response: {
      status: 200,
      body: { amount: 1351, status: "requires_payment_method" },
    },
  },
  // Changing the amount after the card is tokenized is still allowed.
  PmDepositUpdateAmount1352: {
    Request: { amount: 1352 },
    Response: {
      status: 200,
      body: { amount: 1352, status: "requires_payment_method" },
    },
  },
  PmDepositUpdateBillingAndDescription: {
    Request: {
      description: "Deposit with updated billing",
      billing: {
        address: {
          line1: "111 Wellington St",
          city: "Ottawa",
          state: "ON",
          zip: "M5H2N2",
          country: "CA",
          first_name: "Joseph",
          last_name: "Doe",
        },
        phone: { number: "4165550100", country_code: "+1" },
        email: "qa.supergroup@example.com",
      },
    },
    Response: {
      status: 200,
      body: {
        description: "Deposit with updated billing",
        billing: { address: { city: "Ottawa" } },
      },
    },
  },
  PmDepositUpdateNegativeAmount: {
    Request: { amount: -100 },
    Response: { status: [400, 422], body: {} },
  },
  PmDepositUpdateInvalidCurrency: {
    Request: { currency: "XYZ" },
    Response: { status: [400, 422], body: {} },
  },
  PmDepositUpdateCaptureAutomatic: {
    Request: { capture_method: "automatic" },
    Response: { status: 200, body: { capture_method: "automatic" } },
  },
  // A payment that is already confirmed cannot be updated.
  PmDepositUpdateAfterConfirm: {
    Request: { amount: 1353 },
    Response: { status: [400, 422], body: {} },
  },
  // Adding setup_future_usage to an intent created without one.
  PmDepositUpdateSetupFutureUsage: {
    Request: { amount: 1354, setup_future_usage: "on_session" },
    Response: {
      status: 200,
      body: { amount: 1354, setup_future_usage: "on_session" },
    },
  },
  // The confirm of the updated intent charges the updated amount.
  PmDepositConfirmedUpdatedAmount: {
    Response: { status: 200, body: { status: "succeeded", amount: 1352 } },
  },
  PmDepositConfirmedUpdatedForCapture: {
    Response: {
      status: 200,
      body: { status: "requires_capture", amount: 1354 },
    },
  },
};

export const pmSessionGet = {
  PmSessionRetrieveAfterConfirm: {
    Response: {
      status: 200,
      body: {
        storage_type: "persistent",
        keep_alive: true,
        associated_payment_methods: [
          { payment_method_token: { type: "payment_method_session_token" } },
        ],
      },
    },
  },
  PmSessionListPaymentMethods: {
    Response: {
      status: 200,
      body: {
        customer_payment_methods: [{ payment_method_type: "card" }],
      },
    },
    Configs: { PATH: "/list-payment-methods" },
  },
  PmSessionRetrieveNoAuth: {
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { NO_AUTH: true },
  },
  PmSessionListNoAuth: {
    Response: failed(400, "IR_04", "Missing required param: Authorization"),
    Configs: { PATH: "/list-payment-methods", NO_AUTH: true },
  },
  PmSessionRetrieveWrongClientSecret: {
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { CLIENT_SECRET: "wrong_client_secret" },
  },
  PmSessionRetrieveUnknownSession: {
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: { SESSION_ID: "0a_pms_00000000000000000000000000000000" },
  },
  PmSessionListWrongClientSecret: {
    Response: failed(
      401,
      "IR_01",
      "API key not provided or invalid API key used"
    ),
    Configs: {
      PATH: "/list-payment-methods",
      CLIENT_SECRET: "wrong_client_secret",
    },
  },
};

// 0030: card field edge cases saved and then paid, and bad CVCs at confirm.
// Cards are ones the connector is known to accept; each is used once per
// customer, with only the field under test changed.
const edgeCard = (number, last4, overrides = {}, returned = {}) => ({
  Request: cardPm(
    "persistent",
    baseCard(number, { card_holder_name: cardHolder, ...overrides })
  ),
  Response: created("persistent", {}, { last4_digits: last4, ...returned }),
});

const currentMonth = String(new Date().getMonth() + 1).padStart(2, "0");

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

export const pmCardFields = {
  // A one-digit month is accepted at create (EX-06 in 0016); it must also pay.
  EdgeMonthOne: edgeCard("4000056655665556", "5556", { card_exp_month: "1" }),
  // Accents in the holder name must survive the save and the payment.
  EdgeHolderAccents: edgeCard(
    "4000056655670101",
    "0101",
    { card_holder_name: "José Ñúñez" },
    { card_holder_name: "José Ñúñez" }
  ),
  // A card that expires this month is still valid today.
  EdgeCurrentMonthExpiry: edgeCard("5555555555554444", "4444", {
    card_exp_month: currentMonth,
    card_exp_year: String(new Date().getFullYear()),
  }),
  // A CVC the router rejects on a raw card (PV-01..03) sent at confirm of a
  // saved card.
  // The router does not check the format of a saved card's CVC at confirm: the
  // payment is created and the connector (Nuvei, error 1019) rejects it, so the
  // answer is a 200 whose payment has failed.
  ConfirmCvcTwoDigits: cvcAtConfirm("12", connectorRejectedCvc),
  ConfirmCvcFiveDigits: cvcAtConfirm("12345", connectorRejectedCvc),
  ConfirmCvcLetters: cvcAtConfirm("abc", connectorRejectedCvc),
  // A card not paid before, for the case where the CVC is not read.
  EdgeCvcNotRead: edgeCard("4000056655669608", "9608"),
};

// 0017: profile flags the NTID MIT and network tokenization checks switch on.
export const pmProfile = {
  ConnectorAgnosticMitOn: {
    Request: { is_connector_agnostic_mit_enabled: true },
    Response: {
      status: 200,
      body: { is_connector_agnostic_mit_enabled: true },
    },
  },
  ConnectorAgnosticMitOff: {
    Request: { is_connector_agnostic_mit_enabled: false },
    Response: {
      status: 200,
      body: { is_connector_agnostic_mit_enabled: false },
    },
  },
  NetworkTokenizationOn: {
    Request: { is_network_tokenization_enabled: true },
    Response: { status: 200, body: { is_network_tokenization_enabled: true } },
  },
  NetworkTokenizationOff: {
    Request: { is_network_tokenization_enabled: false },
    Response: {
      status: 200,
      body: { is_network_tokenization_enabled: false },
    },
  },
};

// 0016: card field validation. Every request is the same card with one field
// changed; `rejected` entries are 400s, the others are accepted at create.
// `anyOf` entries are not pinned by the service's contract (a 200 or a 400),
// so only a 5xx fails them.
const rejected = { status: 400, body: {} };
const accepted = { status: 200, body: {} };
const anyOf = (...statuses) => ({ status: statuses, body: {} });
const fieldCard = (card = {}) => ({
  card_number: "4242424242424242",
  card_exp_month: "01",
  card_exp_year: "30",
  card_holder_name: "Joseph Doe",
  card_cvc: "100",
  ...card,
});
const fieldPm = (card, response, top = {}) => ({
  Request: {
    payment_method_type: "card",
    payment_method_subtype: "credit",
    storage_type: "persistent",
    payment_method_data: { card: fieldCard(card) },
    ...top,
  },
  Response: response,
});
const fieldConfirm = (card) => ({
  Request: {
    payment_method_type: "card",
    payment_method_subtype: "credit",
    payment_method_data: { card: fieldCard(card) },
  },
  Response: rejected,
});
// A payment with the raw card, confirmed in the same call.
const fieldPayment = (card, response, removed) => {
  const body = fieldCard(card);
  if (removed) {
    delete body[removed];
  }
  return {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      billing: fullBilling,
      browser_info: browserInfo,
      payment_method_data: { card: body },
    },
    Response: response,
  };
};
const cardNumberAsJsonNumber = fieldPm({}, rejected);
// Last month, as the month and year a card can carry.
const lastMonth = new Date(
  new Date().getFullYear(),
  new Date().getMonth() - 1,
  1
);
const previousMonth = String(lastMonth.getMonth() + 1).padStart(2, "0");
const previousYear = String(lastMonth.getFullYear());

export const pmCardValidation = {
  // --- card number ---
  CardNumberSevenDigits: fieldPm({ card_number: "4111111" }, rejected),
  CardNumberTwentyDigits: fieldPm(
    { card_number: "41111111111111111111" },
    rejected
  ),
  CardNumberLetters: fieldPm({ card_number: "4111abcd11111111" }, rejected),
  CardNumberHyphens: fieldPm({ card_number: "4111-1111-1111-1111" }, rejected),
  CardNumberEmpty: fieldPm({ card_number: "" }, rejected),
  CardNumberSpaces: fieldPm({ card_number: "4242 4242 4242 4242" }, accepted),
  CardNumberNineteenDigits: fieldPm(
    { card_number: "4000000000000000006" },
    accepted
  ),
  // The sandbox 3DS test card fails Luhn and is accepted outside production.
  CardNumberSandbox3ds: fieldPm({ card_number: "9000100111111111" }, accepted),
  CardNumberEightDigits: fieldPm({ card_number: "41111113" }, accepted),
  CardNumberAllZeros: fieldPm({ card_number: "0000000000000000" }, accepted),
  CardNumberAmexFourDigitCvc: fieldPm(
    { card_number: "378282246310005", card_cvc: "1234" },
    accepted
  ),
  // The number as a JSON number, not a string.
  CardNumberJsonNumber: {
    ...cardNumberAsJsonNumber,
    Configs: {
      RAW_BODY: JSON.stringify(cardNumberAsJsonNumber.Request).replace(
        '"4242424242424242"',
        "4242424242424242"
      ),
      NO_CUSTOMER: true,
    },
  },
  // --- expiry ---
  ExpiryMonthDoubleZero: fieldPm({ card_exp_month: "00" }, rejected),
  ExpiryMonthZero: fieldPm({ card_exp_month: "0" }, rejected),
  ExpiryMonthNegative: fieldPm({ card_exp_month: "-1" }, rejected),
  ExpiryMonthLetters: fieldPm({ card_exp_month: "ab" }, rejected),
  ExpiryMonthEmpty: fieldPm({ card_exp_month: "" }, rejected),
  ExpiryMonthSingleDigit: fieldPm({ card_exp_month: "1" }, accepted),
  ExpiryPreviousMonth: fieldPm(
    { card_exp_month: previousMonth, card_exp_year: previousYear },
    rejected
  ),
  ExpiryYearEmpty: fieldPm({ card_exp_year: "" }, rejected),
  ExpiryYearThreeDigits: fieldPm({ card_exp_year: "203" }, rejected),
  ExpiryYearOneDigit: fieldPm({ card_exp_year: "9" }, rejected),
  ExpiryYearLastYear: fieldPm({ card_exp_year: "2024" }, rejected),
  ExpiryYearFourDigits: fieldPm({ card_exp_year: "2030" }, accepted),
  ExpiryYearFarFuture: fieldPm({ card_exp_year: "2099" }, accepted),
  // --- CVC at create ---
  CvcTwoDigits: fieldPm({ card_cvc: "12" }, rejected),
  CvcFiveDigits: fieldPm({ card_cvc: "12345" }, rejected),
  CvcLetters: fieldPm({ card_cvc: "abc" }, rejected),
  CvcEmpty: fieldPm({ card_cvc: "" }, rejected),
  CvcFourDigitsOnVisa: fieldPm({ card_cvc: "1234" }, anyOf(200, 400)),
  // --- holder name, nick name, network, subtype ---
  HolderNameAccents: fieldPm(
    { card_holder_name: "José Ñúñez" },
    {
      status: 200,
      body: {
        payment_method_data: { card: { card_holder_name: "José Ñúñez" } },
      },
    }
  ),
  HolderNameThreeHundredCharacters: fieldPm(
    { card_holder_name: "A".repeat(300) },
    anyOf(200, 400)
  ),
  HolderNameOnlySpaces: fieldPm({ card_holder_name: "   " }, anyOf(200, 400)),
  HolderNameDigitsAndSymbols: fieldPm(
    { card_holder_name: "J0seph #1" },
    accepted
  ),
  NickNameThreeHundredCharacters: fieldPm({}, anyOf(200, 400), {
    nick_name: "N".repeat(300),
  }),
  // A declared network that does not match the BIN: rejected or re-derived.
  NetworkDoesNotMatchBin: fieldPm(
    { card_network: "AmericanExpress" },
    anyOf(200, 400)
  ),
  DebitSubtypeForCreditCard: fieldPm({}, anyOf(200, 400), {
    payment_method_subtype: "debit",
  }),
  // --- session confirm ---
  SessionConfirmLuhnFailure: fieldConfirm({ card_number: "4111111111111112" }),
  SessionConfirmMonthThirteen: fieldConfirm({ card_exp_month: "13" }),
  SessionConfirmCardNumberLetters: fieldConfirm({
    card_number: "4111abcd11111111",
  }),
  SessionConfirmCvcTwoDigits: fieldConfirm({ card_cvc: "12" }),
  // --- raw card in a payment (confirm: true) ---
  PaymentCvcTwoDigits: fieldPayment({ card_cvc: "12" }, rejected),
  PaymentCvcFiveDigits: fieldPayment({ card_cvc: "12345" }, rejected),
  PaymentCvcLetters: fieldPayment({ card_cvc: "abc" }, rejected),
  PaymentMonthThirteen: fieldPayment({ card_exp_month: "13" }, rejected),
  PaymentMonthLetters: fieldPayment({ card_exp_month: "ab" }, rejected),
  PaymentYearThreeDigits: fieldPayment({ card_exp_year: "203" }, rejected),
  PaymentLuhnFailure: fieldPayment(
    { card_number: "4111111111111112" },
    rejected
  ),
  PaymentCardNumberLetters: fieldPayment(
    { card_number: "4111abcd11111111" },
    rejected
  ),
  PaymentPreviousMonth: fieldPayment(
    { card_exp_month: previousMonth, card_exp_year: previousYear },
    rejected
  ),
  PaymentWithoutCvc: fieldPayment({}, anyOf(200, 400), "card_cvc"),
  PaymentExpiresThisMonth: fieldPayment(
    {
      card_exp_month: currentMonth,
      card_exp_year: String(new Date().getFullYear()),
    },
    accepted
  ),
};

// 0019: what the service must answer when a saved card is paid with no CVC,
// an empty CVC or a CVC, under `payments.requires_cvv`. A missing CVC must be
// a 4xx, never the 500 HE_00 seen today.
export const pmCvcAtConfirm = {
  // A wrong CVC is the connector's call: any answer but a server error.
  WrongCvcNotAServerError: cvcAtConfirm("999", {
    status: [200, 400, 402, 422],
    body: {},
  }),
  // Not sent at all, and sent as an empty string.
  MissingCvcRejected: cvcAtConfirm(null, { status: 400, body: {} }),
  // An empty string is sent on to the connector, which rejects it (1019): a
  // 200 whose payment has failed, unlike a missing CVC.
  EmptyCvcFailsAtConnector: cvcAtConfirm("", connectorRejectedCvc),
};

// 0021: merchant-scoped fingerprint beyond 0020 (own merchant, flag on and off).
// A card is used once per customer, so a duplicate only appears where an entry
// says so.
const fpPersistent = (number, overrides = {}) =>
  cardPm("persistent", baseCard(number, overrides));
const fpCreated = { status: 200, body: { storage_type: "persistent" } };

export const pmFingerprint = {
  // The fingerprint depends on the card number: the same number with another
  // holder name, expiry and CVC for another customer is a new payment method
  // with the same fingerprint_id.
  CardBase: {
    Request: fpPersistent("4000056655668105"),
    Response: fpCreated,
    Configs: { SAVE_AS: "fpBasePmId", FINGERPRINT_SAVE_AS: "fpBase" },
  },
  CardOtherHolderAndExpiry: {
    Request: fpPersistent("4000056655668105", {
      card_holder_name: "Other Holder",
      card_exp_month: "12",
      card_exp_year: "2031",
      card_cvc: "999",
    }),
    Response: fpCreated,
    Configs: { DIFFERENT_PM_FROM: "fpBasePmId", FINGERPRINT_SAME_AS: "fpBase" },
  },
  // A card that is saved, paid and read back.
  CardPaid: {
    Request: fpPersistent("4000056655668204"),
    Response: fpCreated,
    Configs: { SAVE_AS: "fpPaidPmId", FINGERPRINT_SAVE_AS: "fpPaid" },
  },
  // Deleted and created again: a new payment method, the same fingerprint.
  CardToDelete: {
    Request: fpPersistent("4000056655668303"),
    Response: fpCreated,
    Configs: { SAVE_AS: "fpDeletedPmId", FINGERPRINT_SAVE_AS: "fpDeleted" },
  },
  CardRecreated: {
    Request: fpPersistent("4000056655668303"),
    Response: fpCreated,
    Configs: {
      DIFFERENT_PM_FROM: "fpDeletedPmId",
      FINGERPRINT_SAME_AS: "fpDeleted",
    },
  },
  // Created while the flag is off: no fingerprint. Created again once it is
  // on, the duplicate resolves to the same payment method.
  CardWhileOff: {
    Request: fpPersistent("4000056655668402"),
    Response: { status: 200, body: { fingerprint_id: null } },
    Configs: { SAVE_AS: "fpOffPmId" },
  },
  CardWhileOffThenOn: {
    Request: fpPersistent("4000056655668402"),
    Response: { status: 200, body: {} },
    Configs: { SAME_PM_AS: "fpOffPmId" },
  },
  // A different card created once the flag is back on has a fingerprint.
  CardAfterFlagOn: {
    Request: fpPersistent("4000056655668501"),
    Response: fpCreated,
    Configs: { FINGERPRINT_SAVE_AS: "fpAfterOn" },
  },
  // The first card of this spec for another merchant: the fingerprint is
  // scoped to the merchant, so it differs.
  CardBaseOtherMerchant: {
    Request: fpPersistent("4000056655668105"),
    Response: fpCreated,
    Configs: {
      FINGERPRINT_SAVE_AS: "fpOtherMerchant",
      FINGERPRINT_DIFFERENT_FROM: "fpBase",
    },
  },
  // Reads and delete that go with them.
  GetPaidCard: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { FINGERPRINT_SAME_AS: "fpPaid" },
  },
  // With the flag off a card saved with a fingerprint reads back without it:
  // the flag decides what is returned, not what is stored.
  GetPaidCardFlagOff: {
    Response: {
      status: 200,
      body: { storage_type: "persistent", fingerprint_id: null },
    },
  },
  DeleteCard: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "fpDeletedPmId" },
  },
};

// 0023: the setup_future_usage override (payments.should_override_setup_future_usage_to_off_session)
// scoped to other payment methods or types, with an explicit setup_future_usage,
// and switched on after the payment. One card per scenario. The test cards are
// debit cards.
const overrideCard = (number, saveAs) => ({
  Request: cardPm("persistent", baseCard(number)),
  Response: { status: 200, body: { storage_type: "persistent" } },
  Configs: { SAVE_AS: saveAs },
});
const noEligibleConnector = failed(
  400,
  "IR_39",
  "No eligible connector was found for the current payment method configuration"
);
// A plain payment with the saved card, charged straight away.
const overridePayment = (extra = {}, body = {}) => ({
  Request: {
    ...mitPayment,
    return_url: "https://hyperswitch.io",
    billing: fullBilling,
    browser_info: browserInfo,
    payment_method_data: { card_token: { card_cvc: "100" } },
    ...extra,
  },
  Response: { status: 200, body: { status: "succeeded", ...body } },
  Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
});
const overrideMit = (pmKey, response) => ({
  Request: mitByPmId,
  Response: response,
  Configs: { PM_ID_KEY: pmKey },
});
const eligibleForMit = {
  payment_method_tokenization_details: { is_eligible_for_mit_payment: true },
};

export const pmOverride = {
  // Scoped to Wallet while the card is paid: nothing is stored for the MIT.
  CardWalletScope: overrideCard("4000056655669103", "overrideWalletPmId"),
  PayWalletScope: overridePayment(),
  MitWalletScope: overrideMit("overrideWalletPmId", noEligibleConnector),
  // Scoped to Card and Credit, but the card is a debit card.
  CardCreditScope: overrideCard("4000056655669202", "overrideCreditPmId"),
  PayCreditScope: overridePayment(),
  MitCreditScope: overrideMit("overrideCreditPmId", noEligibleConnector),
  // Scoped to Card and Debit: the payment stores what an MIT needs.
  CardDebitScope: overrideCard("4000056655669301", "overrideDebitPmId"),
  PayDebitScope: overridePayment({}, eligibleForMit),
  MitDebitScope: overrideMit("overrideDebitPmId", {
    status: 200,
    body: { status: "succeeded" },
  }),
  // An explicit on_session payment is kept on_session on the intent, but the
  // override applies off_session to the attempt, so the MIT is eligible.
  CardExplicitOnSession: overrideCard(
    "4000056655669400",
    "overrideOnSessionPmId"
  ),
  PayExplicitOnSession: overridePayment(
    {
      setup_future_usage: "on_session",
      customer_acceptance: customerAcceptance,
    },
    { setup_future_usage: "on_session", ...eligibleForMit }
  ),
  MitExplicitOnSession: overrideMit("overrideOnSessionPmId", {
    status: 200,
    body: { status: "succeeded" },
  }),
  // The override is read when the payment is made: paid before it is switched
  // on, the card stays without a reusable id.
  CardPaidBeforeOverride: overrideCard("4000056655669509", "overrideLatePmId"),
  PayBeforeOverride: overridePayment(),
  MitPaidBeforeOverride: overrideMit("overrideLatePmId", noEligibleConnector),
};

// 0013: refunds of a payment made with a saved card (1000), and the refund
// failures. The refund statuses accepted are succeeded and pending.
const refundExceeds = failed(
  400,
  "IR_13",
  "The refund amount exceeds the amount captured"
);
export const pmRefund = {
  PaySaved1000: {
    Request: { ...volatilePayment, amount: 1000 },
    Response: { status: 200, body: { status: "succeeded", amount: 1000 } },
    Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
  },
  // No amount refunds the whole payment.
  Full: {
    Request: { reason: "QA full refund", refund_type: "instant" },
    Response: { status: 200, body: { amount: 1000 } },
    Configs: { REFUND_STATUS_ONE_OF: ["succeeded", "pending"] },
  },
  Retrieve: { Response: { status: 200, body: {} } },
  AgainAfterFull: {
    Request: { amount: 100, refund_type: "instant" },
    Response: { ...refundExceeds, status: [400, 422] },
  },
  ZeroAmount: {
    Request: { amount: 0, refund_type: "instant" },
    Response: failed(
      422,
      "IR_05",
      "amount contains invalid data. Expected format is positive integer"
    ),
  },
  NegativeAmount: {
    Request: { amount: -100, refund_type: "instant" },
    Response: failed(
      422,
      "IR_05",
      "amount contains invalid data. Expected format is positive integer"
    ),
  },
  Partial300: {
    Request: { amount: 300, refund_type: "instant" },
    Response: { status: 200, body: { amount: 300 } },
    Configs: { REFUND_STATUS_ONE_OF: ["succeeded", "pending"] },
  },
  Exceeds500: {
    Request: { amount: 500, refund_type: "instant" },
    Response: { ...refundExceeds, status: [400, 422] },
  },
  Remaining400: {
    Request: { amount: 400, refund_type: "instant" },
    Response: { status: 200, body: { amount: 400 } },
    Configs: { REFUND_STATUS_ONE_OF: ["succeeded", "pending"] },
  },
  ListThree: {
    Response: { status: 200, body: {} },
    Configs: { EXPECT_COUNT: 3 },
  },
  // A merchant refund_id may be used once.
  WithRefundId: {
    Request: { amount: 100, refund_type: "instant" },
    Response: { status: 200, body: { amount: 100 } },
    Configs: {
      REFUND_ID_KEY: "merchantRefundId",
      REFUND_STATUS_ONE_OF: ["succeeded", "pending"],
    },
  },
  DuplicateRefundId: {
    Request: { amount: 100, refund_type: "instant" },
    Response: { status: [400, 409, 422], body: {} },
    Configs: { REFUND_ID_KEY: "merchantRefundId" },
  },
  UnknownPayment: {
    Request: { refund_type: "instant" },
    Response: { status: [400, 404], body: {} },
    Configs: { PAYMENT_ID: "pay_doesnotexist0000000000" },
  },
};

// 0002: the billing on the saved card by the billing on the payment. The
// payment succeeds when the billing that reaches the connector is full: the
// request's own, or the saved card's when the request has none with an address
// (the prefer-request-billing flag is off). A card is paid once.
const gridBilling = {
  full: fullBilling,
  partial: { address: { country: "CA", zip: "M5H2N2" } },
  none: undefined,
};
const gridCards = [
  "4000056655673006",
  "4000056655673014",
  "4000056655673022",
  "4000056655673030",
  "4000056655673048",
  "4000056655673055",
  "4000056655673063",
  "4000056655673071",
  "4000056655673089",
  "4000056655673097",
];
const gridEntries = (() => {
  const gridKinds = ["full", "partial", "none"];
  const entries = {};
  gridKinds.forEach((saved, i) =>
    gridKinds.forEach((onPayment, j) => {
      const number = gridCards[i * 3 + j];
      const fullAtConnector = onPayment === "full" || saved === "full";
      entries[`Saved${saved}Payment${onPayment}`] = {
        Create: {
          Request: cardPm("persistent", baseCard(number), {
            billing: gridBilling[saved],
          }),
          Response: { status: 200, body: { storage_type: "persistent" } },
        },
        Pay: {
          Request: { ...volatilePayment, billing: gridBilling[onPayment] },
          Response: fullAtConnector
            ? { status: 200, body: { status: "succeeded" } }
            : { status: [200, 400], body: {} },
          Configs: {
            PAYMENT_TOKEN_KEY: "paymentMethodId",
            ...(fullAtConnector ? {} : { NOT_SUCCEEDED: true }),
          },
        },
      };
    })
  );
  // A manual-capture payment with no billing of its own, on a card saved with a
  // full billing: the saved billing reaches the connector.
  entries.SavedfullPaymentNoneManual = {
    Create: {
      Request: cardPm("persistent", baseCard(gridCards[9]), {
        billing: gridBilling.full,
      }),
      Response: { status: 200, body: { storage_type: "persistent" } },
    },
    Pay: {
      Request: {
        ...volatilePayment,
        billing: undefined,
        capture_method: "manual",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
          payment_method_data: {
            billing: { address: { city: "San Francisco" } },
          },
        },
      },
      Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
    },
  };
  return entries;
})();
export const pmBillingGrid = gridEntries;
