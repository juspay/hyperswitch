import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawCustomerCreateCall,
  rawPmGetCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

// The "S2. S2S - Billing (full / partial / none) x storage (volatile /
// persistent)" folder from the Supergroup_Modular_PM collection (08.1-08.5):
// 3 billing shapes crossed with the 2 storage outcomes, 6 deposits in all.
// Persistent vs. volatile is driven purely by whether consent
// (customer_acceptance + setup_future_usage) is present at intent-create
// AND at the PM-session confirm — billing completeness never affects it;
// these two axes are independent, which is exactly what this matrix proves.
//
// Same connector-agnostic convention as 0012/0013.
describe("Modular Payment Method Service - Billing x storage matrix", () => {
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

  const FULL_BILLING = {
    address: {
      line1: "1027 Sunset Dr",
      city: "Toronto",
      state: "ON",
      zip: "M5H2N2",
      country: "CA",
      first_name: "Joseph",
      last_name: "Doe",
    },
    phone: { number: "4165550100", country_code: "+1" },
    email: "qa.supergroup@example.com",
  };

  const PARTIAL_BILLING = { address: { country: "CA", zip: "M5H2N2" } };

  const BILLING_VARIANTS = {
    full: FULL_BILLING,
    partial: PARTIAL_BILLING,
    none: undefined,
  };

  // persistent: setup_future_usage at intent create + customer_acceptance at
  // both PM-session confirm and payment confirm.
  // volatile: none of the above, regardless of the session's own storage_type.
  const runVariant = (storage, billingLabel, amount) => {
    const billing = BILLING_VARIANTS[billingLabel];
    const persistent = storage === "persistent";

    it(`${storage} storage, ${billingLabel} billing - create, tokenize, confirm, capture`, () => {
      cy.createPaymentIntentTest(
        fixtures.modularPmServicePaymentsCall,
        {
          Request: {
            amount: 0,
            confirm: false,
            ...(billing ? { billing } : {}),
            ...(persistent ? { setup_future_usage: "on_session" } : {}),
          },
          Response: { status: 200 },
          Configs: {},
        },
        "no_three_ds",
        "manual",
        globalState
      );

      cy.paymentUpdate(
        globalState.get("paymentID"),
        { amount, currency: "USD" },
        globalState,
        { expectedStatus: 200 }
      );

      cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);

      const sessionConfirmBody = {
        ...fixtures.paymentMethodSessionConfirm,
        payment_method_data: {
          card: {
            ...fixtures.paymentMethodSessionConfirm.payment_method_data.card,
            ...(billing ? { billing: { address: billing.address } } : {}),
          },
        },
        ...(persistent ? {} : { customer_acceptance: undefined }),
      };
      cy.pmSessionConfirmCall(globalState, sessionConfirmBody);

      globalState.set("paymentAmount", amount);
      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          amount,
          payment_method_data: {
            card_token: {
              card_cvc:
                fixtures.paymentMethodSessionConfirm.payment_method_data.card
                  .card_cvc,
            },
          },
          ...(persistent
            ? {
                customer_acceptance:
                  fixtures.paymentMethodSessionConfirm.customer_acceptance,
              }
            : {}),
        },
        true
      );

      cy.captureCallTest(
        { amount_to_capture: amount },
        { Response: { body: { status: "succeeded" } } },
        globalState
      );
    });

    it(`${storage} storage, ${billingLabel} billing - card is ${
      persistent
        ? "persistent and owned by the player"
        : "NOT saved (volatile or not found)"
    }`, () => {
      cy.getPMFromTokenCall(globalState).then(() => {
        rawPmGetCall(globalState, globalState.get("paymentMethodId")).then(
          (response) => {
            if (persistent) {
              expect(response.status, "PM get status").to.equal(200);
              expect(response.body.storage_type, "storage_type").to.equal(
                "persistent"
              );
              expect(response.body.customer_id, "customer_id").to.equal(
                globalState.get("customerId")
              );
            } else {
              // A volatile PM is cache-backed - it may still be retrievable
              // (200, storage_type: volatile) or already expired/evicted
              // (404). Either is "not saved" in the durable sense this
              // matrix cares about; only a genuine persistent 200 fails it.
              if (response.status === 200) {
                expect(response.body.storage_type, "storage_type").to.equal(
                  "volatile"
                );
              } else {
                expect(response.status, "PM get status").to.equal(404);
              }
            }
          }
        );
      });
    });
  };

  context("Persistent storage", () => {
    before(() => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_billing_p_${Date.now()}`,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(200);
        globalState.set("customerId", response.body.id);
      });
    });

    runVariant("persistent", "full", 1331);
    runVariant("persistent", "partial", 1332);
    runVariant("persistent", "none", 1333);
  });

  context("Volatile storage", () => {
    before(() => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_billing_v_${Date.now()}`,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(200);
        globalState.set("customerId", response.body.id);
      });
    });

    runVariant("volatile", "full", 1334);
    runVariant("volatile", "partial", 1335);
    runVariant("volatile", "none", 1336);
  });
});
