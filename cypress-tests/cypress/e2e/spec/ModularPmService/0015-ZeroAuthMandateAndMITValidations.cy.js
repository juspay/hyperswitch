import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmGet,
  pmPayment,
  pmSession,
  pmSessionConfirm,
} from "../../configs/ModularPmService/Commons";

let globalState;

// The "e. Zero-auth CIT -> non-zero MIT" folder from the
// Supergroup_Modular_PM collection (08.1-08.5), plus the MIT negative cases
// from folder "d" (WPG-C11/C12) not already covered by
// 0006-PMSessionConfirmAndMIT.cy.js / 0008-MandateListAndRevoke.cy.js: a
// zero-auth CIT (amount 0, setup_mandate) establishes a connector mandate
// without moving money, then a real, non-zero MIT reuses it.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Zero-auth CIT and MIT validations", () => {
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

  // A customer with a saved Mastercard, the card the zero-auth CIT is known
  // to work with.
  const createCustomerAndCard = (prefix) => {
    cy.customerCreateCall(globalState, {
      ...fixtures.customerCreate,
      merchant_reference_id: `${prefix}_${Date.now()}`,
    });
    cy.pmCreateTest(pmCreate.PmCreateMastercardPersistent, globalState);
  };

  context(
    "Zero-auth CIT establishes a mandate, then a non-zero MIT reuses it",
    () => {
      it("Create customer and a persistent card PM", () => {
        createCustomerAndCard("s2s_zeroauth");
      });

      it("Zero-auth CIT: amount 0, succeeds and establishes the mandate", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, globalState);
        cy.then(() => {
          globalState.set("zeroAuthPaymentId", globalState.get("paymentID"));
        });
      });

      it("Non-zero MIT (1000) after zero-auth, no CVC needed", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentMitByPmId1000, globalState);
        cy.then(() => {
          globalState.set("mitPaymentId", globalState.get("paymentID"));
        });
      });

      it("A second, differently-amounted MIT (2550) also succeeds", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentMitByPmId2550, globalState);
      });

      it("MIT with manual capture -> requires_capture, then captured", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentMitByPmIdManual, globalState);
        cy.captureCallTest(
          pmPayment.PmPaymentCapture1000.Request,
          pmPayment.PmPaymentCapture1000,
          globalState
        );
      });

      it("Refund the non-zero MIT (full)", () => {
        cy.then(() => {
          globalState.set("paymentID", globalState.get("mitPaymentId"));
        });
        cy.refundCallTest(
          pmPayment.PmPaymentRefund1000.Request,
          pmPayment.PmPaymentRefund1000,
          globalState
        );
      });

      it("Refund the zero-auth payment -> rejected", () => {
        cy.then(() => {
          globalState.set("paymentID", globalState.get("zeroAuthPaymentId"));
        });
        cy.refundCallTest(
          pmPayment.PmPaymentRefundZeroAuth.Request,
          pmPayment.PmPaymentRefundZeroAuth,
          globalState
        );
      });
    }
  );

  context("Zero-auth CIT validations", () => {
    it("Create customer and a persistent card PM for validations", () => {
      createCustomerAndCard("s2s_zeroauth_val");
    });

    it("Zero-auth with amount_to_capture set -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthAmountToCapture, globalState);
    });

    it("Zero-auth WITHOUT customer_acceptance -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthNoAcceptance, globalState);
    });

    // Known product bug (MODULAR_PM_SERVICE_ISSUES.md): returns 500 instead
    // of a 400, so this keeps failing until the service is fixed.
    it("Zero-auth WITHOUT setup_future_usage -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthNoSetupFutureUsage,
        globalState
      );
    });
  });

  context("MIT negative cases", () => {
    it("Create customer A with a card and establish a mandate", () => {
      createCustomerAndCard("s2s_mit_neg_a");
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, globalState);
    });

    it("MIT with ANOTHER customer's customer_id -> rejected", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_mit_neg_b_${Date.now()}`,
      });
      cy.pmPaymentTest(pmPayment.PmPaymentMitByPmIdOtherCustomer, globalState);
    });

    it("MIT WITHOUT customer_id -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitByPmIdNoCustomer, globalState);
    });
  });

  context("Zero-auth failures and success on a saved card", () => {
    it("Create a customer and a saved card", () => {
      createCustomerAndCard("s2s_zeroauth_cfg");
    });

    it("Zero-auth without billing -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthNoBilling, globalState);
    });

    it("Zero-auth with an invalid currency -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthInvalidCurrency, globalState);
    });

    it("Zero-auth with a non-numeric amount -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthAmountString, globalState);
    });

    it("Zero-auth with all required fields succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, globalState);
    });

    // Last: this request reaches the vault, and a second payment on the same
    // card returns a known 500, so nothing may follow it on this card.
    it("Zero-auth without browser_info -> rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthNoBrowserInfo, globalState);
    });

    // The same zero-auth CIT on a Visa card (4000000000000085) returned 500.
    it("Zero-auth with all required fields on a Visa card succeeds", () => {
      cy.pmCreateTest(pmCreate.PmCreateMandateSource, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCit, globalState);
    });
  });

  context("Zero-auth with a raw card, then a MIT with the NTID", () => {
    // Tells apart a problem with zero-auth in general from the saved-card
    // zero-auth above, whose pm-id MIT fails at the connector.
    it("Zero-auth CIT with a raw card returns an NTID and no mandate", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentRawCardZeroAuth, globalState);
    });

    it("MIT with the NTID and the card details", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitNtidAfterZeroAuth, globalState);
    });
  });

  context("Zero-auth with the setup_mandate payment type", () => {
    it("Create a customer and a saved card", () => {
      createCustomerAndCard("s2s_zeroauth_type");
    });

    it("Zero-auth CIT with payment_type setup_mandate succeeds", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentZeroAuthSetupMandateType,
        globalState
      );
    });
  });

  // The session token is the payment token: the card is saved by the session
  // confirm, and the zero-auth CIT is what promotes it.
  context("Zero-auth with a payment method session token", () => {
    it("Create a customer and a session, confirm it with consent", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_zeroauth_tok_${Date.now()}`,
      });
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmPayThenVaultWithAcceptance,
        globalState
      );
      // The token stops resolving once the payment promotes the card.
      cy.getPMFromTokenCall(globalState);
    });

    it("Zero-auth CIT with the session token succeeds", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentZeroAuthCitWithToken, globalState);
    });

    it("The card is persistent after the zero-auth", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });
  });
});
