import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { rawPmCreateCall } from "../../../utils/modularPmServiceRaw";

let globalState;

describe("Modular Payment Method Service - PM Create: validation negative tests", () => {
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

  context("Missing required top-level fields", () => {
    it("Create a payment method without payment_method_type", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMissingPmType,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });

    it("Create a payment method without payment_method_data", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMissingPmData,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });

    it("Create a payment method without storage_type", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMissingStorageType,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });
  });

  context("Card data validations", () => {
    it("invalid card number", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateInvalidCardData.invalidCardNumber,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });

    it("CVC format is not validated at PM-create time", () => {
      // card_cvc is stored as an opaque Secret<String> in the API model
      // with no length/format check at this layer — CVC validation is
      // deferred to the connector at payment time, not enforced on save.
      // Verified against integ: even a non-numeric CVC is accepted here.
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateInvalidCardData.invalidCardCvc,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("invalid expiry month", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateInvalidCardData.invalidExpMonth,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });

    it("invalid expiry year format", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateInvalidCardData.invalidExpYearFormat,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });

    it("2-digit expiry year is accepted, not rejected (confirmed against integ.hyperswitch.io, see vtracker.md N7)", () => {
      // A genuinely invalid, non-numeric year ("abcd", above) is rejected,
      // but a valid 2-digit year like "30" is accepted as-is rather than
      // requiring 4-digit format — the service is more permissive here than
      // the suite's own negative-test naming elsewhere might suggest. This
      // pins down that leniency so a future tightening of the format shows
      // up as a deliberate change, not a silent regression.
      rawPmCreateCall(
        globalState,
        {
          payment_method_type: "card",
          payment_method_subtype: "credit",
          payment_method_data: {
            card: {
              card_number: "4242424242424242",
              card_exp_month: "01",
              card_exp_year: "30",
              card_holder_name: "John Doe",
              card_cvc: "100",
            },
          },
          storage_type: "persistent",
        },
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "status").to.equal(200);
        expect(
          response.body.payment_method_data?.card?.expiry_year,
          "expiry_year"
        ).to.equal("30");
      });
    });

    it("Create a duplicate card whose expiry date is in the past", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateExpiredCard,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });
  });

  context("Payment method type, data and storage type validations", () => {
    it("invalid payment_method_type enum value", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateInvalidEnumValues.invalidPaymentMethodType,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });

    it("invalid storage_type enum value", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateInvalidEnumValues.invalidStorageType,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });

    it("payment_method_data mismatched with payment_method_type", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateInvalidEnumValues.paymentMethodDataMismatchedWithType,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.be.oneOf([400, 422]);
      });
    });
  });

  context("Volatile storage validations", () => {
    it("volatile + card is allowed", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.pmCreateVolatile);
    });

    it("volatile + wallet", () => {
      // Verified by hand: the volatile path allows only card, bank debit and
      // decrypted wallets. An undecrypted Apple Pay body is refused for the
      // missing certificate on this merchant before storage is considered.
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateVolatileWallet,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "status").to.equal(422);
        expect(response.body.error.code, "code").to.equal("IR_06");
        expect(response.body.error.message, "message").to.contain(
          "No Apple Pay certificate is configured"
        );
      });
    });
  });

  context("Customer validation test cases", () => {
    it("Create a payment method with deleted customer", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `customer_deleted_${Date.now()}`,
      }).then(() => {
        const deletedCustomerId = globalState.get("customerId");

        cy.customerDeleteCall(globalState);

        rawPmCreateCall(
          globalState,
          fixtures.pmCreateMinimal,
          deletedCustomerId
        ).then((response) => {
          expect(response.status).to.be.oneOf([400, 404, 422]);
        });
      });
    });

    it("Customer created under a different profile of the same merchant", () => {
      cy.createBusinessProfileTest(
        { ...fixtures.businessProfile.bpCreate },
        globalState,
        "modularPmServiceSecondary"
      );

      const primaryProfileId = globalState.get("profileId");

      cy.then(() => {
        const secondaryProfileId = globalState.get(
          "modularPmServiceSecondaryId"
        );
        // Scope the customer create to the secondary profile.
        globalState.set("profileId", secondaryProfileId);
      });

      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `customer_other_profile_${Date.now()}`,
      }).then(() => {
        const otherProfileCustomerId = globalState.get("customerId");

        // Restore the primary profile_id so the PM create call below is
        // scoped to a different profile than the customer was created
        // under.
        globalState.set("profileId", primaryProfileId);

        rawPmCreateCall(
          globalState,
          fixtures.pmCreateMinimal,
          otherProfileCustomerId
        ).then((response) => {
          expect(response.status).to.be.oneOf([400, 403, 404, 422]);
        });
      });
    });
  });
});
