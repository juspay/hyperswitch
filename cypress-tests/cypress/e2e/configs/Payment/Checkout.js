const successfulNo3DSCardDetails = {
  card_number: "4242424242424242",
  card_exp_month: "01",
  card_exp_year: "50",
  card_holder_name: "joseph Doe",
  card_cvc: "123",
};

const successfulThreeDSTestCardDetails = {
  card_number: "372688581899681",
  card_exp_month: "12",
  card_exp_year: "30",
  card_holder_name: "joseph Doe",
  card_cvc: "1000",
};

const customerAcceptance = {
  acceptance_type: "offline",
  accepted_at: "1963-05-03T04:07:52.723Z",
  online: {
    ip_address: "127.0.0.1",
    user_agent: "amet irure esse",
  },
};

const aftIndividualSenderDetails = {
  type: "individual",
  first_name: "John",
  last_name: "Doe",
  date_of_birth: "1990-01-31",
  address: {
    line1: "1 Main Street",
    line2: "Flat 2",
    city: "London",
    state: "London",
    zip: "SW1A 1AA",
    country: "GB",
    first_name: "John",
    last_name: "Doe",
  },
  email: "john.doe@example.com",
  phone: {
    number: "7123456789",
    country_code: "+44",
  },
  reference_id: "sender_ref_001",
  source_of_funds: "debit",
};

const aftCorporateSenderDetails = {
  type: "corporate",
  company_name: "Acme Ltd",
  address: {
    line1: "10 Business Park",
    city: "London",
    state: "London",
    zip: "EC1A 1BB",
    country: "GB",
  },
  email: "treasury@acme.com",
  phone: {
    number: "2071234567",
    country_code: "+44",
  },
  reference_id: "corp_sender_001",
  source_of_funds: "deposit_account",
};

const aftPaymentDetails = {
  amount: 6000,
  currency: "USD",
  customer_acceptance: null,
  setup_future_usage: null,
  is_account_funded_transaction: true,
  recipient_details: {
    account: {
      type: "card",
      card_number: "4242424242424242",
    },
    address: {
      line1: "10 Downing Street",
      city: "London",
      state: "London",
      zip: "SW1A 2AA",
      country: "GB",
      first_name: "Jane",
      last_name: "Doe",
    },
  },
};

const aftSenderDetailsResponses = {
  Individual: {
    type: "individual",
    first_name: "John",
    last_name: "Doe",
    address: {
      city: "London",
      country: "GB",
      line1: "1 Main Street",
      line2: "Flat 2",
      line3: null,
      zip: "SW1A 1AA",
      state: "London",
      first_name: "John",
      last_name: "Doe",
      origin_zip: null,
    },
    phone: {
      number: "********89",
      country_code: "+44",
    },
    email: "jo******@example.com",
  },
  Corporate: {
    type: "corporate",
    company_name: "Acme Ltd",
    address: {
      city: "London",
      country: "GB",
      line1: "10 Business Park",
      line2: null,
      line3: null,
      zip: "EC1A 1BB",
      state: "London",
      first_name: null,
      last_name: null,
      origin_zip: null,
    },
    phone: {
      number: "********67",
      country_code: "+44",
    },
    email: "tr******@acme.com",
  },
};

const getAftRequest = (senderDetails, card) => ({
  ...aftPaymentDetails,
  ...(card
    ? {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card,
        },
      }
    : {}),
  sender_details: senderDetails,
  connector_metadata: {
    checkout: {
      purpose_of_payment: "wallet top-up",
    },
  },
});

const getAftMandateRequest = (senderDetails, card) => ({
  ...getAftRequest(senderDetails, card),
  authentication_type: "no_three_ds",
  customer_acceptance: customerAcceptance,
  setup_future_usage: "off_session",
  mandate_data: null,
});

const getAftMitRequest = (senderDetails) => ({
  ...getAftRequest(senderDetails),
  mit_category: "installment",
});

const getAftScenario = (request, senderType, status) => ({
  Request: request,
  Response: {
    status: 200,
    body: {
      status,
      sender_details: aftSenderDetailsResponses[senderType],
    },
  },
});

const failedNo3DSCardDetails = {
  card_number: "4276038578596818",
  card_exp_month: "03",
  card_exp_year: "30",
  card_holder_name: "joseph Doe",
  card_cvc: "737",
};

