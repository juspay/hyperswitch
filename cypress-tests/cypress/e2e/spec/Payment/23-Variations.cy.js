import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCardValidation,
  pmCustomer,
  pmSession,
  pmCardFields,
} from "../../configs/Payment/ModularPm";

let modularPmGlobalState;
let globalState;
let paymentIntentBody;
let paymentCreateConfirmBody;

describe("Corner cases", () => {
  context("[Payment] Invalid Info", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    beforeEach("seed global state", () => {
      paymentIntentBody = Cypress._.cloneDeep(fixtures.createPaymentBody);
      paymentCreateConfirmBody = Cypress._.cloneDeep(
        fixtures.createConfirmPaymentBody
      );
    });

    it("[Payment] Invalid card number", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidCardNumber"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Invalid expiry month", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidExpiryMonth"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Invalid expiry year", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidExpiryYear"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Invalid card CVV", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidCardCvv"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Invalid currency", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidCurrency"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Invalid capture method", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidCaptureMethod"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Invalid payment method", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidPaymentMethod"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Invalid `amount_to_capture`", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["InvalidAmountToCapture"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] Missing required params", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["MissingRequiredParam"];

      cy.createConfirmPaymentTest(
        paymentIntentBody,
        data,
        "three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] return_url - too long", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "return_url_variations"
      ]["return_url_too_long"];
      cy.createConfirmPaymentTest(
        paymentCreateConfirmBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] return_url - invalid format", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "return_url_variations"
      ]["return_url_invalid_format"];
      cy.createConfirmPaymentTest(
        paymentCreateConfirmBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );
    });

    it("[Payment] mandate_id - too long", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "mandate_id_too_long"
      ];
      cy.createConfirmPaymentTest(
        paymentCreateConfirmBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );
    });
  });

  context("[Payment] Confirm w/o PMD", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent -> Confirm payment intent", () => {
      let shouldContinue = true;

      cy.step("Create payment intent", () => {
        const paymentIntentBody = Cypress._.cloneDeep(
          fixtures.createPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PaymentIntent"];

        cy.createPaymentIntentTest(
          paymentIntentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Confirm payment intent", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Confirm payment intent");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PaymentIntentErrored"];

        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      });
    });
  });

  context("[Payment] Capture greater amount", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent and confirm -> Retrieve payment -> Capture call", () => {
      let shouldContinue = true;

      cy.step("Create payment intent and confirm", () => {
        const paymentCreateConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSManualCapture"];

        cy.createConfirmPaymentTest(
          paymentCreateConfirmBody,
          data,
          "no_three_ds",
          "manual",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSManualCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Capture call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Capture call");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["CaptureGreaterAmount"];

        cy.captureCallTest(fixtures.captureBody, data, globalState);
      });
    });
  });

  context("[Payment] Capture successful payment", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent and confirm -> Retrieve payment -> Capture call", () => {
      let shouldContinue = true;

      cy.step("Create payment intent and confirm", () => {
        const paymentCreateConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.createConfirmPaymentTest(
          paymentCreateConfirmBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Capture call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Capture call");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["CaptureCapturedAmount"];

        cy.captureCallTest(fixtures.captureBody, data, globalState);
      });
    });
  });

  context("[Payment] Confirm successful payment", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent and confirm -> Retrieve payment -> Confirm call", () => {
      let shouldContinue = true;

      cy.step("Create payment intent and confirm", () => {
        const paymentCreateConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.createConfirmPaymentTest(
          paymentCreateConfirmBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Confirm call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Confirm call");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ConfirmSuccessfulPayment"];

        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      });
    });
  });

  context("[Payment] Void successful payment", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent and confirm -> Retrieve payment -> Void call", () => {
      let shouldContinue = true;

      cy.step("Create payment intent and confirm", () => {
        const paymentCreateConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.createConfirmPaymentTest(
          paymentCreateConfirmBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Void call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Void call");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Void"];
        const commonData = getConnectorDetails(globalState.get("commons"))[
          "card_pm"
        ]["Void"];

        const newData = {
          ...data,
          Response: utils.getConnectorFlowDetails(
            data,
            commonData,
            "ResponseCustom"
          ),
        };

        cy.voidCallTest(fixtures.voidBody, newData, globalState);
      });
    });
  });

  context("[Payment] 3DS with greater capture", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    afterEach("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent and confirm -> Retrieve payment -> Handle redirection -> Retrieve payment -> Capture call", () => {
      let shouldContinue = true;

      cy.step("Create payment intent and confirm", () => {
        const paymentCreateConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["3DSManualCapture"];

        cy.createConfirmPaymentTest(
          paymentCreateConfirmBody,
          data,
          "three_ds",
          "manual",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["3DSManualCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Handle redirection", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Handle redirection");
          return;
        }
        const expected_redirection = fixtures.confirmBody["return_url"];
        cy.handleRedirection(globalState, expected_redirection);
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["3DSManualCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Capture call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Capture call");
          return;
        }
        const data = getConnectorDetails(globalState.get("commons"))["card_pm"][
          "CaptureGreaterAmount"
        ];

        cy.captureCallTest(fixtures.captureBody, data, globalState);
      });
    });
  });

  context("[Payment] Refund exceeds captured Amount", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent and confirm -> Retrieve payment -> Refund call", () => {
      let shouldContinue = true;

      cy.step("Create payment intent and confirm", () => {
        const paymentCreateConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.createConfirmPaymentTest(
          paymentCreateConfirmBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Refund call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Refund call");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RefundGreaterAmount"];

        cy.refundCallTest(fixtures.refundBody, data, globalState);
      });
    });
  });

  context("[Payment] Refund unsuccessful payment", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Create payment intent and confirm -> Retrieve payment -> Refund call", () => {
      let shouldContinue = true;

      cy.step("Create payment intent and confirm", () => {
        const paymentCreateConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.createConfirmPaymentTest(
          paymentCreateConfirmBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Refund call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Refund call");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RefundGreaterAmount"];

        cy.refundCallTest(fixtures.refundBody, data, globalState);
      });
    });
  });

  context("Card-NoThreeDS fail payment flow test", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("create-payment-call-test -> Confirm No 3DS", () => {
      let shouldContinue = true;

      cy.step("create-payment-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PaymentIntent"];

        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Confirm No 3DS", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Confirm No 3DS");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSFailPayment"];

        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      });
    });
  });

  context("Duplicate Payment ID", () => {
    it("Create new payment -> Retrieve payment -> Create a payment with a duplicate payment ID", () => {
      let shouldContinue = true;

      cy.step("Create new payment", () => {
        const createConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.createConfirmPaymentTest(
          createConfirmBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve payment");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Create a payment with a duplicate payment ID", () => {
        if (!shouldContinue) {
          cy.task(
            "cli_log",
            "Skipping step: Create a payment with a duplicate payment ID"
          );
          return;
        }
        const createConfirmBody = Cypress._.cloneDeep(
          fixtures.createConfirmPaymentBody
        );
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["DuplicatePaymentID"];

        data.Request.payment_id = globalState.get("paymentID");

        cy.createConfirmPaymentTest(
          createConfirmBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
      });
    });
  });

  context("Duplicate Refund ID", () => {
    it("Create new payment -> retrieve-payment-call-test -> Create new refund -> Sync refund -> Create a refund with  a duplicate refund ID", () => {
      let shouldContinue = true;

      cy.step("Create new payment", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.createConfirmPaymentTest(
          fixtures.createConfirmPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("retrieve-payment-call-test", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: retrieve-payment-call-test");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      cy.step("Create new refund", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Create new refund");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PartialRefund"];

        cy.refundCallTest(fixtures.refundBody, data, globalState);

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Sync refund", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Sync refund");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["SyncRefund"];

        cy.syncRefundCallTest(data, globalState);

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Create a refund with  a duplicate refund ID", () => {
        if (!shouldContinue) {
          cy.task(
            "cli_log",
            "Skipping step: Create a refund with  a duplicate refund ID"
          );
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["DuplicateRefundID"];

        data.Request.refund_id = globalState.get("refundId");

        cy.refundCallTest(fixtures.refundBody, data, globalState);
      });
    });
  });

  context("Duplicate Customer ID", () => {
    let originalCustomerId;

    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
        originalCustomerId = globalState.get("customerId");
      });
    });

    after("flush global state", () => {
      // This context creates its own customers to test duplicate-ID
      // handling, overwriting globalState.customerId. Restore the original
      // customer before flushing so later specs don't inherit one scoped
      // to this test.
      globalState.set("customerId", originalCustomerId);
      cy.task("setGlobalState", globalState.data);
    });

    it("Create new customer -> Create a customer with a duplicate customer ID", () => {
      cy.step("Create new customer", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      cy.step("Create a customer with a duplicate customer ID", () => {
        const customerData = fixtures.customerCreateBody;
        customerData.customer_id = globalState.get("customerId");

        cy.createCustomerCallTest(customerData, globalState);
      });
    });
  });

  context("Confirm Payment with Invalid Publishable Key", () => {
    it("Create Payment Intent -> Confirm payment with invalid publishable key", () => {
      let shouldContinue = true;

      cy.step("Create Payment Intent", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PaymentIntent"];

        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Confirm payment with invalid publishable key", () => {
        if (!shouldContinue) {
          cy.task(
            "cli_log",
            "Skipping step: Confirm payment with invalid publishable key"
          );
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["InvalidPublishableKey"];

        const originalKey = globalState.get("publishableKey");
        //set invalid publishable key
        cy.then(() => globalState.set("publishableKey", "pk_snd_invalid_key"));
        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);

        // Restore key synchronously after test
        cy.then(() => globalState.set("publishableKey", originalKey));
      });
    });
  });

  context("Retrieve session token with invalid publishable key", () => {
    it("Create Payment Intent -> Session call with invalid publishable key", () => {
      let shouldContinue = true;

      cy.step("Create Payment Intent", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PaymentIntent"];

        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Session call with invalid publishable key", () => {
        if (!shouldContinue) {
          cy.task(
            "cli_log",
            "Skipping step: Session call with invalid publishable key"
          );
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["InvalidPublishableKey"];

        const originalKey = globalState.get("publishableKey");
        // set invalid publishable key
        cy.then(() => globalState.set("publishableKey", "pk_snd_invalid_key"));
        cy.sessionTokenCall(fixtures.sessionTokenBody, data, globalState);

        // Restore key synchronously after test
        cy.then(() => globalState.set("publishableKey", originalKey));
      });
    });
  });
});

