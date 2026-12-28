import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCreate,
  pmCvcAtConfirm,
  pmSession,
  pmSessionConfirm,
} from "../../configs/Payment/ModularPm";

let modularPmGlobalState;
let globalState;

describe("Superposition Config Tests (Requires CVV)", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      const connectorId = globalState.get("connectorId");
      specShouldSkip = utils.shouldIncludeConnector(
        connectorId,
        utils.CONNECTOR_LISTS.INCLUDE.REQUIRES_CVV
      );
    });
  });

  beforeEach(function () {
    if (specShouldSkip) {
      this.skip();
    }
  });

  after("cleanup configs + flush global state", () => {
    cy.deleteSuperpositionConfig(globalState, {
      provider_merchant_id: globalState.get("merchantId"),
      processor_merchant_id: globalState.get("merchantId"),
    });
    cy.task("setGlobalState", globalState.data);
  });

  context(
    "Set requires_cvv=true via superposition — verify on-session saved card requires CVV",
    () => {
      let shouldContinue = true;

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Create Customer", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      it("Set requires_cvv=true via superposition", () => {
        cy.setSuperpositionConfig(globalState, "payments.requires_cvv", true, {
          provider_merchant_id: globalState.get("merchantId"),
          processor_merchant_id: globalState.get("merchantId"),
        });
      });

      it("Create Payment Intent", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVPaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("Payment Methods Call", () => {
        cy.paymentMethodsCallTest(globalState);
      });

      it("Confirm — save card on_session with CVV", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVOnSession"];
        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("Retrieve Payment", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVOnSession"];
        cy.retrievePaymentCallTest({ globalState, data });
      });

      it("List Customer PM by client secret — verify requires_cvv=true", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVListPMOnSession"];
        cy.listCustomerPMByClientSecret(globalState, data);
      });

      it("Create Payment Intent for saved card use", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("Payment Methods Call", () => {
        cy.paymentMethodsCallTest(globalState);
      });

      it("Save Card Confirm with CVV — expect success", () => {
        const saveCardBody = Cypress._.cloneDeep(fixtures.saveCardConfirmBody);
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVSavedCardWithCVV"];
        cy.saveCardConfirmCallTest(saveCardBody, data, globalState);
      });
    }
  );

  context(
    "Set requires_cvv=false via superposition — verify off-session saved card succeeds without CVV",
    () => {
      let shouldContinue = true;

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Create Customer", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      it("Set requires_cvv=false via superposition", () => {
        cy.setSuperpositionConfig(globalState, "payments.requires_cvv", false, {
          provider_merchant_id: globalState.get("merchantId"),
          processor_merchant_id: globalState.get("merchantId"),
        });
      });

      it("Create Payment Intent (off_session)", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVFalsePaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("Payment Methods Call", () => {
        cy.paymentMethodsCallTest(globalState);
      });

      it("Confirm — save card off_session (no CVV required)", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVOffSessionMandate"];
        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("List Customer PM by client secret — verify requires_cvv=false", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVListPMOffSession"];
        cy.listCustomerPMByClientSecret(globalState, data);
      });

      it("Create Payment Intent for saved card use (off_session)", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVFalsePaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("Payment Methods Call", () => {
        cy.paymentMethodsCallTest(globalState);
      });

      it("List Customer PM — get fresh payment token for saved card use", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVListPMOffSession"];
        cy.listCustomerPMByClientSecret(globalState, data);
      });

      it("Save Card Confirm without CVV — expect success", () => {
        const saveCardBody = Cypress._.cloneDeep(fixtures.saveCardConfirmBody);
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVFalseSavedCardWithoutCVV"];
        cy.saveCardConfirmCallTest(saveCardBody, data, globalState);
      });
    }
  );

  context(
    "Delete requires_cvv config, verify default behavior reverts to true",
    () => {
      let shouldContinue = true;

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Delete requires_cvv config via superposition", () => {
        cy.deleteSuperpositionConfig(globalState, {
          provider_merchant_id: globalState.get("merchantId"),
          processor_merchant_id: globalState.get("merchantId"),
        });
      });

      it("Create Customer", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      it("Create Payment Intent", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVPaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("Payment Methods Call", () => {
        cy.paymentMethodsCallTest(globalState);
      });

      it("Confirm — save card on_session with CVV", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVOnSession"];
        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      it("List Customer PM — verify requires_cvv reverts to default (true)", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVListPMOnSession"];
        cy.listCustomerPMByClientSecret(globalState, data);
      });
    }
  );

  context("Invalid CVV format validation", () => {
    it("Confirm with short CVV (IR_16)", () => {
      let shouldContinue = true;

      cy.step("Create Payment Intent for short CVV test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVPaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Confirm Payment with short CVV (expect 400 IR_16)", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Confirm with short CVV");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVInvalidCVVShort"];
        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      });
    });

    it("Confirm with long CVV (IR_16)", () => {
      let shouldContinue = true;

      cy.step("Create Payment Intent for long CVV test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVPaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Confirm Payment with long CVV (expect 400 IR_16)", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Confirm with long CVV");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVInvalidCVVLong"];
        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      });
    });

    it("Confirm with non-numeric CVV (IR_07)", () => {
      let shouldContinue = true;

      cy.step("Create Payment Intent for non-numeric CVV test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVPaymentIntent"];
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Confirm Payment with non-numeric CVV (expect 400 IR_07)", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Confirm with non-numeric CVV");
          return;
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["RequiresCVVInvalidCVVNonNumeric"];
        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      });
    });
  });
});

