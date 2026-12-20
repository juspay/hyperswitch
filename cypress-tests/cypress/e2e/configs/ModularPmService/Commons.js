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
  // Saved cards for the refund tests in 0013 (one per payment, a card is paid
  // once).
  PmCreateRefundFull: {
    Request: cardPm("persistent", baseCard("4000056655671000")),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateRefundPartial: {
    Request: cardPm("persistent", baseCard("4000056655671018")),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
  PmCreateRefundIdempotency: {
    Request: cardPm("persistent", baseCard("4000056655671026")),
    Response: { status: 200, body: { storage_type: "persistent" } },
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

// Fields every payment on a saved card needs besides the amount and currency.
const volatilePayment = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "100" } },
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
};

export const pmPayment = {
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
};

const noApiKey = failed(
  401,
  "IR_01",
  "API key not provided or invalid API key used"
);

export const pmGet = {
  PmGetPersistent: {
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};

export const pmCustomer = {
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
  // A second confirm while the 3DS challenge is pending is not allowed.
  PmDepositConfirmWhile3dsPending: {
    Response: failed(
      400,
      "IR_16",
      "You cannot confirm this payment because it has status requires_customer_action"
    ),
  },
  PmDepositVoidAfterAuthorisation: {
    Request: { cancellation_reason: "Deposit abandoned after authorisation" },
    Response: { body: { status: "cancelled" } },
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
    Request: { cancellation_reason: "player_cancelled_deposit" },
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
  // --- void and refund state checks ---
  // The service accepts a cancel on a partially captured payment (200).
  PmDepositVoidAfterPartial: {
    Request: { cancellation_reason: "void after partial capture" },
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
  PmDepositCaptureSaved200: {
    Request: { amount_to_capture: 200 },
    Response: { body: { amount_received: 200, status: "succeeded" } },
  },
  PmDepositCaptureSavedPartial100: {
    Request: { amount_to_capture: 100 },
    Response: { body: { amount_received: 100, status: "partially_captured" } },
  },
};

// 0013: refunds of a payment made with a saved card (1000), and the refund
// failures. The refund statuses accepted are succeeded and pending.
const refundExceeds = failed(
  400,
  "IR_14",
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
    Response: { status: 400, body: {} },
  },
  NegativeAmount: {
    Request: { amount: -100, refund_type: "instant" },
    Response: { status: 400, body: {} },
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