// Checkout.com partial authorization test card (provided via sandbox dashboard)
const partialAuthCardDetails = {
  card_number: "4757337282365488",
  card_exp_month: "12",
  card_exp_year: "2027",
  card_holder_name: "CL-BRW2",
  card_cvc: "152",
};

const parPositiveCardDetails = {
  card_number: "4242424242424242",
  card_exp_month: "01",
  card_exp_year: "50",
  card_holder_name: "joseph Doe",
  card_cvc: "123",
};

const parNegativeCardDetails = {
  card_number: "378282246310005",
  card_exp_month: "12",
  card_exp_year: "30",
  card_holder_name: "joseph Doe",
  card_cvc: "1000",
};

const singleUseMandateData = {
  customer_acceptance: customerAcceptance,
  mandate_type: {
    single_use: {
      amount: 8000,
      currency: "USD",
    },
  },
};

const multiUseMandateData = {
  customer_acceptance: customerAcceptance,
  mandate_type: {
    multi_use: {
      amount: 8000,
      currency: "USD",
    },
  },
};

export const connectorDetails = {
  card_pm: {
    // Override, not Commons' generic 4111111111111111 card - full objects, since mergeConnectorDetails only fills in a key when it's entirely missing.
    ExternalSurchargeConfirm: {
      ExpectSurcharge: { surcharge_percentage: 3 },
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulNo3DSCardDetails },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ExternalSurchargeManualConfirm: {
      ExpectSurcharge: { surcharge_percentage: 3 },
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulNo3DSCardDetails },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    // "processing" means nothing settled yet, so net_amount (with surcharge) is still capturable, not the base amount.
    ExternalSurchargePartialCapture: {
      Request: {
        amount_to_capture: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
          amount: 6000,
          amount_capturable: 6180,
          amount_received: null,
        },
      },
    },
    PaymentIntent: {
      Request: {
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    PaymentIntentWithShippingCost: {
      Request: {
        currency: "USD",
        shipping_cost: 50,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          shipping_cost: 50,
          amount: 6000,
        },
      },
    },
    PaymentIntentOffSession: {
      Request: {
        amount: 6000,
        authentication_type: "no_three_ds",
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    PaymentMethodIdMandateNo3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    PaymentMethodIdMandateNo3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MITManualCapture: {
      Request: {
        amount: 6000,
        mit_category: "unscheduled",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    PaymentConfirmWithShippingCost: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          shipping_cost: 50,
          amount: 6000,
        },
      },
    },
    "3DSManualCapture": {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    "3DSAutoCapture": {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    No3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
          payment_method_data: {},
        },
      },
    },
    No3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method_data: {},
        },
      },
    },
    AFTNo3DSIndividualAutoCapture: getAftScenario(
      getAftRequest(aftIndividualSenderDetails, successfulNo3DSCardDetails),
      "Individual",
      "succeeded"
    ),
    AFTNo3DSCorporateAutoCapture: getAftScenario(
      getAftRequest(aftCorporateSenderDetails, successfulNo3DSCardDetails),
      "Corporate",
      "succeeded"
    ),
    AFT3DSIndividualAutoCapture: getAftScenario(
      getAftRequest(
        aftIndividualSenderDetails,
        successfulThreeDSTestCardDetails
      ),
      "Individual",
      "requires_customer_action"
    ),
    AFT3DSCorporateAutoCapture: getAftScenario(
      getAftRequest(
        aftCorporateSenderDetails,
        successfulThreeDSTestCardDetails
      ),
      "Corporate",
      "requires_customer_action"
    ),
    AFTNo3DSIndividualMandateAutoCapture: getAftScenario(
      getAftMandateRequest(
        aftIndividualSenderDetails,
        successfulNo3DSCardDetails
      ),
      "Individual",
      "succeeded"
    ),
    AFTNo3DSCorporateMandateAutoCapture: getAftScenario(
      getAftMandateRequest(
        aftCorporateSenderDetails,
        successfulNo3DSCardDetails
      ),
      "Corporate",
      "succeeded"
    ),
    AFTIndividualMITAutoCapture: getAftScenario(
      getAftMitRequest(aftIndividualSenderDetails),
      "Individual",
      "succeeded"
    ),
    AFTCorporateMITAutoCapture: getAftScenario(
      getAftMitRequest(aftCorporateSenderDetails),
      "Corporate",
      "succeeded"
    ),
    PARPositiveNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: parPositiveCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_account_reference: "dynamic_par",
        },
      },
    },
    PARNegativeNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: parNegativeCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_account_reference: null,
        },
      },
    },
    AuthCodeNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method_data: {},
        },
      },
    },
    Capture: {
      Request: {
        amount_to_capture: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
          amount: 6000,
          amount_capturable: 6000,
          amount_received: null,
        },
      },
    },
    PartialCapture: {
      Request: {
        amount_to_capture: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
          amount: 6000,
          amount_capturable: 6000,
          amount_received: null,
        },
      },
    },
    MultipleCapture: {
      Request: {
        amount_to_capture: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MultipleCapturePartial: {
      Request: {
        amount_to_capture: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MultipleCaptureFinal: {
      Request: {
        amount_to_capture: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MultipleCaptureRetrieve: {
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          amount: 6000,
          amount_capturable: 0,
          amount_received: 6000,
        },
      },
    },
    MultipleCaptureOvercapture: {
      Request: {
        amount_to_capture: 7000,
      },
      Response: {
        status: 422,
        body: {
          error: {
            type: "invalid_request",
            message: "amount_to_capture is greater than amount",
            code: "IR_06",
          },
        },
      },
    },
    Void: {
      Request: {},
      Response: {
        status: 200,
        body: {
          status: "cancelled",
        },
      },
    },
    VoidAfterConfirm: {
      Request: {},
      Response: {
        status: 200,
        body: {
          status: "processing",
          capture_method: "manual",
        },
      },
    },
    Refund: {
      Configs: {
        POLL_BEFORE: true,
      },
      Request: {
        amount: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    PartialRefund: {
      Configs: {
        POLL_BEFORE: true,
      },
      Request: {
        amount: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    manualPaymentRefund: {
      Configs: {
        POLL_BEFORE: true,
      },
      Request: {
        amount: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    manualPaymentPartialRefund: {
      Configs: {
        POLL_BEFORE: true,
      },
      Request: {
        amount: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    RefundInstant: {
      Request: {
        amount: 6000,
        refund_type: "instant",
      },
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    SyncRefund: {
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    SyncRefundScheduled: {
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    ZeroAuthMandate: {
      Request: {
        amount: 0,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ZeroAuthPaymentIntent: {
      Request: {
        amount: 0,
        setup_future_usage: "off_session",
        currency: "USD",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          setup_future_usage: "off_session",
        },
      },
    },
    ZeroAuthConfirmPayment: {
      Request: {
        amount: 0,
        payment_type: "setup_mandate",
        payment_method: "card",
        payment_method_type: "credit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUseNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "on_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUseNo3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "on_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    PaymentMethodIdMandate3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        authentication_type: "three_ds",
        customer_acceptance: customerAcceptance,
        mit_category: "unscheduled",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    PaymentMethodIdMandate3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        mandate_data: null,
        authentication_type: "three_ds",
        customer_acceptance: customerAcceptance,
        mit_category: "unscheduled",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    SaveCardConfirmAutoCaptureOffSession: {
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUseNo3DSAutoCaptureOffSession: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUseNo3DSManualCaptureOffSession: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    SaveCardConfirmManualCaptureOffSession: {
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MandateSingleUseNo3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: singleUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    MandateSingleUseNo3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: singleUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MandateMultiUseNo3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    MandateMultiUseNo3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MandateMultiUse3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MandateMultiUse3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    SaveCardUse3DSAutoCaptureOffSession: {
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    MITAutoCapture: {
      Request: {
        amount: 6000,
        mit_category: "unscheduled",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    MITAutoCaptureWithCustomerAcceptance: {
      Request: {
        amount: 6000,
        mit_category: "unscheduled",
        customer_acceptance: {
          acceptance_type: "offline",
          accepted_at: "1963-05-03T04:07:52.723Z",
          online: {
            ip_address: "127.0.0.1",
            user_agent: "amet irure esse",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    No3DSFailPayment: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: failedNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "2005C",
          error_message: "Transaction not supported/blocked by issuer",
        },
      },
    },
    ManualRetryPaymentDisabled: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 400,
        body: {
          type: "invalid_request",
          message:
            "You cannot confirm this payment because it has status failed, you can enable `manual_retry` in profile to try this payment again",
          code: "IR_16",
        },
      },
    },
    ManualRetryPaymentEnabled: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method: "card",
          attempt_count: 2,
        },
      },
    },
    ManualRetryPaymentCutoffExpired: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 400,
        body: {
          type: "invalid_request",
          message:
            "You cannot confirm this payment using `manual_retry` because the allowed duration has expired",
          code: "IR_16",
        },
      },
    },
    PaymentIntentWithBillingDescriptor: {
      Request: {
        currency: "USD",
        billing_descriptor: {
          name: "Juspay",
          city: "San Francisco",
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    PaymentConfirmWithBillingDescriptor: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          billing_descriptor: {
            name: "Juspay",
            city: "San Francisco",
            phone: null,
            statement_descriptor: null,
            statement_descriptor_suffix: null,
            reference: null,
          },
        },
      },
    },
    L2L3Data: {
      Request: {
        currency: "USD",
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        billing_descriptor: {
          name: "Juspay",
          city: "San Francisco",
        },
        order_tax_amount: 500,
        shipping_cost: 100,
        order_details: [
          {
            product_name: "Test Product",
            quantity: 1,
            amount: 6000,
          },
        ],
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    PartnerMerchantIdentifier: {
      Request: {
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
        billing: {
          address: {
            line1: "1467",
            line2: "Harrison Street",
            line3: "Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "joseph",
            last_name: "Doe",
          },
        },
        partner_merchant_identifier_details: {
          partner_details: {
            name: "TestPartner",
            version: "1.0.0",
            integrator: "TestIntegrator123",
          },
          merchant_details: {
            name: "TestMerchantApp",
            version: "2.0.0",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          partner_merchant_identifier_details: {
            partner_details: {
              name: "TestPartner",
              version: "1.0.0",
              integrator: "TestIntegrator123",
            },
            merchant_details: {
              name: "TestMerchantApp",
              version: "2.0.0",
            },
          },
        },
      },
    },
    PartnerMerchantIdentifierConfirm: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    PaymentIntentPartialAuth: {
      Request: {
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
        amount: 1000,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    PartialAuth: {
      Request: {
        amount: 1000,
        payment_method: "card",
        payment_method_data: {
          card: partialAuthCardDetails,
        },
        enable_partial_authorization: true,
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "partially_captured",
        },
      },
    },
    ConnectorIntentMetadata: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        connector_metadata: {
          checkout: {
            purpose_of_payment: "wallet top-up",
          },
        },
      },
      // Non-AFT payment: purpose_of_payment is optional at the API level, but
      // hyperswitch validates the connector_metadata schema (unknown fields are
      // rejected with IR_06) and echoes connector_metadata back on the payment
      // response. The payment itself proceeds as a standard card payment and
      // succeeds.
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          connector_metadata: {
            apple_pay: null,
            airwallex: null,
            noon: null,
            braintree: null,
            adyen: null,
            peachpayments: null,
            santander: null,
            paypal: null,
            worldpayxml: null,
            worldpayraft: null,
            checkout: {
              purpose_of_payment: "wallet top-up",
            },
            stripe: null,
            jpmorgan: null,
            rapyd: null,
          },
        },
      },
    },
    ConnectorIntentMetadataMissing: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        is_account_funded_transaction: true,
        connector_metadata: null,
      },
      // With the AFT flag set, connector_metadata.checkout.purpose_of_payment
      // becomes a required field: hyperswitch rejects the payment with IR_04
      // before the recipient_details validation is reached, so this negative
      // is asserted without recipient_details.
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            message:
              "Missing required param: connector_metadata.checkout.purpose_of_payment",
            code: "IR_04",
          },
        },
      },
    },
    ConnectorIntentMetadataUnknownField: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: null,
        customer: {
          date_of_birth: "1990-01-31",
        },
        connector_metadata: {
          checkout: {
            purpose_of_payment: "wallet top-up",
            unknown_field: "x",
          },
        },
      },
      Response: {
        status: 400,
        body: {
          error: {
            error_type: "invalid_request",
            message:
              "Json deserialize error: unknown field `unknown_field`, expected `purpose_of_payment`",
            code: "IR_06",
          },
        },
      },
    },
  },
};
