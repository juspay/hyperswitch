import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmDeposit,
  pmGet,
  pmSession,
  pmSessionConfirm,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Manual-capture deposits under the modular flags. Superposition keys are
// scoped per organization or merchant, so this spec creates its own merchant,
// connector and customer and cannot change another spec's settings.
//   - `system.payment_method_integration_type`:
//       vault_then_pay - the card is persistent as soon as the session is
//         confirmed;
//       pay_then_vault - it is volatile until a payment with
//         customer_acceptance is authorised (requires_capture is enough), so
//         the capture comes after the promotion.
// Other flags are left to the specs they belong to (requires_cvv: 0018 and
// 0024; fingerprint: 0020 and 0026).
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Manual capture with the modular flags", () => {
  let specShouldSkip = false;

  const setOrgConfigs = (overrides) =>
    cy.setSuperpositionConfigs(
      globalState,
      { "system.should_call_pm_modular_service": true, ...overrides },
      { organization_id: globalState.get("organizationId") }
    );

  // Intent (amount 0) -> set the amount -> tokenize the card in a session ->
  // confirm with manual capture. `acceptance` adds customer_acceptance to the
  // payment confirm; `confirmEntry` is the session confirm entry.
  const authoriseDeposit = (amount, confirmEntry, acceptance) => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      pmDeposit.PmDepositZeroAmountIntent,
      "no_three_ds",
      "manual",
      globalState
    );
    cy.then(() => {
      cy.paymentUpdate(
        globalState.get("paymentID"),
        { amount, currency: "USD" },
        globalState,
        { expectedStatus: 200 }
      );
    });
    cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    cy.pmSessionConfirmTest(confirmEntry, globalState);
    // The session token stops resolving once an authorised payment promotes
    // the card, so remember the card's id now.
    cy.getPMFromTokenCall(globalState);
    cy.then(() => globalState.set("paymentAmount", amount));
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        capture_method: "manual",
        authentication_type: "no_three_ds",
        amount,
        payment_method_data: {
          card_token: {
            card_cvc: confirmEntry.Request.payment_method_data.card.card_cvc,
          },
        },
        ...(acceptance ? pmDeposit.PmDepositConfirmAcceptance.Request : {}),
      },
      true
    );
  };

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
  });

  context("VaultThenPay - persistent before the payment", () => {
    it("org - integration type VaultThenPay", () => {
      setOrgConfigs({
        "system.payment_method_integration_type": "vault_then_pay",
      });
    });

    it("Authorise a deposit (requires_capture) with a new card", () => {
      authoriseDeposit(
        1381,
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        false
      );
    });

    it("The card is persistent before the capture", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });

    it("Capture the deposit", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1381.Request,
        pmDeposit.PmDepositCapture1381,
        globalState
      );
    });
  });

  context("PayThenVault - promoted by an authorised payment", () => {
    it("org - integration type PayThenVault", () => {
      setOrgConfigs({
        "system.payment_method_integration_type": "pay_then_vault",
      });
    });

    it("Authorise a deposit with customer_acceptance", () => {
      authoriseDeposit(
        1382,
        pmSessionConfirm.PmSessionConfirmPayThenVaultWithAcceptance,
        true
      );
    });

    it("The authorisation alone promotes the card to persistent", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });

    it("Capture the deposit; the card stays persistent", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1382.Request,
        pmDeposit.PmDepositCapture1382,
        globalState
      );
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });

    it("Authorise a deposit without customer_acceptance", () => {
      authoriseDeposit(
        1383,
        pmSessionConfirm.PmSessionConfirmPayThenVaultWithoutAcceptance,
        false
      );
    });

    it("No acceptance: the card stays volatile after the capture", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1383.Request,
        pmDeposit.PmDepositCapture1383,
        globalState
      );
      cy.pmGetTest(pmGet.PmGetVolatile, globalState);
    });
  });
});
