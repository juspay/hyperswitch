// Modular Payment Method Service counterparts of the legacy customer and
// payment method commands in commands.js.
//
// The legacy commands delegate here when the run is in modular mode
// (PM_FLOW=modular + PM_CARD_MODE=raw_card, see utils/modularPmFlow.js), so
// the payment specs call the same commands in both modes. Each one publishes
// the same globalState keys as its legacy counterpart (customerId,
// paymentMethodId, paymentToken), so the payment steps that follow are unchanged.

import { defaultErrorHandler } from "../e2e/configs/Payment/Utils";
import customerCreateBody from "../fixtures/create-customer-body.json";
import {
  MODULAR_PM_ORG_OVERRIDES,
  RAW_CARD_MERCHANT_OVERRIDES,
  modularPmHeaders,
  toModularCustomerBody,
  toModularCustomerUpdateBody,
  toModularPaymentMethodBody,
} from "../utils/modularPmFlow";

function logRequestId(xRequestId) {
  cy.task(
    "cli_log",
    xRequestId
      ? `x-request-id -> ${xRequestId}`
      : "x-request-id is not available in the response headers"
  );
}

const pmServiceUrl = (globalState, path) =>
  `${globalState.get("pmServiceUrl")}/v1${path}`;

// Prerequisites: switch a freshly created merchant onto the modular service.
// Called from merchantCreateCallTest, so every merchant the suite creates
// (01-AccountCreate, 00-CoreFlows, the webhook specs, ...) is covered.
Cypress.Commands.add(
  "enableModularPmFlow",
  (globalState, { merchantId, organizationId }) => {
    if (!merchantId || !organizationId) {
      throw new Error(
        `enableModularPmFlow: merchantId and organizationId are required (got ${merchantId}, ${organizationId})`
      );
    }
    cy.task(
      "cli_log",
      `PM_FLOW=modular — enabling the modular payment method service (raw card) for ${merchantId}`
    );
    cy.setSuperpositionConfigs(globalState, MODULAR_PM_ORG_OVERRIDES, {
      organization_id: organizationId,
    });
    cy.setSuperpositionConfigs(globalState, RAW_CARD_MERCHANT_OVERRIDES, {
      provider_merchant_id: merchantId,
    });
  }
);

// Specs such as 49-PaymentWebhook and 50-RefundWebhook create a new merchant
// mid-run but keep the customerId of the previous merchant. In the legacy flow
// the router silently creates that customer under the new merchant; a modular
// (global, 0a_cus_...) customer id cannot be created implicitly, so payments
// fail with IR_06 "customer_id ... format is not supported". Called once the
// new merchant has an API key, this gives it a customer of its own.
Cypress.Commands.add("ensureModularCustomerForMerchant", (globalState) => {
  const merchantId = globalState.get("merchantId");
  if (
    !globalState.get("customerId") ||
    globalState.get("customerMerchantId") === merchantId
  ) {
    return;
  }
  cy.task(
    "cli_log",
    `PM_FLOW=modular — customer ${globalState.get("customerId")} belongs to another merchant; creating one for ${merchantId}`
  );
  // Cloned without customer_id: specs mutate this shared fixture (23-Variations)
  const body = structuredClone(customerCreateBody);
  delete body.customer_id;
  cy.modularCreateCustomerCallTest(body, globalState);
});

