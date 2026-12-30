import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import * as fixtures from "../../../fixtures/imports";
import getConnectorDetails from "../../configs/Payment/Utils";
import { pmCreate, pmCustomer } from "../../configs/Payment/ModularPm";

let globalState;

// The connector's own test cards (configs/Payment/<Connector>.js, card_pm)
const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - PM Create: validation negative tests", () => {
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

  context("Missing required top-level fields", () => {
    it("Create a payment method without payment_method_type", () => {
      cy.pmCreateTest(pmCreate.PmCreateMissingPaymentMethodType, globalState);
    });

    it("Create a payment method without payment_method_data", () => {
      cy.pmCreateTest(pmCreate.PmCreateMissingPaymentMethodData, globalState);
    });

    it("Create a payment method without storage_type", () => {
      cy.pmCreateTest(pmCreate.PmCreateMissingStorageType, globalState);
    });
  });

  context("Card data validations", () => {
    it("invalid card number", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidCardNumber, globalState);
    });

    it("invalid CVC format is rejected at PM-create time", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidCvc, globalState);
    });

    it("invalid expiry month", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidExpiryMonth, globalState);
    });

    it("invalid expiry year format", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidExpiryYearFormat, globalState);
    });

    it("2-digit expiry year is accepted, not rejected -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardTwoDigitExpiryYear"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardTwoDigitExpiryYear"),
        globalState
      );
    });

    it("card whose expiry date is in the past", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiredCard, globalState);
    });
  });

  context("Payment method type, data and storage type validations", () => {
    it("invalid payment_method_type enum value", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidPaymentMethodType, globalState);
    });

    it("invalid storage_type enum value", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidStorageType, globalState);
    });

    it("payment_method_data mismatched with payment_method_type", () => {
      cy.pmCreateTest(pmCreate.PmCreatePaymentMethodDataMismatch, globalState);
    });
  });

  context("Volatile storage validations", () => {
    it("volatile + card is allowed", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileCardAllowed, globalState);
    });

    it("volatile + wallet is rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileWallet, globalState);
    });
  });

  context("Card number validations", () => {
    it("card_number null", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardNumberNull, globalState);
    });

    it("card_number is a number, not a string", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardNumberNumeric, globalState);
    });

    it("card_number missing", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardNumberMissing, globalState);
    });

    it("card_number with letters", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardNumberLetters, globalState);
    });

    it("card_number with dashes", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardNumberDashes, globalState);
    });

    it("card_number too short", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardNumberTooShort, globalState);
    });

    it("card_number too long", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardNumberTooLong, globalState);
    });
  });

  context("Expiry validations", () => {
    it("card_exp_month missing", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryMonthMissing, globalState);
    });

    it("card_exp_month 00", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryMonthZero, globalState);
    });

    it("card_exp_month with letters", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryMonthLetters, globalState);
    });

    it("card_exp_month is a number, not a string", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryMonthNumeric, globalState);
    });

    it("card_exp_year missing", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryYearMissing, globalState);
    });

    it("card_exp_year with 3 digits", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryYearThreeDigits, globalState);
    });

    it("card_exp_year with letters", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryYearLetters, globalState);
    });

    it("card_exp_year far in the past", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiryYearFarPast, globalState);
    });
  });

  context("Request shape and type validations", () => {
    it("empty card object", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardEmptyObject, globalState);
    });

    it("card as a string", () => {
      cy.pmCreateTest(pmCreate.PmCreateCardAsString, globalState);
    });

    it("payment_method_data null", () => {
      cy.pmCreateTest(pmCreate.PmCreatePaymentMethodDataNull, globalState);
    });

    it("payment_method_data empty object", () => {
      cy.pmCreateTest(
        pmCreate.PmCreatePaymentMethodDataEmptyObject,
        globalState
      );
    });

    it("payment_method_type null", () => {
      cy.pmCreateTest(pmCreate.PmCreatePaymentMethodTypeNull, globalState);
    });

    it("storage_type null", () => {
      cy.pmCreateTest(pmCreate.PmCreateStorageTypeNull, globalState);
    });

    it("invalid payment_method_subtype", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidSubtype, globalState);
    });

    it("empty request body", () => {
      cy.pmCreateTest(pmCreate.PmCreateEmptyBody, globalState);
    });

    it("malformed JSON body", () => {
      cy.pmCreateTest(pmCreate.PmCreateMalformedJson, globalState);
    });

    it("card_holder_name is a number", () => {
      cy.pmCreateTest(pmCreate.PmCreateHolderNumeric, globalState);
    });

    it("nick_name is a number", () => {
      cy.pmCreateTest(pmCreate.PmCreateNickNameNumeric, globalState);
    });
  });

  context("Billing validations", () => {
    it("billing as a string", () => {
      cy.pmCreateTest(pmCreate.PmCreateBillingAsString, globalState);
    });

    it("billing with an invalid country", () => {
      cy.pmCreateTest(pmCreate.PmCreateBillingInvalidCountry, globalState);
    });

    it("billing with an invalid email", () => {
      cy.pmCreateTest(pmCreate.PmCreateBillingInvalidEmail, globalState);
    });
  });

  context("Customer id validations", () => {
    it("unknown customer_id", () => {
      cy.pmCreateTest(pmCreate.PmCreateUnknownCustomer, globalState);
    });

    it("empty customer_id", () => {
      cy.pmCreateTest(pmCreate.PmCreateEmptyCustomerId, globalState);
    });

    it("customer_id is a number", () => {
      cy.pmCreateTest(pmCreate.PmCreateNumericCustomerId, globalState);
    });
  });

  context("Authentication and header validations", () => {
    it("missing api-key", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoApiKey, globalState);
    });

    it("invalid api-key", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidApiKey, globalState);
    });

    it("missing profile id", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoProfileId, globalState);
    });

    it("invalid profile id", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidProfileId, globalState);
    });

    it("publishable key instead of the api-key", () => {
      cy.pmCreateTest(pmCreate.PmCreatePublishableKeyAsAuth, globalState);
    });
  });

  context("Accepted variations", () => {
    it("payment_method_subtype omitted -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardSubtypeOmitted"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardSubtypeOmitted"),
        globalState
      );
    });

    it("payment_method_subtype debit -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardSubtypeDebit"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardSubtypeDebit"),
        globalState
      );
    });

    it("4-digit CVC -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardFourDigitCvc"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardFourDigitCvc"),
        globalState
      );
    });

    it("card_number with spaces -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardNumberWithSpaces"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardNumberWithSpaces"),
        globalState
      );
    });

    it("single-digit card_exp_month -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCard("PmServiceCardExpiryMonthSingleDigit"),
        globalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardExpiryMonthSingleDigit"),
        globalState
      );
    });

    it("Luhn-valid card with an unknown BIN is stored as private label", () => {
      cy.pmCreateTest(pmCreate.PmCreateUnknownBin, globalState);
    });
  });

  context("Customer validation test cases", () => {
    // The deleted customer replaces `customerId` in the shared global state;
    // restore the spec's customer afterwards so later specs do not inherit a
    // redacted customer (they would fail with 400 IR_11).
    let originalCustomerId;

    before(() => {
      originalCustomerId = globalState.get("customerId");
    });

    after(() => {
      globalState.set("customerId", originalCustomerId);
      cy.task("setGlobalState", globalState.data);
    });

    it("Create a payment method with deleted customer", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `customer_deleted_${Date.now()}`,
      });
      cy.pmCustomerDeleteTest(pmCustomer.PmCustomerDelete, globalState);
      cy.pmCreateTest(pmCreate.PmCreateDeletedCustomer, globalState);
    });
  });

  context("Customer created under another profile", () => {
    // Customers belong to the merchant: a card can be saved for a customer
    // created under a second profile. The customer replaces `customerId` in
    // the shared state, so the spec's customer is restored afterwards.
    let originalCustomerId;

    before(() => {
      originalCustomerId = globalState.get("customerId");
    });

    after(() => {
      globalState.set("customerId", originalCustomerId);
      cy.task("setGlobalState", globalState.data);
    });

    it("Create a second business profile and a customer under it", () => {
      cy.createBusinessProfileTest(
        { ...fixtures.businessProfile.bpCreate },
        globalState,
        "otherProfile"
      );
      cy.then(() => {
        globalState.set(
          "otherProfileReferenceId",
          `s2s_other_profile_${Date.now()}`
        );
      });
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerOtherProfile, globalState);
    });

    it("Create a payment method for that customer", () => {
      cy.pmCreateTest(pmCreate.PmCreateForOtherProfileCustomer, globalState);
    });
  });
});
