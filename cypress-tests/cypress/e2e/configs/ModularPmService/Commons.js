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

// Error response the service is expected to return. Json deserialize errors
// carry a position suffix, so those messages are matched by substring
// (`defaultErrorHandler` does the same).
const failed = (status, code, message) => ({
  status,
  body: { error: { code, message } },
});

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

const customerAcceptance = {
  acceptance_type: "offline",
  accepted_at: "1963-05-03T04:07:52.723Z",
  online: { ip_address: "in sit", user_agent: "amet irure esse" },
};

const player = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
};

export const pmSession = {
  PmSessionPersistent: {
    Request: {
      billing: sessionBilling,
      storage_type: "persistent",
      keep_alive: true,
    },
    Response: sessionCreated("persistent", true),
  },
};

export const pmSessionConfirm = {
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
};

export const pmGet = {
  // A card saved by a deposit is persistent and owned by the player.
  PmGetPersistentOwnedByCustomer: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { CUSTOMER_MATCHES_STATE: true },
  },
  PmGetVolatile: {
    Response: { status: 200, body: { storage_type: "volatile" } },
  },
};

export const pmCustomer = {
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
};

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
};
