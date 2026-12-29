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
const achWithout = (key) => {
  const request = achPm();
  delete request.payment_method_data.bank_debit.ach[key];
  return request;
};

export const pmCreateAdditional = {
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
  // --- ACH bank debit: field validations ---
  PmCreateAchAccountNumberMissing: {
    Request: achWithout("account_number"),
    Response: deserializeError("missing field `account_number`"),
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
};
