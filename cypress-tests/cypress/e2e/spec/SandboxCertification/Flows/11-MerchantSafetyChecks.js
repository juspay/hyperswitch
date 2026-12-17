import * as fixtures from "../../../../fixtures/imports";
import State from "../../../../utils/State";
import getConnectorDetails from "../../../configs/Payment/Utils";

// Checks for behaviour merchants depend on that the per-flow payment specs do
// not cover: the SDK-facing client route, resubmitting a merchant-supplied
// payment_id after an unknown outcome, and a void actually reaching the
// connector.

let globalState;

const apiHeaders = (key) => ({
  "Content-Type": "application/json",
  "api-key": key,
});

const createConfirmBody = (paymentId, captureMethod) => {
  const card = getConnectorDetails(globalState.get("connectorId"))["card_pm"][
    captureMethod === "manual" ? "No3DSManualCapture" : "No3DSAutoCapture"
  ].Request;

  return {
    ...JSON.parse(JSON.stringify(fixtures.createConfirmPaymentBody)),
    ...card,
    payment_id: paymentId,
    capture_method: captureMethod,
    authentication_type: "no_three_ds",
    customer_id: globalState.get("customerId"),
    profile_id: globalState.get("profileId"),
  };
};

const createPayment = (body) =>
  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payments`,
    headers: apiHeaders(globalState.get("apiKey")),
    body,
    failOnStatusCode: false,
  });

// all_keys_required forces a round trip to the connector even when the
// payment is already terminal, so the status reflects the connector's view.
const retrieveFromConnector = (paymentId) =>
  cy.request({
    method: "GET",
    url: `${globalState.get(
      "baseUrl"
    )}/payments/${paymentId}?force_sync=true&all_keys_required=true`,
    headers: apiHeaders(globalState.get("apiKey")),
    failOnStatusCode: false,
  });

const uniquePaymentId = (prefix) =>
  `${prefix}_${Date.now()}_${Math.floor(Math.random() * 1e6)}`;

describe("Merchant safety checks", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  it("SDK client route accepts the publishable key", () => {
    cy.createPaymentIntentTest(
      fixtures.createPaymentBody,
      getConnectorDetails(globalState.get("connectorId"))["card_pm"][
        "PaymentIntent"
      ],
      "no_three_ds",
      "automatic",
      globalState
    );

    cy.then(() => {
      cy.request({
        method: "GET",
        url: `${globalState.get("baseUrl")}/payments/${globalState.get(
          "paymentID"
        )}/client?client_secret=${globalState.get("clientSecret")}`,
        headers: apiHeaders(globalState.get("publishableKey")),
        failOnStatusCode: false,
      }).then((response) => {
        expect(response.status, "client route status").to.equal(200);
      });
    });
  });

  it("resubmitting a succeeded payment_id is rejected and leaves the payment intact", () => {
    const paymentId = uniquePaymentId("cert_auto");
    const body = createConfirmBody(paymentId, "automatic");

    createPayment(body).then((response) => {
      expect(response.status, "first create status").to.equal(200);
      expect(response.body.status, "first create payment status").to.equal(
        "succeeded"
      );
    });

    createPayment(body).then((response) => {
      expect(response.status, "resubmit status").to.be.within(400, 499);
      expect(response.body.error.code, "resubmit error code").to.equal("HE_01");
    });

    retrieveFromConnector(paymentId).then((response) => {
      expect(response.status, "retrieve status").to.equal(200);
      expect(response.body.payment_id, "payment_id").to.equal(paymentId);
      expect(response.body.status, "payment status after resubmit").to.equal(
        "succeeded"
      );
    });
  });

  it("resubmitting an authorized payment_id keeps it voidable at the connector", () => {
    const paymentId = uniquePaymentId("cert_manual");
    const body = createConfirmBody(paymentId, "manual");

    createPayment(body).then((response) => {
      expect(response.status, "first create status").to.equal(200);
      expect(response.body.status, "first create payment status").to.equal(
        "requires_capture"
      );
    });

    createPayment(body).then((response) => {
      expect(response.status, "resubmit status").to.be.within(400, 499);
      expect(response.body.error.code, "resubmit error code").to.equal("HE_01");
    });

    retrieveFromConnector(paymentId).then((response) => {
      expect(response.body.status, "payment status after resubmit").to.equal(
        "requires_capture"
      );
    });

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentId}/cancel`,
      headers: apiHeaders(globalState.get("apiKey")),
      body: { cancellation_reason: "requested_by_customer" },
      failOnStatusCode: false,
    }).then((response) => {
      expect(response.status, "cancel status").to.equal(200);
      expect(response.body.status, "status after cancel").to.equal("cancelled");
    });

    retrieveFromConnector(paymentId).then((response) => {
      expect(response.status, "retrieve status").to.equal(200);
      expect(
        response.body.status,
        "status reported by the connector after cancel"
      ).to.equal("cancelled");
    });
  });
});
