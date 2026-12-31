import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails from "../../configs/Payment/Utils";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import { pmCreateAdditional, pmPayment } from "../../configs/Payment/ModularPm";

let globalState;

// The connector's own test cards (configs/Payment/<Connector>.js, card_pm)
const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - PM Create: additional payment method families", () => {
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

  context("Persistent storage - supported method families", () => {
    it("Bank Debit Ach Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBankDebitAchPersistent,
        globalState
      );
    });

    it("Bank Redirect Bancontact Card Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBankRedirectBancontactCardPersistent,
        globalState
      );
    });

    it("Proxy Card Persistent without an external vault on the profile is rejected", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardPersistent,
        globalState
      );
    });

    it("Wallet Paypal Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateWalletPaypalPersistent,
        globalState
      );
    });
  });

  context("Volatile storage - only some families allow it", () => {
    it("Bank Debit Ach Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBankDebitAchVolatile,
        globalState
      );
    });

    it("Bank Redirect Bancontact Card Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBankRedirectBancontactCardVolatile,
        globalState
      );
    });

    it("Proxy Card Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardVolatile,
        globalState
      );
    });

    it("Wallet Paypal Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateWalletPaypalVolatile,
        globalState
      );
    });
  });

  context("Unsupported payment_method_data variants", () => {
    it("Unsupported Bank Transfer Ach Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedBankTransferAchPersistent,
        globalState
      );
    });

    it("Unsupported Bank Transfer Ach Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedBankTransferAchVolatile,
        globalState
      );
    });

    it("Unsupported Upi Collect Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedUpiCollectPersistent,
        globalState
      );
    });

    it("Unsupported Upi Collect Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedUpiCollectVolatile,
        globalState
      );
    });

    it("Unsupported Crypto Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedCryptoPersistent,
        globalState
      );
    });

    it("Unsupported Crypto Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedCryptoVolatile,
        globalState
      );
    });

    it("Unsupported Voucher Boleto Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedVoucherBoletoPersistent,
        globalState
      );
    });

    it("Unsupported Voucher Boleto Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedVoucherBoletoVolatile,
        globalState
      );
    });

    it("Unsupported Card Redirect Knet Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedCardRedirectKnetPersistent,
        globalState
      );
    });

    it("Unsupported Card Redirect Knet Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedCardRedirectKnetVolatile,
        globalState
      );
    });

    it("Unsupported Gift Card Givex Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedGiftCardGivexPersistent,
        globalState
      );
    });

    it("Unsupported Gift Card Givex Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedGiftCardGivexVolatile,
        globalState
      );
    });

    it("Unsupported Pay Later Klarna Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedPayLaterKlarnaPersistent,
        globalState
      );
    });

    it("Unsupported Pay Later Klarna Volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnsupportedPayLaterKlarnaVolatile,
        globalState
      );
    });

    it("Bank Redirect Ideal Persistent", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBankRedirectIdealPersistent,
        globalState
      );
    });
  });

  context("Wallets without merchant configuration", () => {
    it("Unconfigured Google Pay", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnconfiguredGooglePay,
        globalState
      );
    });

    it("Unconfigured Apple Pay", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateUnconfiguredApplePay,
        globalState
      );
    });
  });

  context("ACH bank debit - field validations", () => {
    it("Missing account number", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchAccountNumberMissing,
        globalState
      );
    });

    it("Missing routing number", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchRoutingNumberMissing,
        globalState
      );
    });

    it("Numeric account number", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchAccountNumberNumeric,
        globalState
      );
    });

    it("Empty ach details", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchEmptyDetails, globalState);
    });

    it("Empty bank_debit object", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchEmptyBankDebit,
        globalState
      );
    });

    it("Invalid bank_type", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchInvalidBankType,
        globalState
      );
    });

    it("SEPA details are not supported", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchSepaData, globalState);
    });

    it("BACS details are not supported", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchBacsData, globalState);
    });

    it("ACH details under the card payment_method_type", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchAsCardType, globalState);
    });

    it("ACH with account holder name and checking bank_type is accepted", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchCheckingWithHolder,
        globalState
      );
    });
  });

  context("Bancontact, PayPal and proxy card - validations", () => {
    it("Bancontact with card fields", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBancontactWithCardFields,
        globalState
      );
    });

    it("Bancontact with null details", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBancontactNullData,
        globalState
      );
    });

    it("Bancontact under the wallet payment_method_type", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBancontactAsWalletType,
        globalState
      );
    });

    it("Bancontact subtype with iDEAL details", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBancontactIdealData,
        globalState
      );
    });

    it("PayPal details as a string", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreatePaypalDataString, globalState);
    });

    it("PayPal with an empty wallet object", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreatePaypalEmptyWallet,
        globalState
      );
    });

    it("PayPal with an unknown wallet", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreatePaypalUnknownWallet,
        globalState
      );
    });

    it("PayPal without storage_type", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreatePaypalStorageTypeMissing,
        globalState
      );
    });

    it("PayPal under the card payment_method_type", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreatePaypalAsCardType, globalState);
    });

    it("Proxy card without card_number", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardNumberMissing,
        globalState
      );
    });

    it("Proxy card without card_exp_month", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardExpiryMonthMissing,
        globalState
      );
    });

    it("Proxy card without card_exp_year", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardExpiryYearMissing,
        globalState
      );
    });

    it("Proxy card with empty details", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardEmptyDetails,
        globalState
      );
    });

    it("Proxy card debit volatile", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardDebitVolatile,
        globalState
      );
    });

    it("Proxy card persistent without card_number", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardPersistentNumberMissing,
        globalState
      );
    });
  });

  context("Duplicate creates", () => {
    it("ACH first create", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchFirst, globalState);
    });

    it("ACH again for the same customer resolves to the same payment method", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchSameCustomerAgain,
        globalState
      );
    });

    it("ACH with a different account number creates a new payment method", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchDifferentAccount,
        globalState
      );
    });

    it("PayPal first create", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreatePaypalFirst, globalState);
    });

    it("PayPal again for the same customer resolves to the same payment method", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreatePaypalSameCustomerAgain,
        globalState
      );
    });

    it("Bancontact first create", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateBancontactFirst, globalState);
    });

    it("Bancontact again for the same customer resolves to the same payment method", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBancontactSameCustomerAgain,
        globalState
      );
    });

    it("Non-card payment methods carry no fingerprint", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchNoFingerprint, globalState);
    });
  });

  context("Duplicate creates - another customer", () => {
    // The second customer replaces `customerId` in the shared global state;
    // restore the spec's customer afterwards so later specs use the original.
    let originalCustomerId;

    before(() => {
      originalCustomerId = globalState.get("customerId");
    });

    after(() => {
      globalState.set("customerId", originalCustomerId);
      cy.task("setGlobalState", globalState.data);
    });

    it("Same ACH details for another customer create a new payment method", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `non_card_other_${Date.now()}`,
      });
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchOtherCustomer, globalState);
    });
  });

  context("Auth and customer", () => {
    it("ACH without an api key", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchNoApiKey, globalState);
    });

    it("ACH with an unknown profile id", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchInvalidProfileId,
        globalState
      );
    });

    it("ACH for an unknown customer", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchUnknownCustomer,
        globalState
      );
    });

    it("PayPal for an unknown customer", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreatePaypalUnknownCustomer,
        globalState
      );
    });
  });

  context("End to end - paying with a saved non-card payment method", () => {
    it("Ach: save the payment method -> pay with it -> the connector fails it", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchForPayment, globalState);
      cy.pmPaymentTest(pmCard("PmServicePaymentWithAchToken"), globalState);
    });

    it("Bancontact: save the payment method -> pay with it -> no eligible connector", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBancontactForPayment,
        globalState
      );
      cy.pmPaymentTest(
        pmCard("PmServicePaymentWithBancontactToken"),
        globalState
      );
    });

    it("Paypal: save the payment method -> pay with it -> payment_method_data is required", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreatePaypalForPayment, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentConfirmWithPaypalToken, globalState);
    });
  });
});
