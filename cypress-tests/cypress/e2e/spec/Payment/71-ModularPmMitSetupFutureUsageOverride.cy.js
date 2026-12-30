import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";
import { pmPayment } from "../../configs/Payment/ModularPm";

let globalState;

const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Whether an off-session MIT by payment method id can be routed depends on what
// the earlier payment stored on the payment method: a connector mandate id or a
// network transaction id, which are only kept when the payment's applied
// setup_future_usage is off_session (core/payments/operations/payment_response.rs,
// core/payments.rs `get_all_action_types`). The Superposition key
// `payments.should_override_setup_future_usage_to_off_session`, scoped by merchant
// and payment method, forces that for plain payments
// (core/payments/helpers.rs `override_setup_future_usage_to_off_session`).
// The merchant is the suite's, so the spec switches the override back off when it is done.
// Expected requests/responses live in configs/Payment/ModularPm.js.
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

  // The flag is merchant scoped and the merchant is shared with the specs that
  // follow, so put it back to its default when this spec is done
  after("reset the setup_future_usage override", () => {
    if (specShouldSkip) {
      return;
    }
    setOverride(false);
  });

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmSpecEnabled(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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

  context("Setup - customer", () => {
    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });
  });

  context(
    "Override off (default): a plain payment stores nothing to reuse",
    () => {
      it("Create a card -> Pay with pm_id -> Retrieve Payment", () => {
        cy.pmCreateTest(pmCard("PmServiceMitOverrideOff"), globalState);
        cy.pmPayWithPmIdTest(
          fixtures.modularPmServicePaymentsCall,
          pmCard("PmServiceMitOverrideOff"),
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
      cy.pmCreateTest(pmCard("PmServiceMitOverrideOn"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceMitOverrideOn"),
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
      cy.pmCreateTest(pmCard("PmServiceMitOverrideRestored"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceMitOverrideRestored"),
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
