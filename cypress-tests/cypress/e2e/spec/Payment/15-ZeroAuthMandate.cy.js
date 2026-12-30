import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmGet,
  pmPayment,
  pmSession,
  pmSessionConfirm,
} from "../../configs/Payment/ModularPm";
import {
  connectorCard,
  withConnectorCard,
} from "../../configs/Payment/ModularPmCards";

let modularPmGlobalState;
let globalState;
let originalCustomerId;

describe("Card - SingleUse Mandates flow test", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        originalCustomerId = globalState.get("customerId");

        // Skip running test against a connector that is added in the exclude list
        if (
          utils.shouldExcludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.EXCLUDE.MANDATE_ID_TEST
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

  after("flush global state", () => {
    // This spec's contexts create their own customers for local mandate/PMID
    // testing, overwriting globalState.customerId along the way. Restore the
    // original customer before flushing so later specs (which just read
    // globalState.customerId) don't inherit a customer scoped to this spec's
    // own mandate tests.
    globalState.set("customerId", originalCustomerId);
    cy.task("setGlobalState", globalState.data);
  });

  context("Card - Zero Auth Payment", () => {
    let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
    });

    it("Create Customer", () => {
      cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
    });

    it("Create No 3DS Payment Intent", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["ZeroAuthPaymentIntent"];

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });

    it("Confirm No 3DS payment", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["ZeroAuthConfirmPayment"];

      cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });

    it("Retrieve Payment Call Test", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["ZeroAuthConfirmPayment"];

      cy.retrievePaymentCallTest({ globalState, data });
    });

    it("Retrieve CustomerPM Call Test", () => {
      cy.listCustomerPMCallTest(globalState);
    });

    it("Create Recurring Payment Intent", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["PaymentIntentOffSession"];

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });

    it("Confirm Recurring Payment", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["SaveCardConfirmAutoCaptureOffSession"];

      cy.saveCardConfirmCallTest(
        fixtures.saveCardConfirmBody,
        data,
        globalState
      );

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });

    it("retrieve-payment-call-test", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["SaveCardConfirmAutoCaptureOffSession"];

      cy.retrievePaymentCallTest({ globalState, data });
    });

    it("Customer delete call", () => {
      cy.customerDeleteCall(globalState);
    });
  });

  context(
    "Card - Zero auth Mandate flow Using PMID (create and confirm)",
    () => {
      let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Create Customer", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      it("Create No 3DS Payment Intent", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ZeroAuthPaymentIntent"];

        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("Confirm No 3DS payment", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ZeroAuthConfirmPayment"];

        cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("retrieve-payment-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ZeroAuthMandate"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.mitUsingPMId(
          fixtures.pmIdConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
      });

      it("retrieve-payment-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.mitUsingPMId(
          fixtures.pmIdConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
      });

      it("retrieve-payment-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      it("Customer delete call", () => {
        cy.customerDeleteCall(globalState);
      });
    }
  );

  context("Card - Zero auth Mandate flow Using PMID (create + confirm)", () => {
    let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
    });

    it("Create Customer", () => {
      cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
    });

    it("Confirm No 3DS CIT", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["ZeroAuthConfirmPayment"];

      cy.citForMandatesCallTest(
        fixtures.citConfirmBody,
        data,
        true,
        "automatic",
        "setup_mandate",
        globalState
      );

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });

    it("retrieve-payment-call-test", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["ZeroAuthMandate"];

      cy.retrievePaymentCallTest({ globalState, data });
    });

    it("Confirm No 3DS MIT", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["MITAutoCapture"];

      cy.mitUsingPMId(
        fixtures.pmIdConfirmBody,
        data,
        true,
        "automatic",
        globalState
      );
    });

    it("retrieve-payment-call-test", () => {
      const data = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["MITAutoCapture"];

      cy.retrievePaymentCallTest({ globalState, data });
    });

    // No "Customer delete call" here: the CIT above uses payment_type
    // "setup_mandate", which creates a Mandate record that stays Active.
    // delete_customer refuses to delete a customer with an active mandate
    // (crates/router/src/core/customers.rs), so this customer can't be
    // cleaned up this way.
  });

  context(
    "Card - Zero auth Mandate flow with Manual Capture Using NTID and Card Details (create + confirm)",
    () => {
      let shouldContinue = true;

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Create Customer", function () {
        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.ZERO_AUTH_MANDATE
          )
        ) {
          this.skip();
        }

        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      it("Confirm No 3DS CIT", function () {
        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.ZERO_AUTH_MANDATE
          )
        ) {
          this.skip();
        }

        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ZeroAuthConfirmPaymentManual"];

        cy.citForMandatesCallTest(
          fixtures.citConfirmBody,
          data,
          true,
          "manual",
          "setup_mandate",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("retrieve-payment-call-test", function () {
        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.ZERO_AUTH_MANDATE
          )
        ) {
          this.skip();
        }

        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ZeroAuthMandate"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      it("Confirm No 3DS MIT", function () {
        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.ZERO_AUTH_MANDATE
          )
        ) {
          this.skip();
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

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("mit-capture-call-test", function () {
        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.ZERO_AUTH_MANDATE
          )
        ) {
          this.skip();
        }

        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Capture"];

        cy.captureCallTest(fixtures.captureBody, data, globalState);
      });

      it("retrieve-payment-call-test", function () {
        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.ZERO_AUTH_MANDATE
          )
        ) {
          this.skip();
        }

        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Capture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      // No "Customer delete call" here: the CIT above uses payment_type
      // "setup_mandate", which creates a Mandate record that stays Active.
      // delete_customer refuses to delete a customer with an active mandate
      // (crates/router/src/core/customers.rs), so this customer can't be
      // cleaned up this way.
    }
  );
});

