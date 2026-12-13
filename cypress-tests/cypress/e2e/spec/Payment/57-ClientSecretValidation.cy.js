import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails from "../../configs/Payment/Utils";

let globalState;

// #15043: the eligibility endpoint now validates the caller-supplied
// client_secret against the payment's own client_secret before doing
// anything else, instead of trusting it implicitly.
describe("Payments Eligibility API - client_secret validation", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context("Create Payment Intent for client_secret validation", () => {
    it("Create Payment Intent", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["PaymentIntentOffSession"];

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );
    });
  });

  context("Eligibility API with a mismatched client_secret", () => {
    it("rejects a client_secret that does not belong to this payment", () => {
      const publishableKey = globalState.get("publishableKey");
      const baseUrl = globalState.get("baseUrl");
      const paymentId = globalState.get("paymentID");

      cy.request({
        method: "POST",
        url: `${baseUrl}/payments/${paymentId}/eligibility`,
        headers: {
          "Content-Type": "application/json",
          "api-key": publishableKey,
        },
        body: {
          client_secret: `${paymentId}_secret_not_the_real_one`,
          payment_method_type: "card",
          payment_method_data: {
            card: {
              card_number: "4242424242424242",
              card_exp_month: "12",
              card_exp_year: "30",
              card_holder_name: "John Doe",
              card_cvc: "123",
            },
          },
        },
        failOnStatusCode: false,
      }).then((response) => {
        expect(response.status).to.equal(400);
        expect(response.body.error).to.have.property(
          "message",
          "The client_secret provided does not match the client_secret associated with the Payment"
        );
        expect(response.body.error).to.have.property("code", "IR_09");
      });
    });

    it("accepts the real client_secret for the same payment", () => {
      const publishableKey = globalState.get("publishableKey");
      const baseUrl = globalState.get("baseUrl");
      const paymentId = globalState.get("paymentID");
      const clientSecret = globalState.get("clientSecret");

      cy.request({
        method: "POST",
        url: `${baseUrl}/payments/${paymentId}/eligibility`,
        headers: {
          "Content-Type": "application/json",
          "api-key": publishableKey,
        },
        body: {
          client_secret: clientSecret,
          payment_method_type: "card",
          payment_method_data: {
            card: {
              card_number: "4242424242424242",
              card_exp_month: "12",
              card_exp_year: "30",
              card_holder_name: "John Doe",
              card_cvc: "123",
            },
          },
        },
        failOnStatusCode: false,
      }).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body).to.have.property("payment_id", paymentId);
      });
    });
  });
});
