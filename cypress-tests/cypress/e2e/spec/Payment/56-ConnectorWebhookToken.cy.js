import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { isTokenized, withToken } from "../../../utils/webhookToken";

let globalState;
let connector;
let initialUrl;
let rotatedUrl;

// Assumes the tenant's `connector_webhook_token` config is in `enforced` mode
// (CI seeds it from .github/data/seeds/).
//
// Candidate promotion is deliberately absent here: there is no promote
// endpoint, and possession of the rotated URL alone must never promote it.
// The automatic promotion path (a webhook on the rotated URL completing a
// sync against a live payment) is covered in 49-PaymentWebhook.cy.js.
describe("Connector Webhook Token Tests", () => {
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

  it("MCA create returns a tokenized webhook URL", () => {
    cy.createConnectorCallTest(
      "payment_processor",
      structuredClone(fixtures.createConnectorBody),
      payment_methods_enabled,
      globalState
    ).then((response) => {
      initialUrl = response.body.secure_webhook_url;
      expect(
        isTokenized(initialUrl),
        "MCA create reveals a tokenized webhook URL"
      ).to.be.true;
    });
  });

  it("MCA retrieve returns the webhook URL with a masked token", () => {
    // The revealed URL is masked exactly: no more than the first four token
    // characters survive, which is the one-time reveal contract.
    cy.webhookUrlRetrieveCall(globalState, {
      activeUrl: initialUrl,
      retiringUrl: null,
    });
  });

  it("Generate is rejected when a token was already minted on create", () => {
    cy.webhookTokenGenerateCall(globalState, 400);
  });

  it("Legacy webhook URL is rejected in enforced mode", () => {
    cy.connectorWebhookAuthCall(
      `${globalState.get("baseUrl")}/webhooks/${globalState.get("merchantId")}/${globalState.get("merchantConnectorId")}`,
      { authenticates: false }
    );
  });

  it("Webhook URL with a wrong token is rejected", () => {
    cy.connectorWebhookAuthCall(withToken(initialUrl, crypto.randomUUID()), {
      authenticates: false,
    });
  });

  it("Rotate webhook token returns a candidate tokenized URL", () => {
    cy.webhookTokenRotateCall(globalState, initialUrl).then((response) => {
      rotatedUrl = response.body.webhook_url;
    });
  });

  it("Old webhook URL still passes token authentication after rotation", () => {
    cy.connectorWebhookAuthCall(initialUrl, { authenticates: true });
  });

  it("Rotated webhook URL passes token authentication as a candidate", () => {
    cy.connectorWebhookAuthCall(rotatedUrl, { authenticates: true });
  });

  it("Parseable webhook on the rotated URL authenticates without adopting", () => {
    // The `{}` probe above dies in connector parsing, so it never reaches the
    // promotion guard in core/webhooks/incoming.rs -- it only proves that an
    // unparseable body cannot promote. This body is a real connector webhook,
    // so it parses and reaches process_webhook_business_logic, where neither
    // adoption proof can hold: it is unsigned, so source verification fails,
    // and it references no payment of this freshly created merchant, so the
    // forced sync cannot complete either. That exercises the guard itself.
    cy.connectorWebhookAuthCall(rotatedUrl, {
      body: structuredClone(
        fixtures.IncomingWebhookBody.webhookBodies[connector]["payment"]
      ),
      contentType: getConnectorDetails(connector)["webhook"]?.contentType,
      authenticates: true,
    });
  });

  it("Probing the rotated URL does not promote it", () => {
    // Neither request on the rotated URL carried adoption proof, so the active
    // token must not have been moved to retiring: nothing for revoke to drop.
    cy.webhookTokenRevokeCall(globalState, false);
  });

  it("MCA retrieve still shows the original URL as active", () => {
    // The active URL can only change by promotion, so equality with the
    // exactly masked original is what proves the candidate was never adopted.
    cy.webhookUrlRetrieveCall(globalState, {
      activeUrl: initialUrl,
      retiringUrl: null,
    });
  });
});
