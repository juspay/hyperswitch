import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";

let globalState;
let connector;
let expectedIntentStatus;
let authenticationType;
let confirmConfigKey;

describe("Payment Webhook Tests", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        connector = globalState.get("connectorId");
        const useThreeDSFlow = connector === "noon";
        authenticationType = useThreeDSFlow ? "three_ds" : "no_three_ds";
        confirmConfigKey = useThreeDSFlow
          ? "3DSAutoCapture"
          : "No3DSAutoCapture";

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
        authenticationType,
        "automatic",
        globalState
      );
    });

    it("payment_methods-call-test", () => {
      cy.paymentMethodsCallTest(globalState);
    });

    it("Confirm payment", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ][confirmConfigKey];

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
