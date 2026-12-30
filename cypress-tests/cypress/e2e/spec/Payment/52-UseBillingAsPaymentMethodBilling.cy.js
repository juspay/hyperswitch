import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, {
  CONNECTOR_LISTS,
  shouldIncludeConnector,
} from "../../configs/Payment/Utils";
import * as utils from "../../configs/Payment/Utils";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import { pmPayment } from "../../configs/Payment/ModularPm";

let modularPmGlobalState;
let globalState;

describe("Card - Use Billing As Payment Method Billing", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        const connector = globalState.get("connectorId");

        if (
          shouldIncludeConnector(
            connector,
            CONNECTOR_LISTS.INCLUDE.USE_BILLING_AS_PAYMENT_METHOD_BILLING
          )
        ) {
          skip = true;
          return;
        }
      })
      .then(() => {
        if (skip) {
          this.skip();
        }
      });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context(
    "Enable use_billing_as_payment_method_billing and create payment",
    () => {
      let shouldContinue = true;

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("enable-use-billing-as-payment-method-billing", () => {
        cy.UpdateBusinessProfileTest(
          fixtures.businessProfile.bpUpdate,
          false,
          false,
          false,
          false,
          false,
          globalState,
          "profile",
          true
        );
      });

      it("create-confirm-payment-with-billing-flag-enabled", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["UseBillingAsPaymentMethodBilling"];

        cy.createConfirmPaymentTest(
          fixtures.createConfirmPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("retrieve-payment-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["UseBillingAsPaymentMethodBilling"];

        cy.retrievePaymentCallTest({ globalState, data });
      });
    }
  );

  context(
    "Disable use_billing_as_payment_method_billing and create payment",
    () => {
      const shouldContinue = true;

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("disable-use-billing-as-payment-method-billing", () => {
        cy.UpdateBusinessProfileTest(
          fixtures.businessProfile.bpUpdate,
          false,
          false,
          false,
          false,
          false,
          globalState,
          "profile",
          false
        );
      });

      it("create-confirm-payment-with-billing-flag-disabled", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["UseBillingAsPaymentMethodBillingDisabled"];

        cy.createConfirmPaymentTest(
          fixtures.createConfirmPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
      });
    }
  );
});

// The connector's own test cards (configs/Payment/<Connector>.js, card_pm)
const pmCard = (name) =>
  getConnectorDetails(modularPmGlobalState.get("connectorId"))["card_pm"][name];

// Modular Payment Method Service (85-ModularPmBillingFlagVariations), runs only with PM_FLOW=modular
// `payments.should_prefer_request_billing_over_saved_pm_billing` (merchant
// scoped, default off) decides which billing a payment on a saved card carries
// as its payment method billing (payment_confirm.rs):
//   off - the saved card's billing is used;
//   on  - a top-level billing WITH location details replaces it; a billing
//         without location details (names only) never does.
// The saved cards carry a San Francisco billing and the payments send a
// Toronto one. A card is paid once (a second payment by pm id returns a known
// 500), so every payment uses its own card. The merchant is the suite's, so the
// spec switches the flag back off when it is done.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Saved card billing with the prefer-request-billing flag", () => {
  // The flag is merchant scoped and the merchant is shared with the specs that
  // follow, so put it back to its default when this spec is done
  after("reset prefer-request-billing", () => {
    if (modularPmSpecShouldSkip) {
      return;
    }
    setPreferRequestBilling(false);
  });

  let modularPmSavedGlobalState;

  // The modular specs can create their own customer (and, for the flag specs,
  // their own merchant), so put the shared state back when they are done: the
  // legacy specs that follow keep using the merchant, API key and customer
  // they started with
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
  const setPreferRequestBilling = (value) =>
    cy.setSuperpositionConfig(
      modularPmGlobalState,
      "payments.should_prefer_request_billing_over_saved_pm_billing",
      value,
      {
        provider_merchant_id: modularPmGlobalState.get("merchantId"),
        processor_merchant_id: modularPmGlobalState.get("merchantId"),
      }
    );

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmSpecEnabled(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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

  context("Setup - customer", () => {
    it("Customer create call", () => {
      cy.customerCreateCall(modularPmGlobalState, fixtures.customerCreate);
    });
  });

  context("Flag off (default): the saved card's billing is used", () => {
    it("merchant - flag off", () => {
      setPreferRequestBilling(false);
    });

    it("A payment with a Toronto billing carries the San Francisco billing", () => {
      cy.pmCreateTest(pmCard("PmServiceBillingCardA"), modularPmGlobalState);
      cy.pmPaymentTest(
        pmPayment.PmPaymentBillingSavedWins,
        modularPmGlobalState
      );
    });
  });

  context("Flag on: the request billing replaces the saved one", () => {
    it("merchant - flag on", () => {
      setPreferRequestBilling(true);
    });

    it("A payment with a Toronto billing carries the Toronto billing", () => {
      cy.pmCreateTest(pmCard("PmServiceBillingCardB"), modularPmGlobalState);
      cy.pmPaymentTest(
        pmPayment.PmPaymentBillingRequestWithLocation,
        modularPmGlobalState
      );
    });

    it("A billing with only names does not replace the saved billing", () => {
      cy.pmCreateTest(pmCard("PmServiceBillingCardC"), modularPmGlobalState);
      cy.pmPaymentTest(
        pmPayment.PmPaymentBillingRequestNameOnly,
        modularPmGlobalState
      );
    });
  });

  context("Flag switched back off", () => {
    it("merchant - flag off again", () => {
      setPreferRequestBilling(false);
    });

    it("A payment with a Toronto billing carries the San Francisco billing again", () => {
      cy.pmCreateTest(pmCard("PmServiceBillingCardD"), modularPmGlobalState);
      cy.pmPaymentTest(
        pmPayment.PmPaymentBillingSavedWins,
        modularPmGlobalState
      );
    });
  });
});
