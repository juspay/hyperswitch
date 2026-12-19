import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawCustomerCreateCall,
  rawPmCreateCall,
  rawPmSessionCreateCall,
  rawPmSessionConfirmCall,
  rawPaymentIntentCreateCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

// The lettered CN-/EX-/CVC-/HN-/SC-/PV- field-validation cases from the
// Supergroup_Modular_PM collection's "05 - Request & card data validations"
// folders (b-g) that aren't already covered by 0003-PMCreateValidations.cy.js.
// Table-driven: each row is one card_number/expiry/CVC/holder-name variant
// at PM-create time, with the expected outcome (200 or 400) pinned down by
// the collection's own case name.
describe("Modular Payment Method Service - Card field validation matrix", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
        specShouldSkip = true;
        return;
      }

      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_validation_${Date.now()}`,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(200);
        globalState.set("customerId", response.body.id);
      });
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

  const baseCard = (overrides) => ({
    payment_method_type: "card",
    payment_method_subtype: "credit",
    storage_type: "persistent",
    payment_method_data: {
      card: {
        card_number: "4242424242424242",
        card_exp_month: "01",
        card_exp_year: "30",
        card_holder_name: "Joseph Doe",
        card_cvc: "100",
        ...overrides.card,
      },
    },
    ...overrides.top,
  });

  const expectStatus = (response, expectedStatus, label) => {
    expect(response.status, `${label} status`).to.equal(expectedStatus);
    if (expectedStatus !== 200) {
      expect(response.body.error, `${label} error body`).to.be.an("object");
    }
  };

  context("Card number", () => {
    const CARD_NUMBER_CASES = [
      ["CN-01 7 digits (below min 8)", "4111111", 400],
      ["CN-02 20 digits (above max 19)", "41111111111111111111", 400],
      ["CN-03 letters", "4111abcd11111111", 400],
      ["CN-04 hyphens", "4111-1111-1111-1111", 400],
      ["CN-05 empty", "", 400],
      ["CN-07 spaces (stripped)", "4242 4242 4242 4242", 200],
      ["CN-08 19-digit max length, Luhn valid", "4000000000000000006", 200],
      ["CN-10 8-digit Luhn-valid (min length)", "41111113", 200],
      ["CN-11 all zeros (passes Luhn)", "0000000000000000", 200],
    ];

    CARD_NUMBER_CASES.forEach(([label, card_number, expectedStatus]) => {
      it(label, () => {
        rawPmCreateCall(
          globalState,
          baseCard({ card: { card_number } }),
          globalState.get("customerId")
        ).then((response) => expectStatus(response, expectedStatus, label));
      });
    });

    it("CN-09 Amex 15-digit card with 4-digit CVC -> 200", () => {
      rawPmCreateCall(
        globalState,
        baseCard({
          card: { card_number: "378282246310005", card_cvc: "1234" },
        }),
        globalState.get("customerId")
      ).then((response) => expectStatus(response, 200, "CN-09"));
    });

    it("CN-06 card_number sent as a JSON number -> 400", () => {
      const apiKey = globalState.get("apiKey");
      const profileId = globalState.get("profileId");
      cy.request({
        method: "POST",
        url: `${globalState.get("pmServiceUrl")}/v1/payment-methods`,
        headers: {
          "Content-Type": "application/json",
          "X-Profile-Id": profileId,
          Authorization: `api-key=${apiKey}`,
        },
        body: JSON.stringify(baseCard({ card: {} })).replace(
          '"4242424242424242"',
          "4242424242424242"
        ),
        failOnStatusCode: false,
      }).then((response) => expectStatus(response, 400, "CN-06"));
    });
  });

  context("Expiry month / year", () => {
    const EXPIRY_CASES = [
      ["EX-01 month 00", { card_exp_month: "00" }, 400],
      ["EX-02 month 0", { card_exp_month: "0" }, 400],
      ["EX-03 month -1", { card_exp_month: "-1" }, 400],
      ["EX-04 month letters (ab)", { card_exp_month: "ab" }, 400],
      ["EX-05 empty month", { card_exp_month: "" }, 400],
      ["EX-06 single-digit month 1 -> 200", { card_exp_month: "1" }, 200],
      ["EX-07 empty year", { card_exp_year: "" }, 400],
      ["EX-08 3-digit year 203", { card_exp_year: "203" }, 400],
      ["EX-09 1-digit year 9", { card_exp_year: "9" }, 400],
      ["EX-10 last year, 4-digit", { card_exp_year: "2024" }, 400],
      ["EX-13 4-digit year 2030 -> 200", { card_exp_year: "2030" }, 200],
      ["EX-14 far-future year 2099 -> 200", { card_exp_year: "2099" }, 200],
    ];

    EXPIRY_CASES.forEach(([label, card, expectedStatus]) => {
      it(label, () => {
        rawPmCreateCall(
          globalState,
          baseCard({ card }),
          globalState.get("customerId")
        ).then((response) => expectStatus(response, expectedStatus, label));
      });
    });
  });

  context("CVC (PM create)", () => {
    const CVC_CASES = [
      ["CVC-01 2-digit CVC -> 400", "12", 400],
      ["CVC-02 5-digit CVC -> 400", "12345", 400],
      ["CVC-03 letters in CVC (abc) -> 400", "abc", 400],
      ["CVC-04 empty CVC string -> 400", "", 400],
    ];

    CVC_CASES.forEach(([label, card_cvc, expectedStatus]) => {
      it(label, () => {
        rawPmCreateCall(
          globalState,
          baseCard({ card: { card_cvc } }),
          globalState.get("customerId")
        ).then((response) => expectStatus(response, expectedStatus, label));
      });
    });

    it("CVC-05 4-digit CVC on a Visa card", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ card: { card_cvc: "1234" } }),
        globalState.get("customerId")
      ).then((response) => {
        // Not pinned to a single expectation by the collection itself
        // (whether a 4-digit CVC on a non-Amex card is a hard 400 or
        // accepted and simply unused is implementation-defined) - assert a
        // clean response either way, never a 5xx.
        expect(response.status, "CVC-05 status").to.be.oneOf([200, 400]);
      });
    });
  });

  context("Holder name, nick name, network", () => {
    it("HN-01 Holder name with accents (José Ñúñez) -> 200, returned unchanged", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ card: { card_holder_name: "José Ñúñez" } }),
        globalState.get("customerId")
      ).then((response) => {
        expectStatus(response, 200, "HN-01");
        expect(
          response.body.payment_method_data.card.card_holder_name,
          "card_holder_name"
        ).to.equal("José Ñúñez");
      });
    });

    it("HN-02 Holder name 300 characters", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ card: { card_holder_name: "A".repeat(300) } }),
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "HN-02 status").to.be.oneOf([200, 400]);
      });
    });

    it("HN-03 Holder name only spaces", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ card: { card_holder_name: "   " } }),
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "HN-03 status").to.be.oneOf([200, 400]);
      });
    });

    it("HN-04 Holder name with digits / symbols (J0seph #1)", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ card: { card_holder_name: "J0seph #1" } }),
        globalState.get("customerId")
      ).then((response) => expectStatus(response, 200, "HN-04"));
    });

    it("HN-05 Nick name 300 characters", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ top: { nick_name: "N".repeat(300) }, card: {} }),
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "HN-05 status").to.be.oneOf([200, 400]);
      });
    });

    it("HN-06 card_network AmericanExpress sent for a Visa number", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ card: { card_network: "AmericanExpress" } }),
        globalState.get("customerId")
      ).then((response) => {
        // A declared network that doesn't match the actual card BIN - either
        // rejected outright or silently re-derived from the BIN; both are
        // clean (non-5xx) outcomes.
        expect(response.status, "HN-06 status").to.be.oneOf([200, 400]);
      });
    });

    it("HN-07 Debit subtype for a credit card number", () => {
      rawPmCreateCall(
        globalState,
        baseCard({ top: { payment_method_subtype: "debit" }, card: {} }),
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "HN-07 status").to.be.oneOf([200, 400]);
      });
    });
  });

  context("Session confirm card validations", () => {
    beforeEach(() => {
      rawPmSessionCreateCall(
        globalState,
        fixtures.pmsCreateMinimal,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "session create status").to.equal(200);
        globalState.set("paymentMethodSessionId", response.body.id);
        globalState.set("publishableKey", globalState.get("publishableKey"));
        globalState.set("clientSecret", response.body.client_secret);
      });
    });

    const SESSION_CONFIRM_CASES = [
      [
        "SC-01 Luhn-invalid card in session confirm -> 400",
        { card_number: "4111111111111112" },
        400,
      ],
      [
        "SC-02 Month 13 in session confirm -> 400",
        { card_exp_month: "13" },
        400,
      ],
      [
        "SC-03 Letters in card number in session confirm -> 400",
        { card_number: "4111abcd11111111" },
        400,
      ],
      ["SC-04 2-digit CVC in session confirm", { card_cvc: "12" }, 400],
    ];

    SESSION_CONFIRM_CASES.forEach(([label, cardOverride, expectedStatus]) => {
      it(label, () => {
        rawPmSessionConfirmCall(globalState, {
          payment_method_type: "card",
          payment_method_subtype: "credit",
          payment_method_data: {
            card: {
              card_number: "4242424242424242",
              card_exp_month: "01",
              card_exp_year: "30",
              card_holder_name: "Joseph Doe",
              card_cvc: "100",
              ...cardOverride,
            },
          },
        }).then((response) => expectStatus(response, expectedStatus, label));
      });
    });
  });

  context("Raw payment request card validations (v1, confirm: true)", () => {
    const basePaymentBody = (cardOverride) => ({
      ...fixtures.modularPmServicePaymentsCall,
      confirm: true,
      capture_method: "automatic",
      payment_method: "card",
      payment_method_data: {
        card: {
          card_number: "4242424242424242",
          card_exp_month: "01",
          card_exp_year: "30",
          card_holder_name: "Joseph Doe",
          card_cvc: "100",
          ...cardOverride,
        },
      },
    });

    const PV_CASES = [
      ["PV-01 2-digit CVC -> 400", { card_cvc: "12" }, 400],
      ["PV-02 5-digit CVC -> 400", { card_cvc: "12345" }, 400],
      ["PV-03 letters in CVC -> 400", { card_cvc: "abc" }, 400],
      ["PV-04 month 13 -> 400", { card_exp_month: "13" }, 400],
      ["PV-05 month letters -> 400", { card_exp_month: "ab" }, 400],
      ["PV-06 3-digit year -> 400", { card_exp_year: "203" }, 400],
      ["PV-08 Luhn fail -> 400", { card_number: "4111111111111112" }, 400],
      [
        "PV-09 letters in number -> 400",
        { card_number: "4111abcd11111111" },
        400,
      ],
    ];

    PV_CASES.forEach(([label, cardOverride, expectedStatus]) => {
      it(label, () => {
        rawPaymentIntentCreateCall(
          globalState,
          basePaymentBody(cardOverride)
        ).then((response) => expectStatus(response, expectedStatus, label));
      });
    });

    it("PV-10 Raw card without card_cvc", () => {
      const body = basePaymentBody({});
      delete body.payment_method_data.card.card_cvc;
      rawPaymentIntentCreateCall(globalState, body).then((response) => {
        expect(response.status, "PV-10 status").to.be.oneOf([200, 400]);
      });
    });

    it("PV-11 Raw card, current month expiry -> succeeds", () => {
      const now = new Date();
      rawPaymentIntentCreateCall(
        globalState,
        basePaymentBody({
          card_exp_month: String(now.getMonth() + 1).padStart(2, "0"),
          card_exp_year: String(now.getFullYear()),
        })
      ).then((response) => expectStatus(response, 200, "PV-11"));
    });
  });
});
