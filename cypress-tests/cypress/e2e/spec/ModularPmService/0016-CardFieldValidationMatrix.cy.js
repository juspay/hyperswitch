import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import {
  pmCardValidation,
  pmCustomer,
  pmSession,
} from "../../configs/ModularPmService/Commons";

let globalState;

// The lettered CN-/EX-/CVC-/HN-/SC-/PV- field-validation cases from the
// Supergroup_Modular_PM collection's "05 - Request & card data validations"
// folders (b-g) that aren't already covered by 0003-PMCreateValidations.cy.js.
// Table-driven: each row is a case label and the config entry holding the card
// with the one field changed and the expected outcome.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Card field validation matrix", () => {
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
      globalState.set(
        "cardValidationReferenceId",
        `s2s_validation_${Date.now()}`
      );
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

  // Each row creates a payment method from the entry and checks the outcome.
  const createCases = (rows) =>
    rows.forEach(([label, entry]) => {
      it(label, () => {
        cy.pmCreateTest(pmCardValidation[entry], globalState);
      });
    });

  context("Setup - customer", () => {
    it("Customer create call", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerCardValidation, globalState);
    });
  });

  context("Card number", () => {
    createCases([
      ["CN-01 7 digits (below min 8)", "CardNumberSevenDigits"],
      ["CN-02 20 digits (above max 19)", "CardNumberTwentyDigits"],
      ["CN-03 letters", "CardNumberLetters"],
      ["CN-04 hyphens", "CardNumberHyphens"],
      ["CN-05 empty", "CardNumberEmpty"],
      ["CN-07 spaces (stripped)", "CardNumberSpaces"],
      ["CN-08 19-digit max length, Luhn valid", "CardNumberNineteenDigits"],
      ["CN-10 8-digit Luhn-valid (min length)", "CardNumberEightDigits"],
      [
        "CN-12 sandbox 3DS test card that fails Luhn is accepted outside production",
        "CardNumberSandbox3ds",
      ],
      ["CN-11 all zeros (passes Luhn)", "CardNumberAllZeros"],
      [
        "CN-09 Amex 15-digit card with 4-digit CVC -> 200",
        "CardNumberAmexFourDigitCvc",
      ],
      [
        "CN-06 card_number sent as a JSON number -> 400",
        "CardNumberJsonNumber",
      ],
    ]);
  });

  context("Expiry month / year", () => {
    createCases([
      ["EX-01 month 00", "ExpiryMonthDoubleZero"],
      ["EX-02 month 0", "ExpiryMonthZero"],
      ["EX-03 month -1", "ExpiryMonthNegative"],
      ["EX-04 month letters (ab)", "ExpiryMonthLetters"],
      ["EX-05 empty month", "ExpiryMonthEmpty"],
      ["EX-06 single-digit month 1 -> 200", "ExpiryMonthSingleDigit"],
      ["EX-07 empty year", "ExpiryYearEmpty"],
      ["EX-08 3-digit year 203", "ExpiryYearThreeDigits"],
      ["EX-09 1-digit year 9", "ExpiryYearOneDigit"],
      ["EX-10 last year, 4-digit", "ExpiryYearLastYear"],
      ["EX-11 previous month -> 400 card expired", "ExpiryPreviousMonth"],
      ["EX-13 4-digit year 2030 -> 200", "ExpiryYearFourDigits"],
      ["EX-14 far-future year 2099 -> 200", "ExpiryYearFarFuture"],
    ]);
  });

  context("CVC (PM create)", () => {
    createCases([
      ["CVC-01 2-digit CVC -> 400", "CvcTwoDigits"],
      ["CVC-02 5-digit CVC -> 400", "CvcFiveDigits"],
      ["CVC-03 letters in CVC (abc) -> 400", "CvcLetters"],
      ["CVC-04 empty CVC string -> 400", "CvcEmpty"],
      ["CVC-05 4-digit CVC on a Visa card", "CvcFourDigitsOnVisa"],
    ]);
  });

  context("Holder name, nick name, network", () => {
    createCases([
      [
        "HN-01 Holder name with accents (José Ñúñez) -> 200, returned unchanged",
        "HolderNameAccents",
      ],
      ["HN-02 Holder name 300 characters", "HolderNameThreeHundredCharacters"],
      ["HN-03 Holder name only spaces", "HolderNameOnlySpaces"],
      [
        "HN-04 Holder name with digits / symbols (J0seph #1)",
        "HolderNameDigitsAndSymbols",
      ],
      ["HN-05 Nick name 300 characters", "NickNameThreeHundredCharacters"],
      [
        "HN-06 card_network AmericanExpress sent for a Visa number",
        "NetworkDoesNotMatchBin",
      ],
      [
        "HN-07 Debit subtype for a credit card number",
        "DebitSubtypeForCreditCard",
      ],
    ]);
  });

  context("Session confirm card validations", () => {
    beforeEach(() => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    });

    [
      [
        "SC-01 Luhn-invalid card in session confirm -> 400",
        "SessionConfirmLuhnFailure",
      ],
      [
        "SC-02 Month 13 in session confirm -> 400",
        "SessionConfirmMonthThirteen",
      ],
      [
        "SC-03 Letters in card number in session confirm -> 400",
        "SessionConfirmCardNumberLetters",
      ],
      ["SC-04 2-digit CVC in session confirm", "SessionConfirmCvcTwoDigits"],
    ].forEach(([label, entry]) => {
      it(label, () => {
        cy.pmSessionConfirmTest(pmCardValidation[entry], globalState);
      });
    });
  });

  context("Raw payment request card validations (v1, confirm: true)", () => {
    [
      ["PV-01 2-digit CVC -> 400", "PaymentCvcTwoDigits"],
      ["PV-02 5-digit CVC -> 400", "PaymentCvcFiveDigits"],
      ["PV-03 letters in CVC -> 400", "PaymentCvcLetters"],
      ["PV-04 month 13 -> 400", "PaymentMonthThirteen"],
      ["PV-05 month letters -> 400", "PaymentMonthLetters"],
      ["PV-06 3-digit year -> 400", "PaymentYearThreeDigits"],
      ["PV-07 previous month -> 400 card expired", "PaymentPreviousMonth"],
      ["PV-08 Luhn fail -> 400", "PaymentLuhnFailure"],
      ["PV-09 letters in number -> 400", "PaymentCardNumberLetters"],
      ["PV-10 Raw card without card_cvc", "PaymentWithoutCvc"],
      [
        "PV-11 Raw card, current month expiry -> succeeds",
        "PaymentExpiresThisMonth",
      ],
    ].forEach(([label, entry]) => {
      it(label, () => {
        cy.pmPaymentTest(pmCardValidation[entry], globalState);
      });
    });
  });
});