// Modular Payment Method Service (75-ModularPmCardCvcVariations), runs only with PM_FLOW=modular
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Card CVC variations", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own merchant and customer, so put the
  // shared state back when they are done: the legacy specs that follow keep
  // using the merchant, API key and customer they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmFlow(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  // Known product bug (MODULAR_PM_SERVICE_ISSUES.md): confirming a payment
  // with a saved PM that has no CVC, and no CVC at confirm, returns 500 HE_00.
  // A missing CVC must never produce a 5xx, so the "no CVC at confirm" tests
  // below keep failing until the service is fixed.
  context("Card saved without CVC", () => {
    it("Create a card without CVC (with cardholder name) -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvc, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvc,
        modularPmGlobalState
      );
    });

    it("Create a card without CVC (with cardholder name) -> Pay with pm_id and CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcPayWithCvc, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcPayWithCvc,
        modularPmGlobalState,
        "123"
      );
    });

    it("Create a card without CVC (without cardholder name) -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcNoHolderName, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcNoHolderName,
        modularPmGlobalState
      );
    });

    it("Create a card without CVC (without cardholder name) -> Pay with pm_id and CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateNoCvcNoHolderNamePayWithCvc,
        modularPmGlobalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcNoHolderNamePayWithCvc,
        modularPmGlobalState,
        "123"
      );
    });

    it("Create a card without CVC (with empty cardholder name) -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateNoCvcEmptyHolderName,
        modularPmGlobalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcEmptyHolderName,
        modularPmGlobalState
      );
    });

    it("Create a card without CVC (with empty cardholder name) -> Pay with pm_id and CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateNoCvcEmptyHolderNamePayWithCvc,
        modularPmGlobalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcEmptyHolderNamePayWithCvc,
        modularPmGlobalState,
        "123"
      );
    });
  });

  context("Card saved with CVC", () => {
    it("Create a card with CVC -> Pay with pm_id and the saved CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreatePersistent, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreatePersistent,
        modularPmGlobalState
      );
    });

    it("Create a card with CVC -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateWithCvcPayWithoutCvc,
        modularPmGlobalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateWithCvcPayWithoutCvc,
        modularPmGlobalState,
        null
      );
    });
  });

  context("Payment method session", () => {
    it("Create a session -> Confirm without card_cvc is rejected", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionPersistent,
        modularPmGlobalState
      );
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmNoCvc,
        modularPmGlobalState
      );
    });
  });

  // The collection's saved-card cases: a wrong CVC, and the card saved again
  // with its CVC (the stored CVC is single-use, so saving it again refreshes it).
  context("Wrong CVC and saving the card again", () => {
    it("Create a card with a CVC -> pay with a wrong CVC is not a server error", () => {
      cy.pmCreateTest(pmCreate.PmCreateSavedForWrongCvc, modularPmGlobalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.WrongCvcNotAServerError,
        modularPmGlobalState
      );
    });

    it("Save the same card again with its CVC -> the same payment method, CVC stored again", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateSavedForWrongCvcAgain,
        modularPmGlobalState
      );
    });
  });
});

