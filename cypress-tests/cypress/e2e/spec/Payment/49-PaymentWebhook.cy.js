import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";

const DEFAULT_WEBHOOK_PAYMENT_FLOW = {
  authenticationType: "no_three_ds",
  confirmConfigKey: "No3DSAutoCapture",
};

const CONNECTOR_WEBHOOK_PAYMENT_FLOWS = {
  // Noon's no-3DS configuration is disabled, so use its enabled 3DS flow.
  noon: {
    authenticationType: "three_ds",
    confirmConfigKey: "3DSAutoCapture",
  },
};

let globalState;
let connector;
let expectedIntentStatus;
let paymentFlow;

describe("Payment Webhook Tests", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        connector = globalState.get("connectorId");
        paymentFlow =
          CONNECTOR_WEBHOOK_PAYMENT_FLOWS[connector] ||
          DEFAULT_WEBHOOK_PAYMENT_FLOW;

        if (
          utils.shouldIncludeConnector(
            connector,
            utils.CONNECTOR_LISTS.INCLUDE.PAYMENTS_WEBHOOK
          )
        ) {
          skip = true;
        }
      })
      .then(() => {
        if (skip) {
          this.skip();
        }
      });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  it("merchant-create-call-test", () => {
    cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
  });

  it("api-key-create-call-test", () => {
    cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
  });

  it("Create merchant connector account", () => {
    const connectorBody = structuredClone(fixtures.createConnectorBody);

    cy.createConnectorCallTest(
      "payment_processor",
      connectorBody,
      payment_methods_enabled,
      globalState
    );
  });

  context("Payment flow test", () => {
    it("create-payment-call-test", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["PaymentIntent"];

      // This spec requires the transaction ID produced by this payment's
      // confirm call; never allow a value left by an earlier spec to be used.
      globalState.set("connectorTransactionID", null);

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        paymentFlow.authenticationType,
        "automatic",
        globalState
      );
    });

    it("payment_methods-call-test", () => {
      cy.paymentMethodsCallTest(globalState);
    });

    it("Confirm payment", () => {
      // getConnectorDetails returns this connector's expected request/response
      // and fills any missing configuration from Commons.
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ][paymentFlow.confirmConfigKey];

      cy.confirmCallTest(fixtures.confirmBody, data, true, globalState).then(
        () => {
          expectedIntentStatus = globalState.get("paymentIntentStatus");
        }
      );
    });
  });

  context("Webhook Processing - Status Update & Retrieval", () => {
    let paymentId;
    let merchantId;

    before(() => {
      connector = globalState.get("connectorId");
      merchantId = globalState.get("merchantId");
      paymentId = globalState.get("paymentID");
    });

    it("Update-payment_status", () => {
      const PaymentsManualUpdateRequestBody = {
        attempt_status: "pending",
        attempt_id: `${paymentId}_1`,
        merchant_id: merchantId,
        payment_id: paymentId,
      };

      cy.manualPaymentStatusUpdateTest(
        globalState,
        PaymentsManualUpdateRequestBody
      );
    });

    it("send-webhook", () => {
      // Clone webhook fixture
      const webhookBody = structuredClone(
        fixtures.IncomingWebhookBody.webhookBodies[connector]["payment"]
      );

      // Extract webhook configuration for the specified connector
      const webhookConfig = getConnectorDetails(connector)["webhook"];

      if (webhookConfig.TransactionIdConfig.source !== "paymentAttemptID") {
        expect(
          globalState.get("connectorTransactionID"),
          "connector transaction ID required to send payment webhook"
        ).to.be.a("string").and.not.be.empty;
      }

      cy.IncomingWebhookTest(globalState, webhookBody, webhookConfig);
    });

    it("Retrieve Payment Call Test", () => {
      cy.retrievePaymentCallTest({ globalState, expectedIntentStatus });
    });
  });
});
