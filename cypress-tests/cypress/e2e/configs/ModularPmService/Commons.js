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

const card = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "07",
  card_exp_year: "2030",
  ...overrides,
});

// payment_method_subtype is not pinned: the service derives credit/debit from
// the card BIN, so it differs between test cards.
const created = (storageType, extraBody = {}) => ({
  status: 200,
  body: {
    payment_method_type: "card",
    storage_type: storageType,
    ...extraBody,
  },
});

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
        error: { code: "IR_29", message: "cannot be created as volatile" },
      },
    },
  },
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
      status: 200,
      body: {
        payment_method_type: "card",
        payment_method_subtype: "credit",
        storage_type: "persistent",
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
        error: { code: "IR_29", message: "cannot be created as volatile" },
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
        error: { code: "IR_29", message: "cannot be created as volatile" },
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
          message: "No Google Pay resource is configured",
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
          message: "No Apple Pay certificate is configured",
        },
      },
    },
  },
};