// Modular Payment Method Service (73-ModularPmCardFieldValidationMatrix), runs only with PM_FLOW=modular
// The lettered CN-/EX-/CVC-/HN-/SC-/PV- field-validation cases from the
// Supergroup_Modular_PM collection's "05 - Request & card data validations"
// folders (b-g) that aren't already covered by 60-ModularPmPMCreateValidations.cy.js.
// Table-driven: each row is a case label and the config entry holding the card
// with the one field changed and the expected outcome.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Card field validation matrix", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own merchant and customer, so put the
  // shared state back when they are done: the legacy specs that follow keep
  // using the merchant, API key and customer they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmFlow(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
        return;
      }
      modularPmGlobalState.set(
        "cardValidationReferenceId",
        `s2s_validation_${Date.now()}`
      );
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  // Each row creates a payment method from the entry and checks the outcome.
  const createCases = (rows) =>
    rows.forEach(([label, entry]) => {
      it(label, () => {
        cy.pmCreateTest(pmCardValidation[entry], modularPmGlobalState);
      });
    });

  context("Setup - customer", () => {
    it("Customer create call", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerCardValidation,
        modularPmGlobalState
      );
    });
  });

  context("Card number", () => {
    createCases([
      ["CN-01 7 digits (below min 8)", "CardNumberSevenDigits"],
      ["CN-02 20 digits (above max 19)", "CardNumberTwentyDigits"],
      ["CN-03 letters", "CardNumberLetters"],
      ["CN-04 hyphens", "CardNumberHyphens"],
      ["CN-05 empty", "CardNumberEmpty"],
      ["CN-07 spaces (stripped)", "CardNumberSpaces"],
      ["CN-08 19-digit max length, Luhn valid", "CardNumberNineteenDigits"],
      ["CN-10 8-digit Luhn-valid (min length)", "CardNumberEightDigits"],
      [
        "CN-12 sandbox 3DS test card that fails Luhn is accepted outside production",
        "CardNumberSandbox3ds",
      ],
      ["CN-11 all zeros (passes Luhn)", "CardNumberAllZeros"],
      [
        "CN-09 Amex 15-digit card with 4-digit CVC -> 200",
        "CardNumberAmexFourDigitCvc",
      ],
      [
        "CN-06 card_number sent as a JSON number -> 400",
        "CardNumberJsonNumber",
      ],
    ]);
  });

  context("Expiry month / year", () => {
    createCases([
      ["EX-01 month 00", "ExpiryMonthDoubleZero"],
      ["EX-02 month 0", "ExpiryMonthZero"],
      ["EX-03 month -1", "ExpiryMonthNegative"],
      ["EX-04 month letters (ab)", "ExpiryMonthLetters"],
      ["EX-05 empty month", "ExpiryMonthEmpty"],
      ["EX-06 single-digit month 1 -> 200", "ExpiryMonthSingleDigit"],
      ["EX-07 empty year", "ExpiryYearEmpty"],
      ["EX-08 3-digit year 203", "ExpiryYearThreeDigits"],
      ["EX-09 1-digit year 9", "ExpiryYearOneDigit"],
      ["EX-10 last year, 4-digit", "ExpiryYearLastYear"],
      ["EX-11 previous month -> 400 card expired", "ExpiryPreviousMonth"],
      ["EX-13 4-digit year 2030 -> 200", "ExpiryYearFourDigits"],
      ["EX-14 far-future year 2099 -> 200", "ExpiryYearFarFuture"],
    ]);
  });

  context("CVC (PM create)", () => {
    createCases([
      ["CVC-01 2-digit CVC -> 400", "CvcTwoDigits"],
      ["CVC-02 5-digit CVC -> 400", "CvcFiveDigits"],
      ["CVC-03 letters in CVC (abc) -> 400", "CvcLetters"],
      ["CVC-04 empty CVC string -> 400", "CvcEmpty"],
      ["CVC-05 4-digit CVC on a Visa card", "CvcFourDigitsOnVisa"],
    ]);
  });

  context("Holder name, nick name, network", () => {
    createCases([
      [
        "HN-01 Holder name with accents (José Ñúñez) -> 200, returned unchanged",
        "HolderNameAccents",
      ],
      ["HN-02 Holder name 300 characters", "HolderNameThreeHundredCharacters"],
      ["HN-03 Holder name only spaces", "HolderNameOnlySpaces"],
      [
        "HN-04 Holder name with digits / symbols (J0seph #1)",
        "HolderNameDigitsAndSymbols",
      ],
      ["HN-05 Nick name 300 characters", "NickNameThreeHundredCharacters"],
      [
        "HN-06 card_network AmericanExpress sent for a Visa number",
        "NetworkDoesNotMatchBin",
      ],
      [
        "HN-07 Debit subtype for a credit card number",
        "DebitSubtypeForCreditCard",
      ],
    ]);
  });

  context("Session confirm card validations", () => {
    beforeEach(() => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionPersistent,
        modularPmGlobalState
      );
    });

    [
      [
        "SC-01 Luhn-invalid card in session confirm -> 400",
        "SessionConfirmLuhnFailure",
      ],
      [
        "SC-02 Month 13 in session confirm -> 400",
        "SessionConfirmMonthThirteen",
      ],
      [
        "SC-03 Letters in card number in session confirm -> 400",
        "SessionConfirmCardNumberLetters",
      ],
      ["SC-04 2-digit CVC in session confirm", "SessionConfirmCvcTwoDigits"],
    ].forEach(([label, entry]) => {
      it(label, () => {
        cy.pmSessionConfirmTest(pmCardValidation[entry], modularPmGlobalState);
      });
    });
  });

  context("Raw payment request card validations (v1, confirm: true)", () => {
    [
      ["PV-01 2-digit CVC -> 400", "PaymentCvcTwoDigits"],
      ["PV-02 5-digit CVC -> 400", "PaymentCvcFiveDigits"],
      ["PV-03 letters in CVC -> 400", "PaymentCvcLetters"],
      ["PV-04 month 13 -> 400", "PaymentMonthThirteen"],
      ["PV-05 month letters -> 400", "PaymentMonthLetters"],
      ["PV-06 3-digit year -> 400", "PaymentYearThreeDigits"],
      ["PV-07 previous month -> 400 card expired", "PaymentPreviousMonth"],
      ["PV-08 Luhn fail -> 400", "PaymentLuhnFailure"],
      ["PV-09 letters in number -> 400", "PaymentCardNumberLetters"],
      ["PV-10 Raw card without card_cvc", "PaymentWithoutCvc"],
      [
        "PV-11 Raw card, current month expiry -> succeeds",
        "PaymentExpiresThisMonth",
      ],
    ].forEach(([label, entry]) => {
      it(label, () => {
        cy.pmPaymentTest(pmCardValidation[entry], modularPmGlobalState);
      });
    });
  });
});

