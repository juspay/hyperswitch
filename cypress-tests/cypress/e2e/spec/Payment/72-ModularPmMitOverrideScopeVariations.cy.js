import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";
import { pmOverride } from "../../configs/Payment/ModularPm";

let globalState;

const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Follow-up to 0022 (MIT with the setup_future_usage override). The Superposition
// key `payments.should_override_setup_future_usage_to_off_session` is read from a
// context of the merchant, the payment method (Card, Wallet, ...) and, when the
// payment has one, the payment method type (Credit, Debit)
// (core/payments/helpers.rs `setup_future_usage_override_context`). The override
// changes the usage applied to the attempt when the payment is made, and keeps
// the intent's own setup_future_usage. This spec checks the scopes that must not
// apply to the saved card, the one that must, an explicit on_session payment and
// a payment made before the override is switched on. The test cards are debit
// cards. The merchant is the suite's, so the spec switches every scope back off when it is done.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - setup_future_usage override scopes", () => {
  let specShouldSkip = false;
  const setOverride = (value, scope) =>
    cy.setSuperpositionConfigs(
      globalState,
      { "payments.should_override_setup_future_usage_to_off_session": value },
      { processor_merchant_id: globalState.get("merchantId"), ...scope }
    );

  // The flag is merchant scoped and the merchant is shared with the specs that
  // follow, so put it back to its default when this spec is done
  after("reset the setup_future_usage override scopes", () => {
    if (specShouldSkip) {
      return;
    }
    [
      { payment_method: "Wallet" },
      { payment_method: "Card", payment_method_type: "Credit" },
      { payment_method: "Card", payment_method_type: "Debit" },
      { payment_method: "Card" },
    ].forEach((scope) => setOverride(false, scope));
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

  context("Override scoped to another payment method", () => {
    it("merchant - override on for Wallet only", () => {
      setOverride(true, { payment_method: "Wallet" });
    });

    it("Create a card -> pay with pm_id", () => {
      cy.pmCreateTest(pmCard("PmServiceOverrideWalletScope"), globalState);
      cy.pmPaymentTest(pmOverride.PayWalletScope, globalState);
    });

    it("Off-session MIT finds no eligible connector", () => {
      cy.pmPaymentTest(pmOverride.MitWalletScope, globalState);
    });

    it("merchant - override off for Wallet", () => {
      setOverride(false, { payment_method: "Wallet" });
    });
  });

  context(
    "Override scoped to the Credit type, the card is a debit card",
    () => {
      it("merchant - override on for Card and Credit", () => {
        setOverride(true, {
          payment_method: "Card",
          payment_method_type: "Credit",
        });
      });

      it("Create a card -> pay with pm_id", () => {
        cy.pmCreateTest(pmCard("PmServiceOverrideCreditScope"), globalState);
        cy.pmPaymentTest(pmOverride.PayCreditScope, globalState);
      });

      it("Off-session MIT finds no eligible connector", () => {
        cy.pmPaymentTest(pmOverride.MitCreditScope, globalState);
      });

      it("merchant - override off for Card and Credit", () => {
        setOverride(false, {
          payment_method: "Card",
          payment_method_type: "Credit",
        });
      });
    }
  );

  context("Override scoped to the Debit type, the card is a debit card", () => {
    it("merchant - override on for Card and Debit", () => {
      setOverride(true, {
        payment_method: "Card",
        payment_method_type: "Debit",
      });
    });

    it("Create a card -> pay with pm_id -> the payment is eligible for an MIT", () => {
      cy.pmCreateTest(pmCard("PmServiceOverrideDebitScope"), globalState);
      cy.pmPaymentTest(pmOverride.PayDebitScope, globalState);
    });

    it("Off-session MIT by payment method id succeeds", () => {
      cy.pmPaymentTest(pmOverride.MitDebitScope, globalState);
    });

    it("An explicit on_session payment keeps on_session and is still eligible -> MIT succeeds", () => {
      cy.pmCreateTest(
        pmCard("PmServiceOverrideExplicitOnSession"),
        globalState
      );
      cy.pmPaymentTest(pmOverride.PayExplicitOnSession, globalState);
      cy.pmPaymentTest(pmOverride.MitExplicitOnSession, globalState);
    });

    it("merchant - override off for Card and Debit", () => {
      setOverride(false, {
        payment_method: "Card",
        payment_method_type: "Debit",
      });
    });
  });

  context("Override switched on after the payment", () => {
    it("Create a card -> pay with pm_id while the override is off", () => {
      cy.pmCreateTest(
        pmCard("PmServiceOverridePaidBeforeOverride"),
        globalState
      );
      cy.pmPaymentTest(pmOverride.PayBeforeOverride, globalState);
    });

    it("merchant - override on for Card", () => {
      setOverride(true, { payment_method: "Card" });
    });

    it("Off-session MIT still finds no eligible connector", () => {
      cy.pmPaymentTest(pmOverride.MitPaidBeforeOverride, globalState);
    });

    it("merchant - override off for Card", () => {
      setOverride(false, { payment_method: "Card" });
    });
  });
});
