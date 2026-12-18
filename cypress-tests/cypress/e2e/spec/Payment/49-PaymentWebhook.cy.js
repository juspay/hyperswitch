import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";

// `/webhooks/token/{token}/{connector_name}/{merchant_id}/{connector_id}`
const TOKENIZED_URL = /\/webhooks\/token\/[^/]+\/[^/]+\/[^/]+\/[^/]+$/;

let globalState;
let connector;
let expectedIntentStatus;
let webhookUrl;

describe("Payment Webhook Tests", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        connector = globalState.get("connectorId");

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
    ).then((response) => {
      webhookUrl = response.body.secure_webhook_url;
    });
  });

  context("NoThreeDS Manual payment flow test", () => {
    it("create-payment-call-test", () => {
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
    });

    it("payment_methods-call-test", () => {
      cy.paymentMethodsCallTest(globalState);
    });

    it("Confirm No 3DS", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["No3DSAutoCapture"];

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

      cy.IncomingWebhookTest(
        globalState,
        webhookBody,
        webhookConfig,
        webhookUrl
      );
    });

    it("Retrieve Payment Call Test", () => {
      cy.retrievePaymentCallTest({ globalState, expectedIntentStatus });
    });
  });

  // Rotation mints a candidate token: the old URL keeps authenticating, and
  // the candidate is promoted automatically when the connector is seen using
  // it (a webhook on the new URL that is source-verified or that completes a
  // sync against a live transaction). There is no manual promote endpoint.
  context("Webhook token rotation and automatic promotion", () => {
    let rotatedUrl;

    const postDummyWebhook = (url) =>
      cy.request({
        method: "POST",
        url,
        headers: { "Content-Type": "application/json" },
        body: {},
        failOnStatusCode: false,
        log: false,
      });

    before(() => {
      connector = globalState.get("connectorId");
    });

    it("Rotate webhook token returns a new tokenized URL", () => {
      cy.webhookTokenRotateCall(globalState).then((response) => {
        expect(response.status).to.eq(200);
        rotatedUrl = response.body.webhook_url;
        // Assert on booleans with non-secret labels: Chai renders the subject
        // into the Cypress command log and into failure messages, which would
        // put the bearer token there regardless of `log: false` on the request.
        expect(
          TOKENIZED_URL.test(rotatedUrl),
          "rotated webhook URL is tokenized"
        ).to.be.true;
        expect(
          rotatedUrl === webhookUrl,
          "rotated webhook URL differs from the original"
        ).to.be.false;
      });
    });

    it("Old webhook URL still authenticates after rotation", () => {
      postDummyWebhook(webhookUrl).then((response) => {
        expect(response.status).to.not.eq(401);
      });
    });

    it("Revoke before promotion has nothing to revoke", () => {
      // The candidate has not been adopted yet, so the active token has not
      // been moved to retiring: there is nothing for revoke to drop.
      cy.webhookTokenRevokeCall(globalState).then((response) => {
        expect(response.status).to.eq(200);
        expect(response.body.revoked).to.eq(false);
      });
    });

    it("Webhook on the rotated URL promotes the candidate", () => {
      const webhookBody = structuredClone(
        fixtures.IncomingWebhookBody.webhookBodies[connector]["payment"]
      );
      const webhookConfig = getConnectorDetails(connector)["webhook"];

      // The replayed webhook completes a sync against the live payment —
      // the adoption proof that promotes the candidate. Promotion itself is
      // asserted below through the retiring URL and revoke outcome (the
      // payment's status is not re-asserted here: async connectors may have
      // legitimately progressed it since the confirm).
      cy.IncomingWebhookTest(
        globalState,
        webhookBody,
        webhookConfig,
        rotatedUrl
      );
    });

    it("Old webhook URL still authenticates while retiring", () => {
      postDummyWebhook(webhookUrl).then((response) => {
        expect(response.status).to.not.eq(401);
      });
    });

    it("MCA retrieve shows the old URL retiring after promotion", () => {
      cy.request({
        method: "GET",
        url: `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/connectors/${globalState.get("merchantConnectorId")}`,
        headers: { "api-key": globalState.get("apiKey") },
      }).then((response) => {
        expect(response.status).to.eq(200);
        expect(response.body.secure_webhook_url).to.contain("****");
        expect(response.body.retiring_webhook_url).to.contain("****");
      });
    });

    it("Revoke drops the retiring webhook token", () => {
      cy.webhookTokenRevokeCall(globalState).then((response) => {
        expect(response.status).to.eq(200);
        expect(response.body.revoked).to.eq(true);
      });
    });

    it("Old webhook URL is rejected after revoke", () => {
      postDummyWebhook(webhookUrl).then((response) => {
        expect(response.status).to.eq(401);
      });
    });

    it("Rotated webhook URL still authenticates after revoke", () => {
      postDummyWebhook(rotatedUrl).then((response) => {
        expect(response.status).to.not.eq(401);
      });
    });
  });
});