// Modular Payment Method Service (76-ModularPmCardCvcFlagVariations), runs only with PM_FLOW=modular
// Follow-up to 0018 (card CVC variations): pays saved cards with and without a
// CVC at confirm while `payments.requires_cvv` is on and off. With it on a
// payment without a CVC must be rejected (a 4xx, never a 500); with it off the
// CVC is not read, so the payment goes through with or without one. The flag is
// scoped to the merchant, so the spec creates its own merchant and connector.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Card CVC with requires_cvv on and off", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own merchant and customer, so put the
  // shared state back when they are done: the legacy specs that follow keep
  // using the merchant, API key and customer they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;
  const setRequiresCvv = (value) =>
    cy.setSuperpositionConfig(
      modularPmGlobalState,
      "payments.requires_cvv",
      value,
      {
        provider_merchant_id: modularPmGlobalState.get("merchantId"),
        processor_merchant_id: modularPmGlobalState.get("merchantId"),
      }
    );

  // A new customer, so each context can save the same cards again.
  const newCustomer = () =>
    cy.customerCreateCall(modularPmGlobalState, fixtures.customerCreate);

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmFlow(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
        return;
      }
      if (!modularPmGlobalState.get("superpositionBaseUrl")) {
        cy.task("cli_log", "Superposition not configured — skipping the spec");
        modularPmSpecShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  context("Setup - merchant, api key, connector account", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(
        fixtures.merchantCreateBody,
        modularPmGlobalState
      );
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, modularPmGlobalState);
    });

    it("Connector create call", () => {
      cy.createConnectorCallTest(
        "payment_processor",
        fixtures.createConnectorBody,
        payment_methods_enabled,
        modularPmGlobalState
      );
    });

    it("org - enable the modular payment method service", () => {
      cy.setSuperpositionConfigs(
        modularPmGlobalState,
        { "system.should_call_pm_modular_service": true },
        { organization_id: modularPmGlobalState.get("organizationId") }
      );
    });
  });

  context("requires_cvv on (default)", () => {
    it("merchant - requires_cvv on, new customer", () => {
      setRequiresCvv(true);
      newCustomer();
    });

    it("Card saved without a CVC, paid with a CVC -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcPayWithCvc, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcPayWithCvc,
        modularPmGlobalState,
        "123"
      );
    });

    it("Card saved with a CVC, paid with it -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreatePersistent, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreatePersistent,
        modularPmGlobalState
      );
    });

    it("Card saved without a CVC, paid with no CVC -> rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvc, modularPmGlobalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.MissingCvcRejected,
        modularPmGlobalState
      );
    });

    it("Card saved with a CVC, paid with no CVC -> rejected", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateWithCvcPayWithoutCvc,
        modularPmGlobalState
      );
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.MissingCvcRejected,
        modularPmGlobalState
      );
    });

    it("Card saved without a CVC, paid with an empty CVC -> fails at the connector", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcNoHolderName, modularPmGlobalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.EmptyCvcFailsAtConnector,
        modularPmGlobalState
      );
    });
  });

  context("requires_cvv off", () => {
    it("merchant - requires_cvv off, new customer", () => {
      setRequiresCvv(false);
      newCustomer();
    });

    it("Card saved without a CVC, paid with no CVC -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvc, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvc,
        modularPmGlobalState
      );
    });

    it("Card saved with a CVC, paid with no CVC -> retrieve", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateWithCvcPayWithoutCvc,
        modularPmGlobalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateWithCvcPayWithoutCvc,
        modularPmGlobalState,
        null
      );
    });

    it("A CVC sent at confirm still works -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcPayWithCvc, modularPmGlobalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcPayWithCvc,
        modularPmGlobalState,
        "123"
      );
    });

    it("merchant - requires_cvv back on", () => {
      setRequiresCvv(true);
    });
  });
});

