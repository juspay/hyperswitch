import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmCustomer,
  pmGet,
  pmPayment,
  pmProfile,
} from "../../configs/Payment/ModularPm";

let modularPmGlobalState;
let globalState;
let connector;

describe("Card - Mandates using Network Transaction Id flow test", () => {
  before(function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        connector = globalState.get("connectorId");
        // Skip the test if the connector is not in the inclusion list
        // This is done because only cybersource is known to support at present
        if (
          utils.shouldIncludeConnector(
            connector,
            utils.CONNECTOR_LISTS.INCLUDE.MANDATES_USING_NTID_PROXY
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

  context(
    "Card - NoThreeDS Create and Confirm Automatic MIT payment flow test",
    () => {
      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.mitUsingNTID(
          fixtures.ntidConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
      });
    }
  );

  context(
    "Card - NoThreeDS Create and Confirm Manual MIT payment flow test",
    () => {
      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITManualCapture"];

        cy.mitUsingNTID(
          fixtures.ntidConfirmBody,
          data,
          true,
          "manual",
          globalState
        );
      });
    }
  );

  context(
    "Card - NoThreeDS Create and Confirm Automatic multiple MITs payment flow test",
    () => {
      it("Confirm No 3DS MIT -> Confirm No 3DS MIT", () => {
        let shouldContinue = true;

        cy.step("Confirm No 3DS MIT", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["MITAutoCapture"];

          cy.mitUsingNTID(
            fixtures.ntidConfirmBody,
            data,
            true,
            "automatic",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Confirm No 3DS MIT", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Confirm No 3DS MIT");
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["MITAutoCapture"];

          cy.mitUsingNTID(
            fixtures.ntidConfirmBody,
            data,
            true,
            "automatic",
            globalState
          );
        });
      });
    }
  );

  context(
    "Card - NoThreeDS Create and Confirm Manual multiple MITs payment flow test",
    () => {
      it("Confirm No 3DS MIT 1 -> mit-capture-call-test -> Confirm No 3DS MIT 2 -> mit-capture-call-test", () => {
        let shouldContinue = true;

        cy.step("Confirm No 3DS MIT 1", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["MITManualCapture"];

          cy.mitUsingNTID(
            fixtures.ntidConfirmBody,
            data,
            true,
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("mit-capture-call-test", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: mit-capture-call-test");
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["Capture"];

          cy.captureCallTest(fixtures.captureBody, data, globalState);

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Confirm No 3DS MIT 2", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Confirm No 3DS MIT 2");
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["MITManualCapture"];

          cy.mitUsingNTID(
            fixtures.ntidConfirmBody,
            data,
            true,
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("mit-capture-call-test", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: mit-capture-call-test");
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["Capture"];

          cy.captureCallTest(fixtures.captureBody, data, globalState);
        });
      });
    }
  );

  context(
    "Card - ThreeDS Create and Confirm Automatic multiple MITs payment flow test",
    () => {
      it("Confirm No 3DS MIT -> Confirm No 3DS MIT", () => {
        let shouldContinue = true;

        cy.step("Confirm No 3DS MIT", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["MITAutoCapture"];

          cy.mitUsingNTID(
            fixtures.ntidConfirmBody,
            data,
            true,
            "automatic",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Confirm No 3DS MIT", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Confirm No 3DS MIT");
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["MITAutoCapture"];

          cy.mitUsingNTID(
            fixtures.ntidConfirmBody,
            data,
            true,
            "automatic",
            globalState
          );
        });
      });
    }
  );

  context(
    "Card - ThreeDS Create and Confirm Manual multiple MITs payment flow",
    () => {
      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.mitUsingNTID(
          fixtures.ntidConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
      });
    }
  );
});

