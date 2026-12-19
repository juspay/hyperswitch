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

// Error response the service is expected to return. Json deserialize errors
// carry a position suffix, so those messages are matched by substring
// (`defaultErrorHandler` does the same).
const failed = (status, code, message) => ({
  status,
  body: { error: { code, message } },
});

const deserializeError = (message) =>
  failed(400, "IR_06", `Json deserialize error: ${message}`);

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