// Modular Payment Method Service (81-ModularPmThreeDSRequiresCvv), runs only with PM_FLOW=modular
// `payments.requires_cvv` (Superposition, default true) decides whether a saved
// card must be confirmed with its CVC. It is scoped to the merchant, so this
// spec creates its own merchant and connector and cannot change the setting for
// other specs. The card is the 3DS challenge card, so each payment goes through
// the redirect.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - 3DS payment with requires_cvv on and off", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own merchant and customer, so put the
  // shared state back when they are done: the legacy specs that follow keep
  // using the merchant, API key and customer they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;
  const threeDsRequest = () => ({
    ...fixtures.modularPmServicePaymentsCall,
    amount: 11500,
    return_url: "https://hyperswitch.io",
  });
  const setRequiresCvv = (value) =>
    cy.setSuperpositionConfig(
      modularPmGlobalState,
      "payments.requires_cvv",
      value,
      {
        provider_merchant_id: modularPmGlobalState.get("merchantId"),
        processor_merchant_id: modularPmGlobalState.get("merchantId"),
      }
    );

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmFlow(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
        return;
      }
      if (!modularPmGlobalState.get("superpositionBaseUrl")) {
        cy.task("cli_log", "Superposition not configured — skipping the spec");
        modularPmSpecShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  context("Setup - merchant, api key, connector account and customer", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(
        fixtures.merchantCreateBody,
        modularPmGlobalState
      );
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, modularPmGlobalState);
    });

    it("Connector create call", () => {
      cy.createConnectorCallTest(
        "payment_processor",
        fixtures.createConnectorBody,
        payment_methods_enabled,
        modularPmGlobalState
      );
    });

    it("Customer create call", () => {
      cy.customerCreateCall(modularPmGlobalState, fixtures.customerCreate);
    });

    it("org - enable the modular payment method service", () => {
      cy.setSuperpositionConfigs(
        modularPmGlobalState,
        { "system.should_call_pm_modular_service": true },
        { organization_id: modularPmGlobalState.get("organizationId") }
      );
    });
  });

  context("requires_cvv on (default)", () => {
    it("merchant - requires_cvv on", () => {
      setRequiresCvv(true);
    });

    it("Create a card -> 3DS payment with the CVC -> redirection -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, modularPmGlobalState);
      cy.pmThreeDsPayTest(
        threeDsRequest(),
        pmCreate.PmCreate3dsChallenge,
        modularPmGlobalState
      );
    });
  });

  context("requires_cvv off", () => {
    it("merchant - requires_cvv off", () => {
      setRequiresCvv(false);
    });

    it("3DS payment with the saved card and no CVC -> redirection -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, modularPmGlobalState);
      cy.pmThreeDsPayTest(
        threeDsRequest(),
        pmCreate.PmCreate3dsChallenge,
        modularPmGlobalState,
        { confirmCvc: null }
      );
    });

    it("3DS payment with a CVC still works", () => {
      cy.pmThreeDsPayTest(
        threeDsRequest(),
        pmCreate.PmCreate3dsChallenge,
        modularPmGlobalState
      );
    });
  });
});
