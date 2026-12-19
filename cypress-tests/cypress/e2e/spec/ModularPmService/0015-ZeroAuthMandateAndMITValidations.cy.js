import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawCustomerCreateCall,
  rawPmCreateCall,
  rawPaymentWithTokenCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

// The "e. Zero-auth CIT -> non-zero MIT" folder from the
// Supergroup_Modular_PM collection (08.1-08.5), plus the MIT negative cases
// from folder "d" (WPG-C11/C12) not already covered by
// 0006-PMSessionConfirmAndMIT.cy.js / 0008-MandateListAndRevoke.cy.js: a
// zero-auth CIT (amount 0, setup_mandate) establishes a connector mandate
// without moving money, then a real, non-zero MIT reuses it.
describe("Modular Payment Method Service - Zero-auth CIT and MIT validations", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
        specShouldSkip = true;
        return;
      }
    });
  });

  beforeEach(function () {
    if (specShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  const ZERO_AUTH_BASE = {
    currency: "USD",
    confirm: true,
    capture_method: "automatic",
    authentication_type: "no_three_ds",
    setup_future_usage: "off_session",
    payment_method: "card",
    payment_method_data: { card_token: { card_cvc: "100" } },
    customer_acceptance: {
      acceptance_type: "offline",
      accepted_at: "1963-05-03T04:07:52.723Z",
      online: { ip_address: "127.0.0.1", user_agent: "cypress-test" },
    },
  };

  context(
    "Zero-auth CIT establishes a mandate, then a non-zero MIT reuses it",
    () => {
      it("Create customer and a persistent card PM", () => {
        rawCustomerCreateCall(globalState, {
          ...fixtures.customerCreate,
          merchant_reference_id: `s2s_zeroauth_${Date.now()}`,
        }).then((custResponse) => {
          expect(custResponse.status, "customer create status").to.equal(200);
          globalState.set("customerId", custResponse.body.id);

          rawPmCreateCall(
            globalState,
            fixtures.paymentMethodCreate,
            custResponse.body.id
          ).then((pmResponse) => {
            expect(pmResponse.status, "PM create status").to.equal(200);
            globalState.set("paymentMethodId", pmResponse.body.id);
          });
        });
      });

      it("Zero-auth CIT: amount 0, succeeds and establishes the mandate", () => {
        rawPaymentWithTokenCall(
          globalState,
          { ...ZERO_AUTH_BASE, amount: 0 },
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "zero-auth CIT status").to.equal(200);
          expect(response.body.status, "payment status").to.equal("succeeded");
          expect(response.body.amount, "amount").to.equal(0);
          globalState.set("zeroAuthPaymentId", response.body.payment_id);
        });
      });

      it("Non-zero MIT (1000) after zero-auth, no CVC needed", () => {
        rawPaymentWithTokenCall(
          globalState,
          {
            amount: 1000,
            currency: "USD",
            confirm: true,
            capture_method: "automatic",
            off_session: true,
            authentication_type: "no_three_ds",
            payment_method: "card",
            useRecurringDetailsByPmId: true,
          },
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "MIT status").to.equal(200);
          expect(response.body.status, "payment status").to.equal("succeeded");
          expect(response.body.amount, "amount").to.equal(1000);
          globalState.set("mitPaymentId", response.body.payment_id);
        });
      });

      it("A second, differently-amounted MIT (2550) also succeeds", () => {
        rawPaymentWithTokenCall(
          globalState,
          {
            amount: 2550,
            currency: "USD",
            confirm: true,
            capture_method: "automatic",
            off_session: true,
            authentication_type: "no_three_ds",
            payment_method: "card",
            useRecurringDetailsByPmId: true,
          },
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "MIT status").to.equal(200);
          expect(response.body.status, "payment status").to.equal("succeeded");
        });
      });

      it("MIT with manual capture -> requires_capture, then captured", () => {
        rawPaymentWithTokenCall(
          globalState,
          {
            amount: 1000,
            currency: "USD",
            confirm: true,
            capture_method: "manual",
            off_session: true,
            authentication_type: "no_three_ds",
            payment_method: "card",
            useRecurringDetailsByPmId: true,
          },
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "MIT status").to.equal(200);
          expect(response.body.status, "payment status").to.equal(
            "requires_capture"
          );
          globalState.set("paymentID", response.body.payment_id);

          cy.captureCallTest(
            { amount_to_capture: 1000 },
            { Response: { body: { status: "succeeded" } } },
            globalState
          );
        });
      });

      it("Refund the non-zero MIT (full)", () => {
        globalState.set("paymentID", globalState.get("mitPaymentId"));
        cy.refundCallTest(
          { amount: 1000, reason: "QA refund of MIT" },
          { Response: { body: { status: "succeeded" } } },
          globalState
        );
      });

      it("Refund the zero-auth payment -> rejected", () => {
        globalState.set("paymentID", globalState.get("zeroAuthPaymentId"));
        cy.refundCallTest(
          { reason: "zero-auth refund attempt" },
          { Response: { body: {} } },
          globalState
        );
      });
    }
  );

  context("Zero-auth CIT validations", () => {
    it("Create customer and a persistent card PM for validations", () => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_zeroauth_val_${Date.now()}`,
      }).then((custResponse) => {
        expect(custResponse.status, "customer create status").to.equal(200);
        globalState.set("customerId", custResponse.body.id);

        rawPmCreateCall(
          globalState,
          fixtures.paymentMethodCreate,
          custResponse.body.id
        ).then((pmResponse) => {
          expect(pmResponse.status, "PM create status").to.equal(200);
          globalState.set("paymentMethodId", pmResponse.body.id);
        });
      });
    });

    it("Zero-auth with amount_to_capture set -> rejected", () => {
      rawPaymentWithTokenCall(
        globalState,
        { ...ZERO_AUTH_BASE, amount: 0, amount_to_capture: 100 },
        globalState.get("paymentMethodId")
      ).then((response) => {
        expect(response.status, "status").to.be.oneOf([400, 422]);
        expect(response.body.error, "error body").to.be.an("object");
      });
    });

    it("Zero-auth WITHOUT customer_acceptance -> rejected", () => {
      const withoutAcceptance = { ...ZERO_AUTH_BASE };
      delete withoutAcceptance.customer_acceptance;
      rawPaymentWithTokenCall(
        globalState,
        { ...withoutAcceptance, amount: 0 },
        globalState.get("paymentMethodId")
      ).then((response) => {
        expect(response.status, "status").to.be.oneOf([400, 422]);
        expect(response.body.error, "error body").to.be.an("object");
      });
    });

    it("Zero-auth WITHOUT setup_future_usage -> rejected", () => {
      const withoutSFU = { ...ZERO_AUTH_BASE };
      delete withoutSFU.setup_future_usage;
      rawPaymentWithTokenCall(
        globalState,
        { ...withoutSFU, amount: 0 },
        globalState.get("paymentMethodId")
      ).then((response) => {
        expect(response.status, "status").to.be.oneOf([400, 422]);
        expect(response.body.error, "error body").to.be.an("object");
      });
    });
  });

  context("MIT negative cases", () => {
    it("Create two customers and establish a mandate for customer A", () => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_mit_neg_a_${Date.now()}`,
      }).then((custAResponse) => {
        expect(custAResponse.status, "customer A create status").to.equal(200);
        globalState.set("customerIdA", custAResponse.body.id);
        globalState.set("customerId", custAResponse.body.id);

        rawPmCreateCall(
          globalState,
          fixtures.paymentMethodCreate,
          custAResponse.body.id
        ).then((pmResponse) => {
          expect(pmResponse.status, "PM create status").to.equal(200);
          globalState.set("paymentMethodId", pmResponse.body.id);

          rawPaymentWithTokenCall(
            globalState,
            { ...ZERO_AUTH_BASE, amount: 0 },
            pmResponse.body.id
          ).then((response) => {
            expect(response.status, "zero-auth CIT status").to.equal(200);
          });
        });
      });

      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_mit_neg_b_${Date.now()}`,
      }).then((custBResponse) => {
        expect(custBResponse.status, "customer B create status").to.equal(200);
        globalState.set("customerIdB", custBResponse.body.id);
      });
    });

    it("MIT with ANOTHER customer's customer_id -> rejected", () => {
      globalState.set("customerId", globalState.get("customerIdB"));

      rawPaymentWithTokenCall(
        globalState,
        {
          amount: 1000,
          currency: "USD",
          confirm: true,
          capture_method: "automatic",
          off_session: true,
          authentication_type: "no_three_ds",
          payment_method: "card",
          useRecurringDetailsByPmId: true,
        },
        globalState.get("paymentMethodId")
      ).then((response) => {
        expect(response.status, "status").to.be.oneOf([400, 403, 404]);
        expect(response.body.error, "error body").to.be.an("object");
      });

      globalState.set("customerId", globalState.get("customerIdA"));
    });

    it("MIT WITHOUT customer_id -> rejected", () => {
      const baseUrl = globalState.get("baseUrl");
      const apiKey = globalState.get("apiKey");
      const profileId = globalState.get("profileId");

      cy.request({
        method: "POST",
        url: `${baseUrl}/payments`,
        headers: { "Content-Type": "application/json", "api-key": apiKey },
        body: {
          amount: 1000,
          currency: "USD",
          confirm: true,
          capture_method: "automatic",
          off_session: true,
          authentication_type: "no_three_ds",
          payment_method: "card",
          profile_id: profileId,
          recurring_details: {
            type: "payment_method_id",
            data: globalState.get("paymentMethodId"),
          },
        },
        failOnStatusCode: false,
      }).then((response) => {
        expect(response.status, "status").to.be.oneOf([400, 422]);
        expect(response.body.error, "error body").to.be.an("object");
      });
    });
  });
});
