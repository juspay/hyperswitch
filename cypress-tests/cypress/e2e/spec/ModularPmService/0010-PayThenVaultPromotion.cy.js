import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  rawPmGetCall,
  rawPaymentWithTokenCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

// `PaymentMethodIntegrationType::PayThenVault` (crates/router/src/types/payment_methods.rs)
// always creates the payment method as Volatile at session-confirm time,
// regardless of the session's own storage_type intent, and only promotes it
// to Persistent once a payment against it is acknowledged with
// `customer_acceptance` on file (crates/router/src/core/payment_methods.rs,
// `update_payment_method_core` / `can_promote_volatile_payment_method`).
// This spec exercises both branches of that promotion gate.
describe("Modular Payment Method Service - PayThenVault volatile promotion", () => {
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

  context("Setup - merchant, api key and connector account", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
    });

    it("Connector create call", () => {
      cy.createConnectorCallTest(
        "payment_processor",
        fixtures.createConnectorBody,
        payment_methods_enabled,
        globalState
      );
    });
  });

  context("Setup - superposition configs", () => {
    it("org - enable the modular payment method service", () => {
      cy.setSuperpositionConfigs(
        globalState,
        { "system.should_call_pm_modular_service": true },
        { organization_id: globalState.get("organizationId") }
      );
    });

    it("org - force PayThenVault integration type", () => {
      // DimensionsWithProviderMerchantIdAndOrgId, same shape as
      // should_call_pm_modular_service above; the stored enum variant is
      // serialized snake_case, so `pay_then_vault`.
      cy.setSuperpositionConfigs(
        globalState,
        { "system.payment_method_integration_type": "pay_then_vault" },
        { organization_id: globalState.get("organizationId") }
      );
    });
  });

  context("Customer create", () => {
    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });
  });

  context("Promotion happens - acknowledgement carries customer_acceptance", () => {
    it("Create payment method session (storage_type: persistent)", () => {
      cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);
    });

    it("Confirm session with customer_acceptance -> PM is created Volatile despite the session asking for persistent storage", () => {
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
      );
    });

    it("PM-from-token details show storage_type: volatile right after confirm", () => {
      cy.getPMFromTokenCall(globalState).then(() => {
        rawPmGetCall(
          globalState,
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "PM get status").to.equal(200);
          expect(response.body.storage_type, "storage_type").to.equal(
            "volatile"
          );
        });
      });
    });

    it("CIT payment with customer_acceptance against the pm_token promotes the PM to persistent", () => {
      // `update_payment_method_core`'s promotion gate reads
      // `payment_attempt.customer_acceptance`, which payment_confirm.rs sets
      // from the request's TOP-LEVEL `customer_acceptance` field — not from
      // `mandate_data.customer_acceptance`. `citEstablishMandate` only sets
      // the latter (for the mandate itself), so it must be duplicated to the
      // top level here or promotion silently will not happen.
      rawPaymentWithTokenCall(
        globalState,
        {
          ...fixtures.citEstablishMandate,
          customer_acceptance:
            fixtures.citEstablishMandate.mandate_data.customer_acceptance,
        },
        globalState.get("paymentMethodToken")
      ).then((response) => {
        expect(response.status, "payment status").to.equal(200);
      });
    });

    it("PM details now show storage_type: persistent", () => {
      rawPmGetCall(
        globalState,
        globalState.get("paymentMethodId")
      ).then((response) => {
        expect(response.status, "PM get status").to.equal(200);
        expect(response.body.storage_type, "storage_type").to.equal(
          "persistent"
        );
      });
    });
  });

  context(
    "Promotion does NOT happen - acknowledgement carries no customer_acceptance",
    () => {
      it("Create a second payment method session (storage_type: persistent)", () => {
        cy.pmSessionCreateCall(
          globalState,
          fixtures.paymentMethodSessionCreate
        );
      });

      it("Confirm session WITHOUT customer_acceptance -> PM is created Volatile", () => {
        // A different card number than the first context's, deliberately —
        // same-card/same-customer duplicate-card handling (see
        // 0004-DuplicateCardHandling.cy.js) could otherwise resolve this
        // confirm to the SAME underlying PM the first context already
        // promoted to persistent, instead of creating a fresh volatile one,
        // which would make this test pass for the wrong reason.
        cy.pmSessionConfirmCall(globalState, {
          ...fixtures.pmsConfirmNoAcceptance,
          payment_method_data: {
            card: {
              ...fixtures.pmsConfirmNoAcceptance.payment_method_data.card,
              card_number: "4111111111111111",
            },
          },
        });
      });

      it("PM-from-token details show storage_type: volatile right after confirm", () => {
        cy.getPMFromTokenCall(globalState).then(() => {
          rawPmGetCall(
            globalState,
            globalState.get("paymentMethodId")
          ).then((response) => {
            expect(response.status, "PM get status").to.equal(200);
            expect(response.body.storage_type, "storage_type").to.equal(
              "volatile"
            );
          });
        });
      });

      it("Plain payment (no customer_acceptance) against the pm_token does NOT promote the PM", () => {
        rawPaymentWithTokenCall(
          globalState,
          fixtures.modularPmServicePaymentsCall,
          globalState.get("paymentMethodToken")
        ).then((response) => {
          expect(response.status, "payment status").to.equal(200);
        });
      });

      it("PM details still show storage_type: volatile - no promotion without acceptance", () => {
        rawPmGetCall(
          globalState,
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "PM get status").to.equal(200);
          expect(response.body.storage_type, "storage_type").to.equal(
            "volatile"
          );
        });
      });
    }
  );
});
