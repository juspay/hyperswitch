import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmPayment } from "../../configs/ModularPmService/Commons";

let globalState;

// A MIT that sends only card details and the network transaction id
// (`recurring_details` of type `card_with_limited_data`, no pm id or mandate id)
// is only accepted when `payments.should_enable_mit_with_limited_card_data` is
// on (core/payments.rs `validate_for_proxy_payment`); otherwise it answers
// 400 IR_19 "Payment method type not supported" (reason "MIT with Limited Card
// Data"). The key is scoped to the merchant, so this spec creates its own
// merchant and connector and cannot change another spec's setting. The CIT
// before it keeps the network transaction id the MIT is sent with.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - MIT with limited card data and its flag", () => {
  let specShouldSkip = false;
  const setLimitedCardMit = (value) =>
    cy.setSuperpositionConfig(
      globalState,
      "payments.should_enable_mit_with_limited_card_data",
      value,
      {
        provider_merchant_id: globalState.get("merchantId"),
        processor_merchant_id: globalState.get("merchantId"),
      }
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

    it("CIT with a raw card keeps the network transaction id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentRawCardCitForNtid, globalState);
    });
  });

  context("Flag off (default)", () => {
    it("merchant - flag off", () => {
      setLimitedCardMit(false);
    });

    it("MIT with limited card data -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitLimitedCardNotEnabled,
        globalState
      );
    });
  });

  context("Flag on", () => {
    it("merchant - flag on", () => {
      setLimitedCardMit(true);
    });

    it("MIT with limited card data is accepted", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitLimitedCardEnabled, globalState);
    });
  });
});
