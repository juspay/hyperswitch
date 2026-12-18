import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import {
  payment_methods_enabled,
  connectorDetails as paymentCommonDetails,
} from "../../configs/Payment/Commons";
const pmCollectLinkConnectorDetails = paymentCommonDetails.pm_collect_link;

let globalState;

// CI's egress IP can trip the edge's rate limit under concurrent connector
// runs; that 429 comes back from the edge, not the router, so retrying is
// the correct fix rather than asking infra to exempt the IP from the limit.
// Scoped to just this spec for now -- move to support/e2e.js once proven.
const RATE_LIMIT_STATUS_CODE = 429;
const RATE_LIMIT_MAX_RETRIES = 3;
const RATE_LIMIT_BASE_DELAY_MS = 1000;
const HTTP_METHODS = new Set([
  "GET",
  "POST",
  "PUT",
  "PATCH",
  "DELETE",
  "HEAD",
  "OPTIONS",
  "TRACE",
  "CONNECT",
]);

function normalizeRequestArgs(args) {
  if (args.length === 1) {
    const [first] = args;
    if (typeof first === "string") return { url: first };
    if (first && typeof first === "object") return { ...first };
  }
  if (args.length === 2) {
    const [first, second] = args;
    if (typeof first === "string" && HTTP_METHODS.has(first.toUpperCase())) {
      return { method: first, url: second };
    }
    return { url: first, body: second };
  }
  if (args.length === 3) {
    return { method: args[0], url: args[1], body: args[2] };
  }
  return { url: args[0] };
}

function requestWithRateLimitRetry(originalFn, opts, attempt = 0) {
  const shouldFailOnStatusCode = opts.failOnStatusCode !== false;

  return originalFn({ ...opts, failOnStatusCode: false }).then((response) => {
    if (
      response.status === RATE_LIMIT_STATUS_CODE &&
      attempt < RATE_LIMIT_MAX_RETRIES
    ) {
      const delayMs = RATE_LIMIT_BASE_DELAY_MS * 2 ** attempt;
      // eslint-disable-next-line no-console
      console.log(
        `[429-retry] attempt ${attempt + 1}/${RATE_LIMIT_MAX_RETRIES} after ${delayMs}ms for ${opts.method || "GET"} ${opts.url}`
      );
      // A queued cy command (cy.wait()) can't be invoked inside a .then()
      // chained off cy.request() -- Cypress.Promise.delay is a real promise,
      // not a queued command, so it doesn't hit that restriction.
      return Cypress.Promise.delay(delayMs).then(() =>
        requestWithRateLimitRetry(originalFn, opts, attempt + 1)
      );
    }

    // Not a 429 (or retries exhausted): replicate cy.request's own
    // failOnStatusCode behavior from the response we already have, instead
    // of re-issuing the request -- a second real call here would double
    // traffic (and any side effects) for every expected-failure assertion
    // that doesn't pass failOnStatusCode: false itself.
    if (shouldFailOnStatusCode && response.status >= 400) {
      throw new Error(
        `cy.request() failed on: ${opts.url}\n\nThe response we received from your web server had status code ${response.status}, which indicates that the request failed.\n\nIf you expect this status code, you should add 'failOnStatusCode: false' to this request.`
      );
    }

    return response;
  });
}

Cypress.Commands.overwrite("request", (originalFn, ...args) => {
  const opts = normalizeRequestArgs(args);
  return requestWithRateLimitRetry(originalFn, opts);
});