Cypress.Commands.add(
  "modularCreateCustomerCallTest",
  (customerCreateBody, globalState, data = null) => {
    const reqBody = toModularCustomerBody(customerCreateBody, globalState);

    cy.request({
      method: "POST",
      url: pmServiceUrl(globalState, "/customers"),
      headers: modularPmHeaders(globalState),
      body: reqBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          globalState.set("customerId", response.body.id);
          // Customers are merchant scoped; see ensureModularCustomerForMerchant
          globalState.set("customerMerchantId", globalState.get("merchantId"));
          globalState.set(
            "customerReferenceId",
            response.body.merchant_reference_id
          );

          expect(response.body.id, "customer_id").to.not.be.empty;
          expect(reqBody.email, "email").to.equal(response.body.email);
          expect(reqBody.name, "name").to.equal(response.body.name);
          expect(reqBody.phone, "phone").to.equal(response.body.phone);
          expect(reqBody.metadata, "metadata").to.deep.equal(
            response.body.metadata
          );
          expect(reqBody.phone_country_code, "phone_country_code").to.equal(
            response.body.phone_country_code
          );
        } else if (response.status === 400) {
          if (data?.Response?.body?.error) {
            const resData = data.Response;
            expect(response.status, "response status").to.equal(resData.status);
            expect(response.body.error.type, "error type").to.equal(
              resData.body.error.type
            );
            expect(response.body.error.message, "error message").to.equal(
              resData.body.error.message
            );
            expect(response.body.error.code, "error code").to.equal(
              resData.body.error.code
            );
          } else if (response.body.error?.message?.includes("already exists")) {
            expect(response.body.error.code).to.equal("IR_12");
          } else {
            throw new Error(
              `Modular customer create failed with status 400: ${JSON.stringify(response.body)}`
            );
          }
        } else {
          throw new Error(
            `Modular customer create failed with status ${response.status}: ${JSON.stringify(response.body)}`
          );
        }
      });
    });
  }
);

Cypress.Commands.add(
  "modularCustomerRetrieveCall",
  (globalState, expectedStatus = 200) => {
    const customerId = globalState.get("customerId");

    cy.request({
      method: "GET",
      url: pmServiceUrl(globalState, `/customers/${customerId}`),
      headers: modularPmHeaders(globalState),
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);
        if (expectedStatus === 200) {
          expect(response.body.id).to.equal(customerId).and.not.be.empty;
        }
      });
    });
  }
);

Cypress.Commands.add(
  "modularCustomerUpdateCall",
  (customerUpdateBody, globalState) => {
    const customerId = globalState.get("customerId");

    cy.request({
      method: "PUT",
      url: pmServiceUrl(globalState, `/customers/${customerId}`),
      headers: modularPmHeaders(globalState),
      body: toModularCustomerUpdateBody(customerUpdateBody),
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.body.id).to.equal(customerId);
      });
    });
  }
);

Cypress.Commands.add("modularCustomerDeleteCall", (globalState) => {
  const customerId = globalState.get("customerId");

  cy.request({
    method: "DELETE",
    url: pmServiceUrl(globalState, `/customers/${customerId}`),
    headers: modularPmHeaders(globalState),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.body.id).to.equal(customerId).and.not.be.empty;
      expect(response.body.customer_deleted).to.equal(true);
      expect(response.body.address_deleted).to.equal(true);
      expect(response.body.payment_methods_deleted).to.equal(true);
    });
  });
});

Cypress.Commands.add("modularCreatePaymentMethodTest", (globalState, data) => {
  const { Request: reqData, Response: resData } = data || {};
  const reqBody = toModularPaymentMethodBody(
    reqData,
    globalState.get("customerId")
  );

  cy.request({
    method: "POST",
    url: pmServiceUrl(globalState, "/payment-methods"),
    headers: modularPmHeaders(globalState),
    body: reqBody,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.status === 200) {
        expect(response.body.id, "payment_method_id").to.not.be.empty;
        expect(reqBody.customer_id ?? null, "customer_id").to.equal(
          response.body.customer_id
        );
        expect(reqBody.payment_method_type, "payment_method_type").to.equal(
          response.body.payment_method_type
        );
        // Unlike legacy, the modular service takes the subtype from the card
        // BIN when the lookup resolves one, and only falls back to the
        // requested subtype otherwise (populate_bin_details_for_payment_method
        // in crates/router/src/core/payment_methods.rs). The commons test card
        // 4111111145551142 is a DEBIT BIN, so a `credit` request comes back
        // as `debit`.
        const binCardType = response.body.payment_method_data?.card?.card_type;
        if (binCardType) {
          expect(
            response.body.payment_method_subtype,
            "payment_method_subtype (from card BIN)"
          ).to.equal(String(binCardType).toLowerCase());
        } else if (reqBody.payment_method_type === "card") {
          expect(
            response.body.payment_method_subtype,
            "payment_method_subtype (requested or from card BIN)"
          ).to.be.oneOf([
            ...new Set([reqBody.payment_method_subtype, "credit", "debit"]),
          ]);
        } else {
          expect(
            response.body.payment_method_subtype,
            "payment_method_subtype"
          ).to.equal(reqBody.payment_method_subtype);
        }
        globalState.set("paymentMethodId", response.body.id);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add("modularDeletePaymentMethodTest", (globalState) => {
  const paymentMethodId = globalState.get("paymentMethodId");

  cy.request({
    method: "DELETE",
    url: pmServiceUrl(globalState, `/payment-methods/${paymentMethodId}`),
    headers: modularPmHeaders(globalState),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body.id).to.equal(paymentMethodId);
      } else {
        throw new Error(
          `Modular payment method delete failed with status ${response.status}: ${JSON.stringify(response.body)}`
        );
      }
    });
  });
});

