import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";
import {
  pmCreate,
  pmPayment,
  pmGet,
  pmDelete,
  pmSavedList,
  pmTokenDetails,
} from "../../configs/Payment/ModularPm";

let globalState;

const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Volatile counterparts of the persistent-only variations in 0002 / 0003 /
// 0004, plus lifecycle behaviour specific to volatile PMs (cache-backed, no
// durable record). Expected responses live in
// configs/Payment/ModularPm.js. Known product gaps are pinned to the
// correct behaviour, so those tests fail until the service is fixed: volatile
// DELETE answers 404, and volatile create skips expiry validation.
describe("Modular Payment Method Service - Volatile storage variations", () => {
  let specShouldSkip = false;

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

  context("Billing variations", () => {
    it("Volatile card without billing details", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileNoBilling, globalState);
    });

    it("Volatile card with partial billing details", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatilePartialBilling, globalState);
    });
  });

  context("Card field variations", () => {
    it("Volatile minimal card (required fields only)", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileMinimal, globalState);
    });

    it("Volatile card without CVC and cardholder name", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileNoCvcNoHolderName, globalState);
    });

    it("Volatile nick_name without holder name", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateVolatileNickNameWithoutHolderName,
        globalState
      );
    });

    it("Volatile cardholder name as empty string", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileEmptyHolderName, globalState);
    });
  });

  context("Network tokenization", () => {
    it("Volatile card with network tokenization enabled", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateVolatileNetworkTokenization,
        globalState
      );
    });
  });

  context("Duplicate handling", () => {
    it("Same volatile card created twice for the same customer yields two payment methods", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileDuplicateFirst, globalState);
      cy.pmCreateTest(pmCreate.PmCreateVolatileDuplicateSecond, globalState);
    });

    it("Persistent card then the same card as volatile yields two payment methods", () => {
      cy.pmCreateTest(
        pmCreate.PmCreatePersistentForVolatileDuplicate,
        globalState
      );
      cy.pmCreateTest(
        pmCreate.PmCreateVolatileAfterPersistentSameCard,
        globalState
      );
    });
  });

  context("Lifecycle of a volatile PM", () => {
    it("Create a volatile PM to exercise", () => {
      cy.pmCreateTest(pmCard("PmServiceVolatileLifecycle"), globalState);
    });

    it("Retrieve the volatile PM by id", () => {
      cy.pmGetTest(pmGet.PmGetVolatile, globalState);
    });

    it("Volatile PM is not in the customer's saved payment methods", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListWithoutVolatile, globalState);
    });

    it("Pay with the volatile PM by pm_id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentVolatileByPmId, globalState);
    });

    it("Delete the volatile PM", () => {
      cy.pmDeleteTest(pmDelete.PmDeleteVolatileLifecycle, globalState);
    });

    it("Retrieve the volatile PM again after delete -> clean not-found", () => {
      cy.pmGetTest(pmGet.PmGetNotFound, globalState);
    });

    it("Delete the already-deleted volatile PM -> clean not-found", () => {
      cy.pmDeleteTest(pmDelete.PmDeleteVolatileAlreadyDeleted, globalState);
    });
  });

  context("Volatile PM with mandates and 3DS", () => {
    it("Create a volatile PM for mandate / 3DS attempts", () => {
      cy.pmCreateTest(pmCard("PmServiceVolatileMandate"), globalState);
    });

    it("CIT payment establishing a mandate against a volatile PM", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentVolatileCitMandate, globalState);
    });

    it("3DS payment against a volatile PM", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentVolatileThreeDs, globalState);
    });
  });

  context("Unknown / expired volatile token", () => {
    it("Token details for a token that does not exist -> clean not-found", () => {
      cy.pmTokenDetailsTest(
        pmTokenDetails.PmTokenDetailsUnknownToken,
        globalState
      );
    });
  });

  context("Volatile validations", () => {
    it("Volatile card with invalid card number", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileInvalidCardNumber, globalState);
    });

    it("Volatile card with invalid expiry month (known product bug - volatile skips expiry validation)", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileInvalidExpiryMonth, globalState);
    });

    it("Volatile card with expired date (same known product bug)", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileExpiredCard, globalState);
    });

    it("Volatile with payment_method_data mismatched with type", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileDataMismatch, globalState);
    });

    it("Volatile with a nonexistent customer_id", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileUnknownCustomer, globalState);
    });
  });

  context("Volatile variations paid end to end", () => {
    // Only Visa BIN 400005 cards come back with a network_transaction_link_id;
    // a Mastercard payment has none.
    [
      [
        "Mastercard",
        "PmCreateVolatileMastercard",
        { network_transaction_link_id: null },
      ],
      ["Amex with a four digit CVC", "PmCreateVolatileAmex", {}],
      ["Holder name and nick_name", "PmServiceVolatileHolderAndNickName", {}],
      ["Debit subtype", "PmServiceVolatileDebitSubtype", {}],
    ].forEach(([title, entry, retrieveBody]) => {
      it(`Volatile ${title} -> Pay with pm_id -> Retrieve Payment`, () => {
        const pm = entry.startsWith("PmService")
          ? pmCard(entry)
          : pmCreate[entry];
        cy.pmCreateTest(pm, globalState);
        cy.pmPayWithPmIdTest(
          fixtures.modularPmServicePaymentsCall,
          pm,
          globalState,
          undefined,
          retrieveBody
        );
      });
    });
  });

  context("Volatile PM paid more than once", () => {
    it("Create a volatile PM and pay with it", () => {
      cy.pmCreateTest(pmCard("PmServiceVolatileForSecondPayment"), globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentVolatileFirst, globalState);
    });

    it("Pay with the same volatile PM again", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentVolatileSecond, globalState);
    });
  });

  context("Volatile card saved without a CVC", () => {
    it("Create a volatile card without a CVC", () => {
      cy.pmCreateTest(pmCard("PmServiceVolatileNoCvcForPayment"), globalState);
    });

    it("Pay with it, sending the CVC at confirm", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentVolatileNoCvcWithConfirmCvc,
        globalState
      );
    });

    it("Pay with it, sending no CVC at confirm", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentVolatileNoCvcAtConfirm, globalState);
    });
  });

  context("Volatile create failures", () => {
    it("Volatile card without card_number", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileCardNumberMissing, globalState);
    });

    it("Volatile card with an unknown payment_method_subtype", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileInvalidSubtype, globalState);
    });

    it("Volatile card without an api key", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileNoApiKey, globalState);
    });

    it("Volatile card with an unknown profile id", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileInvalidProfileId, globalState);
    });

    it("Volatile card with a three digit expiry year (same known product bug)", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateVolatileExpiryYearThreeDigits,
        globalState
      );
    });
  });
});
