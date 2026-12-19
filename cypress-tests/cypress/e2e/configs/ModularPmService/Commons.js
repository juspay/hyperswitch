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

const mitPayment = {
  amount: 200,
  currency: "USD",
  confirm: true,
  capture_method: "automatic",
  authentication_type: "no_three_ds",
  payment_method: "card",
};

// Payment that establishes a mandate on a saved payment method.
const citRequest = {
  ...mitPayment,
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

export const pmCreate = {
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
};

export const pmPayment = {
  // A volatile PM has no durable record, so pm_id cannot address it.
  PmPaymentVolatileByPmId: {
    Request: { ...mitPayment },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PAYMENT_TOKEN_KEY: "volatileLifecyclePmId" },
  },
  PmPaymentVolatileCitMandate: {
    Request: citRequest,
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PAYMENT_TOKEN_KEY: "volatileMandatePmId" },
  },
  PmPaymentVolatileThreeDs: {
    Request: { ...mitPayment, authentication_type: "three_ds" },
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
    Configs: { PAYMENT_TOKEN_KEY: "volatileMandatePmId" },
  },
};

export const pmGet = {
  PmGetVolatile: {
    Response: { status: 200, body: { storage_type: "volatile" } },
  },
  PmGetNotFound: {
    Response: failed(
      404,
      "HE_02",
      "Payment method does not exist in our records"
    ),
  },
};

export const pmDelete = {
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
