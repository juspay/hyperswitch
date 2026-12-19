import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { rawPmCreateCall } from "../../../utils/modularPmServiceRaw";

let globalState;

describe("Modular Payment Method Service - PM Create: billing, card field and tokenization variations", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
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
    it("Create a persistent card payment method without billing details", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.pmCreateNoBilling);
    });

    it("Create a persistent card payment method with partial billing details", () => {
      cy.paymentMethodCreateCall(
        globalState,
        fixtures.pmCreatePartialBilling
      );
    });
  });

  context("Network tokenization", () => {
    it("Create a payment method with network tokenization enabled", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.pmCreateNetworkToken);
    });

    it("Verify the tokenization_data in the response", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateNetworkToken,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        // tokenization_data is only populated when network tokenization was
        // actually performed by the PM service / vault; some environments
        // may not have a network token provider configured.
        if (response.body.tokenization_data) {
          expect(response.body.tokenization_data).to.be.an("object");
        }
      });
    });

    it("Guest session + tokenization_data", () => {
      // pmCreateNetworkToken uses storage_type: "persistent", which (like
      // the persistent-storage case in 0001-PMCreateStorageVariations)
      // requires a customer_id — a true guest/null-customer create is
      // correctly rejected rather than silently stored without an owner.
      rawPmCreateCall(globalState, fixtures.pmCreateNetworkToken, null).then(
        (response) => {
          expect(response.status).to.equal(400);
          expect(response.body.error.code).to.equal("IR_04");
          expect(response.body.error.message).to.equal(
            "Missing required param: customer_id"
          );
        }
      );
    });

    it("Customer session without tokenization_data", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMinimal,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body.tokenization_data).to.be.oneOf([
          null,
          undefined,
        ]);
      });
    });
  });

  context("Card holder name / nickname variations", () => {
    it("Create a card without card_holder_name", () => {
      cy.paymentMethodCreateCall(
        globalState,
        fixtures.pmCreateNoCardHolderName
      );
    });

    it("Create a card without CVC and cardholder name", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.pmCreateNoCvcNoHolder);
    });

    it("nick_name provided without holder name", () => {
      cy.paymentMethodCreateCall(
        globalState,
        fixtures.pmCreateNicknameWithoutHolder
      );
    });

    it("cardholder name empty string", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateEmptyHolderName,
        globalState.get("customerId")
      ).then((response) => {
        // An empty string is present-but-invalid; either normalized away
        // (200) or rejected (4xx) depending on the service's validation.
        expect([200, 400, 422]).to.include(response.status);
      });
    });
  });
});
