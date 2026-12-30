import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";
import {
  pmCustomer,
  pmDeposit,
  pmGet,
  pmSession,
} from "../../configs/Payment/ModularPm";

let globalState;

const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// The "S2. S2S - Billing (full / partial / none) x storage (volatile /
// persistent)" folder from the Supergroup_Modular_PM collection (08.1-08.5):
// 3 billing shapes crossed with the 2 storage outcomes, 6 deposits in all.
// Persistent vs. volatile is driven purely by whether consent
// (customer_acceptance + setup_future_usage) is present at intent-create
// AND at the PM-session confirm — billing completeness never affects it;
// these two axes are independent, which is exactly what this matrix proves.
//
// Same connector-agnostic convention as 0012/0013.
describe("Modular Payment Method Service - Billing x storage matrix", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      globalState.set(
        "billingPersistentReferenceId",
        `s2s_billing_p_${Date.now()}`
      );
      globalState.set(
        "billingVolatileReferenceId",
        `s2s_billing_v_${Date.now()}`
      );

      if (!isModularPmSpecEnabled(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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

  const BILLING_VARIANTS = ["Full", "Partial", "None"];
  const AMOUNTS = {
    PersistentFull: 1331,
    PersistentPartial: 1332,
    PersistentNone: 1333,
    VolatileFull: 1334,
    VolatilePartial: 1335,
    VolatileNone: 1336,
  };

  // Persistent: setup_future_usage at intent create + customer_acceptance at
  // both PM-session confirm and payment confirm.
  // Volatile: none of the above, regardless of the session's own storage_type.
  const runVariant = (storage, billing) => {
    const persistent = storage === "Persistent";
    const amount = AMOUNTS[`${storage}${billing}`];
    const confirmEntry = () =>
      pmCard(`PmServiceMatrixBilling${billing}${storage}`);

    it(`${storage} storage, ${billing} billing - create, tokenize, confirm, capture`, () => {
      cy.createPaymentIntentTest(
        fixtures.modularPmServicePaymentsCall,
        pmDeposit[`PmDepositIntentBilling${billing}${storage}`],
        "no_three_ds",
        "manual",
        globalState
      );

      cy.then(() => {
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit[`PmDepositAmount${amount}`].Request,
          globalState,
          {
            expectedStatus:
              pmDeposit[`PmDepositAmount${amount}`].Response.status,
          }
        );
      });

      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(confirmEntry(), globalState);
      // The session token stops resolving once the authorised payment
      // promotes the card, so remember the card's id now.
      cy.getPMFromTokenCall(globalState);

      cy.then(() => globalState.set("paymentAmount", amount));
      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          // The fixture captures automatically; the deposit must stay manual.
          capture_method: "manual",
          amount,
          payment_method_data: {
            card_token: {
              card_cvc:
                confirmEntry().Request.payment_method_data.card.card_cvc,
            },
          },
          ...(persistent
            ? {
                customer_acceptance: confirmEntry().Request.customer_acceptance,
              }
            : {}),
        },
        true
      );

      cy.captureCallTest(
        pmDeposit[`PmDepositCapture${amount}`].Request,
        pmDeposit[`PmDepositCapture${amount}`],
        globalState
      );
    });

    it(`${storage} storage, ${billing} billing - card is ${
      persistent ? "persistent and owned by the player" : "volatile"
    }`, () => {
      cy.pmGetTest(
        persistent ? pmGet.PmGetPersistentOwnedByCustomer : pmGet.PmGetVolatile,
        globalState
      );
    });
  };

  context("Persistent storage", () => {
    before(() => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerBillingPersistent,
        globalState
      );
    });

    BILLING_VARIANTS.forEach((billing) => runVariant("Persistent", billing));
  });

  context("Volatile storage", () => {
    before(() => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerBillingVolatile,
        globalState
      );
    });

    BILLING_VARIANTS.forEach((billing) => runVariant("Volatile", billing));
  });

  context("Billing failures", () => {
    it("Create a deposit intent with an invalid billing country -> rejected", () => {
      cy.createPaymentIntentTest(
        fixtures.modularPmServicePaymentsCall,
        pmDeposit.PmDepositIntentBillingInvalidCountry,
        "no_three_ds",
        "manual",
        globalState
      );
    });

    it("Confirm a deposit with an invalid billing country -> rejected", () => {
      cy.createPaymentIntentTest(
        fixtures.modularPmServicePaymentsCall,
        pmDeposit.PmDepositIntentBillingFullPersistent,
        "no_three_ds",
        "manual",
        globalState
      );
      cy.then(() => {
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit.PmDepositAmount1331.Request,
          globalState,
          { expectedStatus: 200 }
        );
      });
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServiceMatrixBillingFullPersistent"),
        globalState
      );
      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          capture_method: "manual",
          authentication_type: "no_three_ds",
          billing: { address: { country: "ZZ" } },
          amount: 1331,
          payment_method_data: {
            card_token: {
              card_cvc: pmCard("PmServiceMatrixBillingFullPersistent").Request
                .payment_method_data.card.card_cvc,
            },
          },
        },
        true,
        pmDeposit.PmDepositConfirmInvalidBillingCountry.Response
      );
    });
  });
});
