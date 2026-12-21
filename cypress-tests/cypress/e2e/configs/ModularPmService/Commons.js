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

export const pmCreate = {
  PmCreateMandateSource: {
    Request: cardPm("persistent", baseCard("4000000000000085")),
    Response: created(
      "persistent",
      {},
      {
        last4_digits: "0085",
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
};

export const pmPayment = {
  // Raw-card CIT: the card is sent in the payment itself, so the payment
  // establishes the mandate through the mandate flow and returns a mandate_id
  // (EXPECT_MANDATE_ID). This is the setup the list / get / revoke / MIT tests
  // use.
  PmPaymentRawCardCitMultiUse: {
    Request: {
      ...citRequest,
      payment_method_data: {
        card: baseCard("4000056655670101"),
      },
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
      payment_method_data: {
        card: baseCard("4000056655670101"),
      },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { EXPECT_MANDATE_ID: true },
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