// Modular Payment Method Service (74-ModularPmNTIDMITAndNetworkTokenization), runs only with PM_FLOW=modular
// Sections 09 (MIT & token edge cases) and 11 (NTID MIT, network
// tokenization) of the Supergroup_Modular_PM collection, minus what
// 0006/0008/0010/0015 already cover (MIT-without-CVC, MIT-after-delete,
// pm_token off_session against volatile/persistent, zero-auth CIT -> MIT).
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - MIT edge cases, NTID MIT, network tokenization", () => {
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

  // A new customer with the Mastercard saved with the given storage type.
  const createCustomerAndPm = (
    prefix,
    entry = pmCreate.PmCreateMastercardPersistent
  ) => {
    cy.customerCreateCall(modularPmGlobalState, {
      ...fixtures.customerCreate,
      merchant_reference_id: `${prefix}_${Date.now()}`,
    });
    cy.pmCreateTest(entry, modularPmGlobalState);
  };

  context("MIT request-shape edge cases", () => {
    it("Create customer and a persistent card PM", () => {
      createCustomerAndPm("s2s_mit_edge");
    });

    it("off_session=true WITHOUT recurring_details -> 400", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitNoRecurringDetails,
        modularPmGlobalState
      );
    });

    it("recurring_details WITHOUT the off_session flag - clean response", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitByPmIdWithoutOffSession,
        modularPmGlobalState
      );
    });

    it("MIT on a FRESH volatile PM (never paid, never consented) -> not eligible", () => {
      createCustomerAndPm("s2s_mit_vol", pmCreate.PmCreateMastercardVolatile);
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitFreshVolatile,
        modularPmGlobalState
      );
    });

    it("Pay with a guest volatile PM (no customer)", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateMastercardGuestVolatile,
        modularPmGlobalState
      );
      cy.pmPaymentTest(pmPayment.PmPaymentGuestVolatile, modularPmGlobalState);
    });
  });

  context("NTID MIT (connector-agnostic MIT enabled on the profile)", () => {
    before(() => {
      cy.pmProfileUpdateTest(
        pmProfile.ConnectorAgnosticMitOn,
        modularPmGlobalState
      );
    });

    after(() => {
      cy.pmProfileUpdateTest(
        pmProfile.ConnectorAgnosticMitOff,
        modularPmGlobalState
      );
    });

    it("Create player + card, run the consented CIT that carries the network transaction id", () => {
      createCustomerAndPm("s2s_ntid");
      cy.pmPaymentTest(
        pmPayment.PmPaymentConsentedCit1501,
        modularPmGlobalState
      );
    });

    it("Saved card carries the network transaction id from the CIT", () => {
      cy.pmGetTest(pmGet.PmGetCarriesNtid, modularPmGlobalState);
    });

    it("MIT by payment_method_id succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitByPmId1503, modularPmGlobalState);
    });

    it("NTID MIT without network_transaction_id -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentNtidMitWithoutNtid,
        modularPmGlobalState
      );
    });
  });

  // The Postman journey names the customer by its merchant reference id; the
  // same MIT with the internal id and with the reference id must both work.
  context("NTID MIT with the customer's merchant reference id", () => {
    // Off by default: a customer_id on a payment is read as the customer's id
    // unless this merchant flag says it may be the merchant reference id.
    const setReferenceIdAsCustomerId = (value) =>
      cy.setSuperpositionConfig(
        modularPmGlobalState,
        "payments.use_merchant_reference_id_as_customer_id",
        value,
        {
          // this flag is read per provider merchant and organization
          organization_id: modularPmGlobalState.get("organizationId"),
          provider_merchant_id: modularPmGlobalState.get("merchantId"),
        }
      );

    before(() => {
      modularPmGlobalState.set("ntidReferenceId", `s2s_ntid_ref_${Date.now()}`);
      cy.pmProfileUpdateTest(
        pmProfile.ConnectorAgnosticMitOn,
        modularPmGlobalState
      );
      setReferenceIdAsCustomerId(true);
    });

    after(() => {
      setReferenceIdAsCustomerId(false);
      cy.pmProfileUpdateTest(
        pmProfile.ConnectorAgnosticMitOff,
        modularPmGlobalState
      );
    });

    it("Create the customer with a known reference id, save a card, run the consented CIT", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerNtidReference,
        modularPmGlobalState
      );
      cy.pmCreateTest(
        pmCreate.PmCreateMastercardPersistent,
        modularPmGlobalState
      );
      cy.pmPaymentTest(
        pmPayment.PmPaymentConsentedCit1501,
        modularPmGlobalState
      );
    });

    it("MIT by payment_method_id with the customer's internal id succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitByPmId1503, modularPmGlobalState);
    });

    it("MIT by payment_method_id with the customer's reference id succeeds", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitByPmIdReferenceCustomer,
        modularPmGlobalState
      );
    });
  });

  context("Network tokenization (enabled on the profile)", () => {
    before(() => {
      cy.pmProfileUpdateTest(
        pmProfile.NetworkTokenizationOn,
        modularPmGlobalState
      );
    });

    after(() => {
      cy.pmProfileUpdateTest(
        pmProfile.NetworkTokenizationOff,
        modularPmGlobalState
      );
    });

    it("Save a card on the network-tokenization profile", () => {
      createCustomerAndPm("s2s_nwt");
    });

    it("Retrieve the saved card with network tokenization on the profile", () => {
      cy.pmGetTest(pmGet.PmGetNetworkTokenizationField, modularPmGlobalState);
    });
  });
});