// Modular Payment Method Service (87-ModularPmCardFieldVariations), runs only with PM_FLOW=modular
// Follow-up to 0016 (card field validation). 0016 only checks that bad values
// are rejected at create; this spec pays with the edge values that are
// accepted, sends bad CVCs when paying with a saved card, and checks the two
// flags that bear on those rules: `payments.requires_cvv` (is the CVC read at
// all) and `system.should_call_pm_modular_service` (is validation the
// service's or the router's). The merchant is its own, so the flags do not
// leak into other specs.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Card field variations", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own merchant and customer, so put the
  // shared state back when they are done: the legacy specs that follow keep
  // using the merchant, API key and customer they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;
  const setRequiresCvv = (value) =>
    cy.setSuperpositionConfig(
      modularPmGlobalState,
      "payments.requires_cvv",
      value,
      {
        provider_merchant_id: modularPmGlobalState.get("merchantId"),
        processor_merchant_id: modularPmGlobalState.get("merchantId"),
      }
    );
  const setModular = (value) =>
    cy.setSuperpositionConfigs(
      modularPmGlobalState,
      { "system.should_call_pm_modular_service": value },
      { organization_id: modularPmGlobalState.get("organizationId") }
    );

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmFlow(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
        return;
      }
      if (!modularPmGlobalState.get("superpositionBaseUrl")) {
        cy.task("cli_log", "Superposition not configured — skipping the spec");
        modularPmSpecShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  context("Setup - merchant, api key, connector account and customer", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(
        fixtures.merchantCreateBody,
        modularPmGlobalState
      );
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, modularPmGlobalState);
    });

    it("Connector create call", () => {
      cy.createConnectorCallTest(
        "payment_processor",
        fixtures.createConnectorBody,
        payment_methods_enabled,
        modularPmGlobalState
      );
    });

    it("Customer create call", () => {
      cy.customerCreateCall(modularPmGlobalState, fixtures.customerCreate);
    });

    it("org - enable the modular payment method service", () => {
      setModular(true);
    });
  });

  context("Edge values that are accepted at create, then paid", () => {
    it("Expiry month '1' -> pay with pm_id -> retrieve", () => {
      cy.pmCreateTest(pmCardFields.EdgeMonthOne, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.EdgeMonthOne,
        modularPmGlobalState
      );
    });

    it("Holder name with accents -> pay with pm_id -> retrieve", () => {
      cy.pmCreateTest(pmCardFields.EdgeHolderAccents, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.EdgeHolderAccents,
        modularPmGlobalState
      );
    });

    it("Card that expires this month -> pay with pm_id -> retrieve", () => {
      cy.pmCreateTest(
        pmCardFields.EdgeCurrentMonthExpiry,
        modularPmGlobalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.EdgeCurrentMonthExpiry,
        modularPmGlobalState
      );
    });
  });

  // requires_cvv is on by default; the CVC at confirm is read and checked.
  context("Bad CVC at confirm, requires_cvv on", () => {
    it("merchant - requires_cvv on", () => {
      setRequiresCvv(true);
    });

    [
      ["2-digit CVC", pmCardFields.ConfirmCvcTwoDigits],
      ["5-digit CVC", pmCardFields.ConfirmCvcFiveDigits],
      ["letters in the CVC", pmCardFields.ConfirmCvcLetters],
    ].forEach(([label, entry]) => {
      it(`Saved card paid with ${label} fails at the connector`, () => {
        cy.pmCreateTest(pmCardFields.EdgeMonthOne, modularPmGlobalState);
        cy.pmSavedCardConfirmTest(
          fixtures.modularPmServicePaymentsCall,
          entry,
          modularPmGlobalState
        );
      });
    });
  });

  context("Bad CVC at confirm, requires_cvv off", () => {
    it("merchant - requires_cvv off", () => {
      setRequiresCvv(false);
    });

    // requires_cvv decides whether a CVC is required, not whether one that is
    // sent is used, so the connector still receives the malformed CVC.
    it("Saved card paid with a 2-digit CVC still fails at the connector", () => {
      cy.pmCreateTest(pmCardFields.EdgeCvcNotRead, modularPmGlobalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.ConfirmCvcTwoDigits,
        modularPmGlobalState
      );
    });

    it("merchant - requires_cvv back on", () => {
      setRequiresCvv(true);
    });
  });

  // The raw-card rules (PV-01..PV-09 in 0016) live in the router; they must
  // hold when the modular service is off.
  context("Raw card validation with the modular service off", () => {
    it("org - modular payment method service off", () => {
      setModular(false);
    });

    [
      ["2-digit CVC", "PaymentCvcTwoDigits"],
      ["month 13", "PaymentMonthThirteen"],
      ["Luhn failure", "PaymentLuhnFailure"],
    ].forEach(([label, entry]) => {
      it(`Raw card with ${label} is still rejected`, () => {
        cy.pmPaymentTest(pmCardValidation[entry], modularPmGlobalState);
      });
    });

    it("org - modular payment method service back on", () => {
      setModular(true);
    });
  });
});
