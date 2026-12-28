import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmCreate, pmPayment } from "../../configs/ModularPmService/Commons";

let globalState;

// Whether an off-session MIT by payment method id can be routed depends on what
// the earlier payment stored on the payment method: a connector mandate id or a
// network transaction id, which are only kept when the payment's applied
// setup_future_usage is off_session (core/payments/operations/payment_response.rs,
// core/payments.rs `get_all_action_types`). The Superposition key
// `payments.should_override_setup_future_usage_to_off_session`, scoped by merchant
// and payment method, forces that for plain payments
// (core/payments/helpers.rs `override_setup_future_usage_to_off_session`).
// This spec creates its own merchant, so the override cannot leak into other specs.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - MIT with the setup_future_usage override", () => {
  let specShouldSkip = false;
  const overrideContext = () => ({
    processor_merchant_id: globalState.get("merchantId"),
    payment_method: "Card",
  });
  const setOverride = (value) =>
    cy.setSuperpositionConfigs(
      globalState,
      { "payments.should_override_setup_future_usage_to_off_session": value },
      overrideContext()
    );

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmFlow(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        specShouldSkip = true;
        return;
      }
      if (!globalState.get("superpositionBaseUrl")) {
        cy.task("cli_log", "Superposition not configured — skipping the spec");
        specShouldSkip = true;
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

  context("Setup - merchant, api key, connector account and customer", () => {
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

    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });

    it("org - enable the modular payment method service", () => {
      cy.setSuperpositionConfigs(
        globalState,
        { "system.should_call_pm_modular_service": true },
        { organization_id: globalState.get("organizationId") }
      );
    });
  });

  context(
    "Override off (default): a plain payment stores nothing to reuse",
    () => {
      it("Create a card -> Pay with pm_id -> Retrieve Payment", () => {
        cy.pmCreateTest(pmCreate.PmCreateMitOverrideOff, globalState);
        cy.pmPayWithPmIdTest(
          fixtures.modularPmServicePaymentsCall,
          pmCreate.PmCreateMitOverrideOff,
          globalState
        );
      });

      it("Off-session MIT by payment method id finds no eligible connector", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentMitNothingStored, globalState);
      });
    }
  );

  context("Override on: a plain payment stores what an MIT needs", () => {
    it("merchant - override setup_future_usage to off_session for cards", () => {
      setOverride(true);
    });

    it("Create a card -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateMitOverrideOn, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateMitOverrideOn,
        globalState
      );
    });

    it("Off-session MIT by payment method id succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitAfterOverride, globalState);
    });
  });

  context("Override restored to off", () => {
    it("merchant - remove the setup_future_usage override", () => {
      setOverride(false);
    });

    it("Create a card -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateMitOverrideRestored, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateMitOverrideRestored,
        globalState
      );
    });

    it("Off-session MIT by payment method id finds no eligible connector again", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitAfterOverrideRestored,
        globalState
      );
    });
  });
});
