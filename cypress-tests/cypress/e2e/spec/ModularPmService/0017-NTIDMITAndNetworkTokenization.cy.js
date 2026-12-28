import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmCustomer,
  pmGet,
  pmPayment,
  pmProfile,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Sections 09 (MIT & token edge cases) and 11 (NTID MIT, network
// tokenization) of the Supergroup_Modular_PM collection, minus what
// 0006/0008/0010/0015 already cover (MIT-without-CVC, MIT-after-delete,
// pm_token off_session against volatile/persistent, zero-auth CIT -> MIT).
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - MIT edge cases, NTID MIT, network tokenization", () => {
  let specShouldSkip = false;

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

  // A new customer with the Mastercard saved with the given storage type.
  const createCustomerAndPm = (
    prefix,
    entry = pmCreate.PmCreateMastercardPersistent
  ) => {
    cy.customerCreateCall(globalState, {
      ...fixtures.customerCreate,
      merchant_reference_id: `${prefix}_${Date.now()}`,
    });
    cy.pmCreateTest(entry, globalState);
  };

  context("MIT request-shape edge cases", () => {
    it("Create customer and a persistent card PM", () => {
      createCustomerAndPm("s2s_mit_edge");
    });

    it("off_session=true WITHOUT recurring_details -> 400", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitNoRecurringDetails, globalState);
    });

    it("recurring_details WITHOUT the off_session flag - clean response", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitByPmIdWithoutOffSession,
        globalState
      );
    });

    it("MIT on a FRESH volatile PM (never paid, never consented) -> not eligible", () => {
      createCustomerAndPm("s2s_mit_vol", pmCreate.PmCreateMastercardVolatile);
      cy.pmPaymentTest(pmPayment.PmPaymentMitFreshVolatile, globalState);
    });

    it("Pay with a guest volatile PM (no customer)", () => {
      cy.pmCreateTest(pmCreate.PmCreateMastercardGuestVolatile, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentGuestVolatile, globalState);
    });
  });

  context("NTID MIT (connector-agnostic MIT enabled on the profile)", () => {
    before(() => {
      cy.pmProfileUpdateTest(pmProfile.ConnectorAgnosticMitOn, globalState);
    });

    after(() => {
      cy.pmProfileUpdateTest(pmProfile.ConnectorAgnosticMitOff, globalState);
    });

    it("Create player + card, run the consented CIT that carries the network transaction id", () => {
      createCustomerAndPm("s2s_ntid");
      cy.pmPaymentTest(pmPayment.PmPaymentConsentedCit1501, globalState);
    });

    it("Saved card carries the network transaction id from the CIT", () => {
      cy.pmGetTest(pmGet.PmGetCarriesNtid, globalState);
    });

    it("MIT by payment_method_id succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitByPmId1503, globalState);
    });

    it("NTID MIT without network_transaction_id -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentNtidMitWithoutNtid, globalState);
    });
  });

  // The Postman journey names the customer by its merchant reference id; the
  // same MIT with the internal id and with the reference id must both work.
  context("NTID MIT with the customer's merchant reference id", () => {
    before(() => {
      globalState.set("ntidReferenceId", `s2s_ntid_ref_${Date.now()}`);
      cy.pmProfileUpdateTest(pmProfile.ConnectorAgnosticMitOn, globalState);
    });

    after(() => {
      cy.pmProfileUpdateTest(pmProfile.ConnectorAgnosticMitOff, globalState);
    });

    it("Create the customer with a known reference id, save a card, run the consented CIT", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerNtidReference, globalState);
      cy.pmCreateTest(pmCreate.PmCreateMastercardPersistent, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentConsentedCit1501, globalState);
    });

    it("MIT by payment_method_id with the customer's internal id succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitByPmId1503, globalState);
    });

    it("MIT by payment_method_id with the customer's reference id succeeds", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitByPmIdReferenceCustomer,
        globalState
      );
    });
  });

  context("Network tokenization (enabled on the profile)", () => {
    before(() => {
      cy.pmProfileUpdateTest(pmProfile.NetworkTokenizationOn, globalState);
    });

    after(() => {
      cy.pmProfileUpdateTest(pmProfile.NetworkTokenizationOff, globalState);
    });

    it("Save a card on the network-tokenization profile", () => {
      createCustomerAndPm("s2s_nwt");
    });

    it("Retrieve the saved card -> still carries the network-tokenization data field", () => {
      cy.pmGetTest(pmGet.PmGetNetworkTokenizationField, globalState);
    });
  });
});