// Modular Payment Method Service (72-ModularPmZeroAuthMandateAndMITValidations), runs only with PM_FLOW=modular
// The "e. Zero-auth CIT -> non-zero MIT" folder from the
// Supergroup_Modular_PM collection (08.1-08.5), plus the MIT negative cases
// from folder "d" (WPG-C11/C12) not already covered by
// 63-ModularPmPMSessionConfirmAndMIT.cy.js / 65-ModularPmMandateListAndRevoke.cy.js: a
// zero-auth CIT (amount 0, setup_mandate) establishes a connector mandate
// without moving money, then a real, non-zero MIT reuses it.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Zero-auth CIT and MIT validations", () => {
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

  // A customer with a saved Mastercard, the card the zero-auth CIT is known
  // to work with.
  const createCustomerAndCard = (prefix) => {
    cy.customerCreateCall(modularPmGlobalState, {
      ...fixtures.customerCreate,
      merchant_reference_id: `${prefix}_${Date.now()}`,
    });
    cy.pmCreateTest(
      pmCreate.PmCreateMastercardPersistent,
      modularPmGlobalState
    );
  };

  // The shared entries for a zero-auth CIT missing billing, browser_info or
  // setup_future_usage expect a rejection. A connector that does not require the
  // field (Stripe, as the legacy zero-auth requests show) accepts the payment,
  // and says so with PmServiceZeroAuthFieldOptional in its card_pm config.
  const zeroAuthMissingField = (entry) => {
    const accepted = getConnectorDetails(
      modularPmGlobalState.get("connectorId")
    )["card_pm"]["PmServiceZeroAuthFieldOptional"];
    return accepted ? { ...entry, Response: accepted.Response } : entry;
  };

  context(
    "Zero-auth CIT establishes a mandate, then a non-zero MIT reuses it",
    () => {
      it("Create customer and a persistent card PM", () => {
        createCustomerAndCard("s2s_zeroauth");
      });

      it("Zero-auth CIT: amount 0, succeeds and establishes the mandate", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, modularPmGlobalState);
        cy.then(() => {
          modularPmGlobalState.set(
            "zeroAuthPaymentId",
            modularPmGlobalState.get("paymentID")
          );
        });
      });

      it("Non-zero MIT (1000) after zero-auth, no CVC needed", () => {
        cy.pmPaymentTest(
          pmPayment.PmPaymentMitByPmId1000,
          modularPmGlobalState
        );
        cy.then(() => {
          modularPmGlobalState.set(
            "mitPaymentId",
            modularPmGlobalState.get("paymentID")
          );
        });
      });

      it("A second, differently-amounted MIT (2550) also succeeds", () => {
        cy.pmPaymentTest(
          pmPayment.PmPaymentMitByPmId2550,
          modularPmGlobalState
        );
      });

      it("MIT with manual capture -> requires_capture, then captured", () => {
        cy.pmPaymentTest(
          pmPayment.PmPaymentMitByPmIdManual,
          modularPmGlobalState
        );
        cy.captureCallTest(
          pmPayment.PmPaymentCapture1000.Request,
          pmPayment.PmPaymentCapture1000,
          modularPmGlobalState
        );
      });

      it("Refund the non-zero MIT (full)", () => {
        cy.then(() => {
          modularPmGlobalState.set(
            "paymentID",
            modularPmGlobalState.get("mitPaymentId")
          );
        });
        cy.refundCallTest(
          pmPayment.PmPaymentRefund1000.Request,
          pmPayment.PmPaymentRefund1000,
          modularPmGlobalState
        );
      });

      it("Refund the zero-auth payment -> rejected", () => {
        cy.then(() => {
          modularPmGlobalState.set(
            "paymentID",
            modularPmGlobalState.get("zeroAuthPaymentId")
          );
        });
        cy.refundCallTest(
          pmPayment.PmPaymentRefundZeroAuth.Request,
          pmPayment.PmPaymentRefundZeroAuth,
          modularPmGlobalState
        );
      });
    }
  );

  context("Zero-auth CIT validations", () => {
    it("Create customer and a persistent card PM for validations", () => {
      createCustomerAndCard("s2s_zeroauth_val");
    });

    it("Zero-auth with amount_to_capture set -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthAmountToCapture,
        modularPmGlobalState
      );
    });

    it("Zero-auth WITHOUT customer_acceptance -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthNoAcceptance,
        modularPmGlobalState
      );
    });

    it("Zero-auth WITHOUT setup_future_usage -> rejected, or accepted if the connector does not need it", () => {
      cy.pmPaymentTest(
        zeroAuthMissingField(pmPayment.PmPaymentZeroAuthNoSetupFutureUsage),
        modularPmGlobalState
      );
    });
  });

  context("MIT negative cases", () => {
    it("Create customer A with a card and establish a mandate", () => {
      createCustomerAndCard("s2s_mit_neg_a");
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, modularPmGlobalState);
    });

    it("MIT with ANOTHER customer's customer_id -> rejected", () => {
      cy.customerCreateCall(modularPmGlobalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_mit_neg_b_${Date.now()}`,
      });
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitByPmIdOtherCustomer,
        modularPmGlobalState
      );
    });

    it("MIT WITHOUT customer_id -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitByPmIdNoCustomer,
        modularPmGlobalState
      );
    });
  });

  context("Zero-auth failures and success on a saved card", () => {
    it("Create a customer and a saved card", () => {
      createCustomerAndCard("s2s_zeroauth_cfg");
    });

    it("Zero-auth without billing -> rejected, or accepted if the connector does not need it", () => {
      cy.pmPaymentTest(
        zeroAuthMissingField(pmPayment.PmPaymentZeroAuthNoBilling),
        modularPmGlobalState
      );
    });

    it("Zero-auth with an invalid currency -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthInvalidCurrency,
        modularPmGlobalState
      );
    });

    it("Zero-auth with a non-numeric amount -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthAmountString,
        modularPmGlobalState
      );
    });

    it("Zero-auth with all required fields succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, modularPmGlobalState);
    });

    // Last: this request reaches the vault, and a second payment on the same
    // card returns a known 500, so nothing may follow it on this card.
    it("Zero-auth without browser_info -> rejected, or accepted if the connector does not need it", () => {
      cy.pmPaymentTest(
        zeroAuthMissingField(pmPayment.PmPaymentZeroAuthNoBrowserInfo),
        modularPmGlobalState
      );
    });

    // The same zero-auth CIT on a Visa card (4000000000000085) returned 500.
    it("Zero-auth with all required fields on a Visa card succeeds", () => {
      cy.pmCreateTest(pmCreate.PmCreateMandateSource, modularPmGlobalState);
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, modularPmGlobalState);
    });
  });

  context("Zero-auth with a raw card, then a MIT with the NTID", () => {
    // Tells apart a problem with zero-auth in general from the saved-card
    // zero-auth above, whose pm-id MIT fails at the connector.
    it("Zero-auth CIT with a raw card returns an NTID and no mandate", () => {
      cy.pmPaymentTest(
        withConnectorCard(
          pmPayment.PmPaymentRawCardZeroAuth,
          modularPmGlobalState
        ),
        modularPmGlobalState
      );
    });

    it("MIT with the NTID and the card details", () => {
      cy.pmPaymentTest(
        {
          ...pmPayment.PmPaymentMitNtidAfterZeroAuth,
          Configs: {
            ...pmPayment.PmPaymentMitNtidAfterZeroAuth.Configs,
            NTID_CARD: connectorCard(modularPmGlobalState),
          },
        },
        modularPmGlobalState
      );
    });
  });

  context("Zero-auth with the setup_mandate payment type", () => {
    it("Create a customer and a saved card", () => {
      createCustomerAndCard("s2s_zeroauth_type");
    });

    it("Zero-auth CIT with payment_type setup_mandate succeeds", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthSetupMandateType,
        modularPmGlobalState
      );
    });
  });

  // The session token is the payment token: the card is saved by the session
  // confirm, and the zero-auth CIT is what promotes it.
  context("Zero-auth with a payment method session token", () => {
    it("Create a customer and a session, confirm it with consent", () => {
      cy.customerCreateCall(modularPmGlobalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_zeroauth_tok_${Date.now()}`,
      });
      cy.pmSessionCreateTest(
        pmSession.PmSessionPersistent,
        modularPmGlobalState
      );
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmPayThenVaultWithAcceptance,
        modularPmGlobalState
      );
      // The token stops resolving once the payment promotes the card.
      cy.getPMFromTokenCall(modularPmGlobalState);
    });

    it("Zero-auth CIT with the session token succeeds", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthCitWithToken,
        modularPmGlobalState
      );
    });

    it("The card is persistent after the zero-auth", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, modularPmGlobalState);
    });
  });
});
