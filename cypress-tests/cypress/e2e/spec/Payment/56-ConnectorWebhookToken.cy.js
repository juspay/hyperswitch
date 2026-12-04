import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import * as utils from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";

const TOKENIZED_URL = /\/webhooks\/token\/([^/]+)\/[^/]+\/[^/]+\/[^/]+$/;

let globalState;
let connector;
let mcaId;
let initialUrl;
let rotatedUrl;

// Assumes the tenant's `connector_webhook_token` config is in `enforced` mode.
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
    });

  const connectorUrl = (suffix = "") =>
    `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/connectors/${mcaId}${suffix}`;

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
      initialUrl = response.body.webhook_url;
      expect(initialUrl).to.match(TOKENIZED_URL);
    });
  });

  it("MCA retrieve does not expose the webhook URL", () => {
    cy.request({
      method: "GET",
      url: connectorUrl(),
      headers: { "api-key": globalState.get("apiKey") },
    }).then((response) => {
      expect(response.status).to.eq(200);
      expect(response.body).to.not.have.property("webhook_url");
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

  it("Rotate webhook token returns a new tokenized URL", () => {
    cy.request({
      method: "POST",
      url: connectorUrl("/webhook-token/rotate"),
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      expect(response.status).to.eq(200);
      rotatedUrl = response.body.webhook_url;
      expect(rotatedUrl).to.match(TOKENIZED_URL);
      expect(rotatedUrl).to.not.eq(initialUrl);
    });
  });

  it("Old webhook URL is rejected after rotation", () => {
    postWebhook(initialUrl).then((response) => {
      expect(response.status).to.eq(401);
    });
  });

  it("Rotated webhook URL passes token authentication", () => {
    postWebhook(rotatedUrl).then((response) => {
      expect(response.status).to.not.eq(401);
    });
  });
});