Cypress.Commands.add("modularSetDefaultPaymentMethodTest", (globalState) => {
  const paymentMethodId = globalState.get("paymentMethodId");
  const customerId = globalState.get("customerId");

  cy.request({
    method: "POST",
    url: pmServiceUrl(
      globalState,
      `/customers/${customerId}/payment-methods/${paymentMethodId}/default`
    ),
    headers: modularPmHeaders(globalState),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body).to.have.property(
          "default_payment_method_id",
          paymentMethodId
        );
        expect(response.body).to.have.property("customer_id", customerId);
      } else if (response.status === 400) {
        expect(response.body.error.message).to.equal(
          "Payment Method is already set as default"
        );
      } else {
        defaultErrorHandler(response);
      }
    });
  });
});

// Counterpart of listCustomerPMCallTest. The modular list carries no separate
// payment token: a saved payment method's `id` is what a payment sends as
// `payment_token` (same as 54-ConnectorAgnosticMandates), so it is published
// as both `paymentMethodId` and `paymentToken`.
Cypress.Commands.add(
  "modularListCustomerPMCallTest",
  (globalState, order = 0) => {
    const customerId = globalState.get("customerId");

    cy.request({
      method: "GET",
      url: pmServiceUrl(
        globalState,
        `/customers/${customerId}/saved-payment-methods`
      ),
      headers: modularPmHeaders(globalState),
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status !== 200) {
          throw new Error(
            `Modular saved payment method list failed with status ${response.status}: ${JSON.stringify(response.body)}`
          );
        }

        const paymentMethods = response.body.customer_payment_methods;
        expect(paymentMethods, "customer_payment_methods").to.be.an("array");

        const selected = paymentMethods[order];
        if (selected) {
          globalState.set("paymentMethodId", selected.id);
          globalState.set(
            "paymentToken",
            selected.payment_method_token || selected.id
          );

          const card = selected.payment_method_data?.card;
          if (card) {
            expect(card.expiry_year, "expiry_year").to.not.be.null;
            expect(card.card_holder_name, "card_holder_name").to.not.be.null;
          }

          // Same clock skew buffer as the legacy list
          expect(
            new Date(selected.last_used_at).getTime(),
            "last_used_at"
          ).to.be.lessThan(Date.now() + 5000);

          if (order > 0) {
            expect(
              new Date(paymentMethods[0].last_used_at).getTime(),
              "last_used_at ordering"
            ).to.be.greaterThan(new Date(selected.last_used_at).getTime());
          }
        } else {
          expect(paymentMethods).to.be.empty;
        }

        paymentMethods.forEach((paymentMethod, index) => {
          expect(customerId, `${index} customer_id`).to.equal(
            paymentMethod.customer_id
          );
          expect(paymentMethod.id, `${index} payment_method_id`).to.not.be
            .empty;
          expect(paymentMethod.payment_method_type, `${index} payment_method`)
            .to.not.be.null;
          expect(paymentMethod.last_used_at, `${index} last_used_at`).to.not.be
            .null;
        });
      });
    });
  }
);
