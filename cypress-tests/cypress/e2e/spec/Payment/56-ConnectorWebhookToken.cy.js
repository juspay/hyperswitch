import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import * as utils from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";

// `/webhooks/token/{token}/{connector_name}/{merchant_id}/{connector_id}`
const TOKENIZED_URL = /\/webhooks\/token\/([^/]+)\/[^/]+\/[^/]+\/[^/]+$/;

let globalState;
let connector;
let mcaId;
let initialUrl;
let rotatedUrl;

// Assumes the tenant's `connector_webhook_token` config is in `enforced` mode
// (CI seeds it via .github/data/connector_webhook_token_config.sql).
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

  const postWebhook = (url) =>
    cy.request({
      method: "POST",
      url,
      headers: { "Content-Type": "application/json" },
      body: {},
      failOnStatusCode: false,
      log: false,
    });

  const connectorUrl = (suffix = "") =>
    `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/connectors/${mcaId}${suffix}`;

  const tokenAdminCall = (suffix) =>
    cy.request({
      method: "POST",
      url: connectorUrl(suffix),
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      log: false,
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
      mcaId = response.body.merchant_connector_id;
      initialUrl = response.body.secure_webhook_url;
      expect(initialUrl).to.match(TOKENIZED_URL);
    });
  });

  it("MCA retrieve returns the webhook URL with a masked token", () => {
    cy.request({
      method: "GET",
      url: connectorUrl(),
      headers: { "api-key": globalState.get("apiKey") },
    }).then((response) => {
      expect(response.status).to.eq(200);
      expect(response.body.secure_webhook_url).to.match(TOKENIZED_URL);
      expect(response.body.secure_webhook_url).to.contain("****");
      expect(response.body.secure_webhook_url).to.not.eq(initialUrl);
      expect(response.body.retiring_webhook_url).to.not.exist;
    });
  });

  it("Generate is rejected when a token was already minted on create", () => {
    tokenAdminCall("/webhook-token/generate").then((response) => {
      expect(response.status).to.eq(400);
    });
  });

  it("Legacy webhook URL is rejected in enforced mode", () => {
    postWebhook(
      `${globalState.get("baseUrl")}/webhooks/${globalState.get("merchantId")}/${mcaId}`
    ).then((response) => {
      expect(response.status).to.eq(401);
    });
  });

  it("Webhook URL with a wrong token is rejected", () => {
    postWebhook(
      initialUrl.replace(TOKENIZED_URL.exec(initialUrl)[1], crypto.randomUUID())
    ).then((response) => {
      expect(response.status).to.eq(401);
    });
  });

  it("Rotate webhook token returns a candidate tokenized URL", () => {
    tokenAdminCall("/webhook-token/rotate").then((response) => {
      expect(response.status).to.eq(200);
      rotatedUrl = response.body.webhook_url;
      expect(rotatedUrl).to.match(TOKENIZED_URL);
      expect(rotatedUrl).to.not.eq(initialUrl);
    });
  });

  it("Old webhook URL still passes token authentication after rotation", () => {
    postWebhook(initialUrl).then((response) => {
      expect(response.status).to.not.eq(401);
    });
  });

  it("Rotated webhook URL passes token authentication as a candidate", () => {
    postWebhook(rotatedUrl).then((response) => {
      expect(response.status).to.not.eq(401);
    });
  });

  it("Probing the rotated URL does not promote it", () => {
    // The dummy request above authenticated with the candidate token but
    // carried no adoption proof, so the active token must not have been
    // moved to retiring: there is nothing for revoke to drop.
    tokenAdminCall("/webhook-token/revoke").then((response) => {
      expect(response.status).to.eq(200);
      expect(response.body.revoked).to.eq(false);
    });
  });

  it("MCA retrieve still shows the original URL as active", () => {
    const initialToken = TOKENIZED_URL.exec(initialUrl)[1];

    cy.request({
      method: "GET",
      url: connectorUrl(),
      headers: { "api-key": globalState.get("apiKey") },
    }).then((response) => {
      expect(response.status).to.eq(200);
      expect(response.body.secure_webhook_url).to.contain(
        `${initialToken.slice(0, 4)}****`
      );
      expect(response.body.retiring_webhook_url).to.not.exist;
    });
  });
});
