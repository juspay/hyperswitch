import State from "../../../utils/State";
import { pmCreateAdditional } from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - PM Create: additional payment method families", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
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

    it("Proxy Card Persistent", () => {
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
});
