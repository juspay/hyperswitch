import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmPayment } from "../../configs/Payment/ModularPm";

let modularPmGlobalState;
let globalState;
let connector;

describe("MIT with Limited Card Data", () => {
  before(function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        connector = globalState.get("connectorId");
        if (
          utils.shouldIncludeConnector(
            connector,
            utils.CONNECTOR_LISTS.INCLUDE.MIT_WITH_LIMITED_CARD_DATA
          )
        ) {
          skip = true;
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

  context("MIT with Limited Card Data - Auto Capture", () => {
    it("mit-card-limited-data-test", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["MITWithLimitedCardData"];
      cy.mitUsingCardWithLimitedData(
        fixtures.cardLimitedDataMITBody,
        data,
        globalState
      );
    });
  });
});

// Modular Payment Method Service (86-ModularPmMitLimitedCardFlag), runs only with PM_FLOW=modular
// A MIT that sends only card details and the network transaction id
// (`recurring_details` of type `card_with_limited_data`, no pm id or mandate id)
// is only accepted when `payments.should_enable_mit_with_limited_card_data` is
// on (core/payments.rs `validate_for_proxy_payment`); otherwise it answers
// 400 IR_19 "Payment method type not supported" (reason "MIT with Limited Card
// Data"). The key is scoped to the merchant, so this spec creates its own
// merchant and connector and cannot change another spec's setting. The CIT
// before it keeps the network transaction id the MIT is sent with.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - MIT with limited card data and its flag", () => {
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
  const setLimitedCardMit = (value) =>
    cy.setSuperpositionConfig(
      modularPmGlobalState,
      "payments.should_enable_mit_with_limited_card_data",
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

    it("CIT with a raw card keeps the network transaction id", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentRawCardCitForNtid,
        modularPmGlobalState
      );
    });
  });

  context("Flag off (default)", () => {
    it("merchant - flag off", () => {
      setLimitedCardMit(false);
    });

    it("MIT with limited card data -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitLimitedCardNotEnabled,
        modularPmGlobalState
      );
    });
  });

  context("Flag on", () => {
    it("merchant - flag on", () => {
      setLimitedCardMit(true);
    });

    it("MIT with limited card data is accepted", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitLimitedCardEnabled,
        modularPmGlobalState
      );
    });
  });
});
