import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmCreate, pmFingerprint } from "../../configs/Payment/ModularPm";

let globalState;

const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Follow-up to 0020 (merchant-scoped card fingerprint): what the fingerprint
// depends on, a saved card paid and read back, deleting and creating a card
// again, the flag switched off and on, and the fingerprint on another
// merchant. Flags are scoped to the organization, so the spec creates its own
// merchant (and, for the last context, a second one in another organization).
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Merchant-scoped fingerprint variations", () => {
  let specShouldSkip = false;
  let savedGlobalState;

  // This spec creates two merchants of its own (the second has no connector
  // account). Put the suite merchant back when it is done, so the specs that
  // follow keep using its api key and connector. 03-ConnectorCreate keeps a
  // copy of it; without one (03 not run in this process) fall back to the state
  // this spec started with.
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      savedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the suite merchant", () => {
    cy.task("getGlobalState").then((state) => {
      const restoreFrom = new State(state);
      cy.restoreSuiteMerchant(restoreFrom).then((restored) => {
        if (!restored && savedGlobalState) {
          cy.task("setGlobalState", savedGlobalState);
        }
      });
    });
  });

  const fingerprintFlags = (value) =>
    cy.setSuperpositionConfigs(
      globalState,
      {
        "vaulting.should_generate_merchant_scoped_payment_method_fingerprint":
          value,
      },
      { organization_id: globalState.get("organizationId") }
    );
  const newCustomer = (prefix) =>
    cy.customerCreateCall(globalState, {
      ...fixtures.customerCreate,
      merchant_reference_id: `${prefix}_${Date.now()}`,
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

  context(
    "Setup - merchant, api key, connector account and org configs",
    () => {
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

      it("org - modular service on, fingerprint on", () => {
        fingerprintFlags(true);
      });
    }
  );

  context("The fingerprint depends on the card number", () => {
    it("Create a card -> fingerprint_id is returned", () => {
      newCustomer("fp_base");
      cy.pmCreateTest(pmFingerprint.CardBase, globalState);
    });

    it("Same number, other holder name, expiry and CVC, other customer -> new payment method, same fingerprint_id", () => {
      newCustomer("fp_other_holder");
      cy.pmCreateTest(pmFingerprint.CardOtherHolderAndExpiry, globalState);
    });
  });

  context("A fingerprinted card paid end to end", () => {
    it("Create a card -> pay with pm_id -> retrieve", () => {
      newCustomer("fp_paid");
      cy.pmCreateTest(pmCard("PmServiceFingerprintPaidCard"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceFingerprintPaidCard"),
        globalState
      );
    });

    it("The payment method still carries the same fingerprint_id", () => {
      cy.pmGetTest(pmFingerprint.GetPaidCard, globalState);
    });
  });

  context("Failures and delete", () => {
    it("A Luhn-invalid card is rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidCardNumber, globalState);
    });

    it("Create a card, delete it, create it again -> new payment method, same fingerprint_id", () => {
      newCustomer("fp_delete");
      cy.pmCreateTest(pmFingerprint.CardToDelete, globalState);
      cy.pmDeleteTest(pmFingerprint.DeleteCard, globalState);
      cy.pmCreateTest(pmFingerprint.CardRecreated, globalState);
    });
  });

  context("The flag switched off and on", () => {
    it("org - fingerprint off", () => {
      fingerprintFlags(false);
    });

    it("Create a card -> fingerprint_id is not returned", () => {
      newCustomer("fp_toggle");
      cy.pmCreateTest(pmFingerprint.CardWhileOff, globalState);
    });

    it("The card saved with the flag on reads back without a fingerprint_id while the flag is off", () => {
      cy.then(() => {
        globalState.set("paymentMethodId", globalState.get("fpPaidPmId"));
      });
      cy.pmGetTest(pmFingerprint.GetPaidCardFlagOff, globalState);
    });

    it("org - fingerprint back on", () => {
      fingerprintFlags(true);
    });

    it("The same card reads back with its fingerprint_id again, so it was stored all along", () => {
      cy.then(() => {
        globalState.set("paymentMethodId", globalState.get("fpPaidPmId"));
      });
      cy.pmGetTest(pmFingerprint.GetPaidCard, globalState);
    });

    it("The card created while off, created again -> same payment method", () => {
      cy.pmCreateTest(pmFingerprint.CardWhileOffThenOn, globalState);
    });

    it("A different card -> fingerprint_id is returned again", () => {
      cy.pmCreateTest(pmFingerprint.CardAfterFlagOn, globalState);
    });
  });

  context("Another merchant", () => {
    it("Create a second merchant, api key and customer", () => {
      cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });

    it("org - modular service on, fingerprint on for the second organization", () => {
      fingerprintFlags(true);
    });

    it("The first card of this spec -> a different fingerprint_id", () => {
      cy.pmCreateTest(pmFingerprint.CardBaseOtherMerchant, globalState);
    });
  });
});
