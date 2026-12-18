import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";

// `/webhooks/token/{token}/{connector_name}/{merchant_id}/{connector_id}`
const TOKENIZED_URL = /\/webhooks\/token\/([^/]+)\/[^/]+\/[^/]+\/[^/]+$/;

// Mirrors `MaskedWebhookUrl::new` (api_models::admin): every occurrence of the
// token is replaced by its first `MASKED_TOKEN_VISIBLE_CHARS` characters and
// `****`. Rebuilding the expected string exactly is what makes the one-time
// reveal contract testable -- a `contain("****")` check would also pass on a
// URL that masked the head and then leaked the rest of the token.
const MASKED_TOKEN_VISIBLE_CHARS = 4;
const maskedUrl = (url) => {
  const token = TOKENIZED_URL.exec(url)[1];
  return url.replaceAll(
    token,
    `${token.slice(0, MASKED_TOKEN_VISIBLE_CHARS)}****`
  );
};

let globalState;
let connector;
let mcaId;
let initialUrl;
let rotatedUrl;

// Assumes the tenant's `connector_webhook_token` config is in `enforced` mode
// (CI seeds it via .github/data/connector_webhook_token_config.sql).
//
// Chai renders its subject into the Cypress command log and into failure
// messages, so a bearer URL passed to `expect` leaks the token regardless of
// `log: false` on the request. Assert booleans with non-secret labels instead.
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
      expect(
        TOKENIZED_URL.test(initialUrl),
        "MCA create reveals a tokenized webhook URL"
      ).to.be.true;
    });
  });

  it("MCA retrieve returns the webhook URL with a masked token", () => {
    cy.request({
      method: "GET",
      url: connectorUrl(),
      headers: { "api-key": globalState.get("apiKey") },
    }).then((response) => {
      expect(response.status).to.eq(200);
      expect(
        response.body.secure_webhook_url === maskedUrl(initialUrl),
        "retrieve returns the revealed URL masked exactly, leaking no more than the first four token characters"
      ).to.be.true;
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
      expect(
        TOKENIZED_URL.test(rotatedUrl),
        "rotate returns a tokenized webhook URL"
      ).to.be.true;
      expect(
        rotatedUrl === initialUrl,
        "candidate webhook URL differs from the original"
      ).to.be.false;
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

  it("Parseable webhook on the rotated URL authenticates without adopting", () => {
    // The `{}` probe above dies in connector parsing, so it never reaches the
    // promotion guard in core/webhooks/incoming.rs -- it only proves that an
    // unparseable body cannot promote. This body is a real connector webhook,
    // so it parses and reaches process_webhook_business_logic, where neither
    // adoption proof can hold: it is unsigned, so source verification fails,
    // and it references no payment of this freshly created merchant, so the
    // forced sync cannot complete either. That exercises the guard itself.
    const webhookBody = structuredClone(
      fixtures.IncomingWebhookBody.webhookBodies[connector]["payment"]
    );
    const contentType =
      getConnectorDetails(connector)["webhook"]?.contentType ||
      "application/json";

    cy.request({
      method: "POST",
      url: rotatedUrl,
      headers: { "Content-Type": contentType },
      body:
        contentType === "application/x-www-form-urlencoded"
          ? Object.entries(webhookBody)
              .map(
                ([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`
              )
              .join("&")
          : webhookBody,
      failOnStatusCode: false,
      log: false,
    }).then((response) => {
      expect(
        response.status === 401,
        "candidate token authenticates the request"
      ).to.be.false;
    });
  });

  it("Probing the rotated URL does not promote it", () => {
    // Neither request on the rotated URL carried adoption proof, so the active
    // token must not have been moved to retiring: nothing for revoke to drop.
    tokenAdminCall("/webhook-token/revoke").then((response) => {
      expect(response.status).to.eq(200);
      expect(response.body.revoked).to.eq(false);
    });
  });

  it("MCA retrieve still shows the original URL as active", () => {
    cy.request({
      method: "GET",
      url: connectorUrl(),
      headers: { "api-key": globalState.get("apiKey") },
    }).then((response) => {
      expect(response.status).to.eq(200);
      // Equality against the exactly masked original proves the active token
      // is unchanged, i.e. the candidate was never promoted.
      expect(
        response.body.secure_webhook_url === maskedUrl(initialUrl),
        "the original token is still the active one"
      ).to.be.true;
      expect(response.body.retiring_webhook_url).to.not.exist;
    });
  });
});