describe("Core flows", () => {
  context("Merchant core flows", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("merchant create call", () => {
      cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
    });

    it("merchant retrieve call", () => {
      cy.merchantRetrieveCall(globalState);
    });

    it("merchant list call", () => {
      cy.merchantListCall(globalState);
    });

    it("merchant update call", () => {
      cy.merchantUpdateCall(fixtures.merchantUpdateBody, globalState);
    });
  });

  context("API key core flows", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
    });

    it("API key update call", () => {
      cy.apiKeyUpdateCall(fixtures.apiKeyUpdateBody, globalState);
    });

    it("API key retrieve call", () => {
      cy.apiKeyRetrieveCall(globalState);
    });

    it("API key list call", () => {
      cy.apiKeyListCall(globalState);
    });
  });

  context("Customer core flows", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Customer create call", () => {
      cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
    });
    it("Customer list call", () => {
      cy.customerListCall(globalState);
    });

    it("Customer retrieve call", () => {
      cy.customerRetrieveCall(globalState);
    });

    it("Customer update call", () => {
      cy.customerUpdateCall(fixtures.customerUpdateBody, globalState);
    });
  });

  context("Merchant Connector Account core flows", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    context("Create Multiple Merchant Connector Accounts", () => {
      it("1st Connector create call", () => {
        // `globalState` can only be accessed in the `it` block
        const connector_id = globalState.data.connectorId;
        cy.createNamedConnectorCallTest(
          "payment_processor",
          fixtures.createConnectorBody,
          payment_methods_enabled,
          globalState,
          connector_id,
          "first_" + connector_id
        );
      });

      it("2nd Connector create call", () => {
        // `globalState` can only be accessed in the `it` block
        const connector_id = globalState.data.connectorId;
        cy.createNamedConnectorCallTest(
          "payment_processor",
          fixtures.createConnectorBody,
          payment_methods_enabled,
          globalState,
          connector_id,
          "second_" + connector_id
        );
      });
    });

    it("Connector create call", () => {
      cy.createConnectorCallTest(
        "payment_processor",
        fixtures.createConnectorBody,
        payment_methods_enabled,
        globalState
      );
    });

    it("Connector retrieve call", () => {
      cy.connectorRetrieveCall(globalState);
    });

    it("Connector update call", () => {
      cy.connectorUpdateCall(
        "payment_processor",
        fixtures.updateConnectorBody,
        globalState
      );
    });

    it("List connectors by MID", () => {
      cy.connectorListByMid(globalState);
    });
  });

  context("Client Secret Session Expiry", () => {
    const SESSION_EXPIRY_WAIT = 65000;
    let shouldContinue = true;

    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    afterEach("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
    });

    it("Update business profile with session_expiry", () => {
      const updateBusinessProfileBody = {
        session_expiry: 60,
      };
      cy.UpdateBusinessProfileTest(
        updateBusinessProfileBody,
        false,
        false,
        false,
        false,
        false,
        globalState
      );
    });

    it("Create payment - session expiry inherited from business profile", () => {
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

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });

    it("Confirm payment after session expiry - should fail with ClientSecretExpired", () => {
      cy.wait(SESSION_EXPIRY_WAIT);
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["SessionExpiredConfirmPayment"];

      cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
    });

    it("Create payment with session_expiry in request body", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["PaymentIntentWithSessionExpiry"];

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });
  });

  context("Delete calls", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Customer delete call", () => {
      cy.customerDeleteCall(globalState);
    });

    it("API key delete call", () => {
      cy.apiKeyDeleteCall(globalState);
    });

    it("Connector delete call", () => {
      cy.connectorDeleteCall(globalState);
    });

    it("Merchant delete call", () => {
      cy.merchantDeleteCall(globalState);
    });
  });

  context("List Connector Feature Matrix", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("List connector feature matrix call", () => {
      cy.ListConnectorsFeatureMatrixCall(globalState);
    });
  });

  context("Payment Method Collect Link core flows", () => {
    before("seed global state", () => {
      cy.task("getGlobalState").then((state) => {
        globalState = new State(state);
      });
    });

    after("flush global state", () => {
      cy.task("setGlobalState", globalState.data);
    });

    it("Payment method collect link create and render", () => {
      const shouldContinue = true;

      cy.step("Create merchant account", () => {
        cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
      });

      cy.step("Create merchant API key", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Create merchant API key");
          return;
        }
        cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
      });

      cy.step("Create customer", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Create customer");
          return;
        }
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      cy.step("Initiate Payment Method Collect Link", () => {
        if (!shouldContinue) {
          cy.task(
            "cli_log",
            "Skipping step: Initiate Payment Method Collect Link"
          );
          return;
        }
        cy.paymentMethodCollectLinkCreate(
          fixtures.pmCollectLinkBody,
          pmCollectLinkConnectorDetails.pmCollectLinkCreate,
          globalState
        );
      });

      cy.step("Render Payment Method Collect Form", () => {
        if (!shouldContinue) {
          cy.task(
            "cli_log",
            "Skipping step: Render Payment Method Collect Form"
          );
          return;
        }
        cy.paymentMethodCollectLinkRender(
          pmCollectLinkConnectorDetails.pmCollectLinkRender,
          globalState
        );
      });
    });

    it("Payment method collect link render with invalid id", () => {
      const shouldContinue = true;

      cy.step("Create merchant account", () => {
        cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
      });

      cy.step("Create merchant API key", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Create merchant API key");
          return;
        }
        cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
      });

      cy.step("Set invalid collect id and attempt render", () => {
        if (!shouldContinue) {
          cy.task(
            "cli_log",
            "Skipping step: Set invalid collect id and attempt render"
          );
          return;
        }
        globalState.set("pmCollectId", "invalid_collect_id_12345");
        cy.paymentMethodCollectLinkRender(
          pmCollectLinkConnectorDetails.pmCollectLinkRenderNotFound,
          globalState
        );
      });
    });
  });
});
