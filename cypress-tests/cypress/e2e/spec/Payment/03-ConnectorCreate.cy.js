import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import * as utils from "../../configs/Payment/Utils";
import { createSurchargeConnectorIfConfigured } from "../../../utils/externalSurcharge";

let globalState;
describe("Connector Account Create flow test", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  after("flush global state", () => {
    // Keep a copy of the suite merchant, api key and connector. A spec that
    // switches to a merchant of its own restores it from here
    // (`restoreSuiteMerchant`), even when the state it started with was bad.
    cy.rememberSuiteMerchant(globalState);
    cy.task("setGlobalState", globalState.data);
  });

  it("Create merchant connector account", () => {
    cy.createConnectorCallTest(
      "payment_processor",
      fixtures.createConnectorBody,
      payment_methods_enabled,
      globalState
    );
  });

  it("Create the surcharge processor connector (InterPayments) if configured", () => {
    createSurchargeConnectorIfConfigured(globalState);
  });

  it("Create multiple business profiles and merchant connector accounts", () => {
    utils.createBusinessProfilesAndMerchantConnectorAccounts(
      "payment_processor",
      fixtures.createConnectorBody,
      fixtures.businessProfile.bpCreate,
      globalState,
      payment_methods_enabled
    );
  });
});
