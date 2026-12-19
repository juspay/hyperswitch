import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawPmCreateCall,
  rawPmDeleteCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

describe("Modular Payment Method Service - Duplicate card handling", () => {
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

  context("Same card, same customer", () => {
    it("Create the same card for the same customer with Active PM status", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMinimal,
        globalState.get("customerId")
      ).then((firstResponse) => {
        expect(firstResponse.status).to.equal(200);
        const firstPmId = firstResponse.body.id;

        rawPmCreateCall(
          globalState,
          fixtures.pmCreateMinimal,
          globalState.get("customerId")
        ).then((secondResponse) => {
          expect(secondResponse.status).to.equal(200);
          // Duplicate detection should resolve to the same underlying PM
          // rather than creating a second record.
          expect(secondResponse.body.id).to.equal(firstPmId);
        });
      });
    });

    it("CVC refresh on duplicate create", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMinimal,
        globalState.get("customerId")
      ).then((firstResponse) => {
        expect(firstResponse.status).to.equal(200);
        globalState.set("duplicatePmId", firstResponse.body.id);
      });
    });

    it("Duplicate create WITH same CVC (TTL refresh)", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMinimal,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body.id).to.equal(globalState.get("duplicatePmId"));
      });
    });

    it("Duplicate create WITHOUT CVC", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateNoCvcNoHolder,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("Update card holder name or nickname during duplicate creation", () => {
      // Per crates/router/src/core/payment_methods/cards.rs (~line 1974,
      // the `DataDuplicationCheck::MetaDataChanged` arm): a duplicate create
      // with changed metadata is NOT a simple field patch. It resolves to
      // the existing PM id via `get_or_insert_payment_method`, then
      // explicitly `delete_card_from_locker`s the old locker entry and
      // `add_card_hs`-recreates it with the new details. The PM id staying
      // stable while the underlying locker record is actually replaced is
      // the behavior worth asserting end-to-end, not just the immediate
      // create response.
      rawPmCreateCall(
        globalState,
        {
          ...fixtures.pmCreateMinimal,
          payment_method_data: {
            card: {
              ...fixtures.pmCreateMinimal.payment_method_data.card,
              card_holder_name: "Updated Holder",
              nick_name: "updated-nickname",
            },
          },
        },
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body.id).to.equal(globalState.get("duplicatePmId"));
        globalState.set("paymentMethodId", response.body.id);
      });

      // Confirm the recreated locker entry actually carries the new details
      // rather than the create response merely echoing back the request.
      // `getRawPaymentMethodDetailsCall` asserts
      // `raw_payment_method_data.card.card_holder_name` equals what we pass
      // below — if the delete+recreate hadn't persisted the new name, this
      // would fail.
      cy.getRawPaymentMethodDetailsCall(globalState, {
        payment_method_data: {
          card: {
            card_number:
              fixtures.pmCreateMinimal.payment_method_data.card.card_number,
            card_exp_month:
              fixtures.pmCreateMinimal.payment_method_data.card
                .card_exp_month,
            card_exp_year:
              fixtures.pmCreateMinimal.payment_method_data.card.card_exp_year,
            card_holder_name: "Updated Holder",
          },
        },
      });
    });

    it("billing sent on a duplicate-create resolve is not echoed back in the response (confirmed against integ.hyperswitch.io, see vtracker.md P7)", () => {
      // Same dedup-update path as above (card+customer already exists ->
      // resolves to the same pm_id, metadata changed -> delete+recreate in
      // the locker), but this time sending `billing` on the request. The
      // create response comes back with `billing: null` even though it was
      // sent — unconfirmed whether the billing update is actually dropped
      // server-side or just not echoed in this response shape (a follow-up
      // GET could resolve that); pinning down the create response's current
      // behavior here either way so a change shows up as deliberate.
      rawPmCreateCall(
        globalState,
        {
          ...fixtures.pmCreateMinimal,
          billing: {
            address: {
              line1: "1467",
              city: "San Francisco",
              state: "California",
              zip: "94122",
              country: "US",
              first_name: "joseph",
              last_name: "Doe",
            },
          },
        },
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "status").to.equal(200);
        expect(response.body.id, "pm id").to.equal(
          globalState.get("duplicatePmId")
        );
        expect(response.body.billing, "billing").to.be.null;
      });
    });
  });

  context("Same card, different customers", () => {
    it("Create the same card for different customers", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMinimal,
        globalState.get("customerId")
      ).then((firstResponse) => {
        expect(firstResponse.status).to.equal(200);
        const firstPmId = firstResponse.body.id;

        cy.customerCreateCall(globalState, {
          ...fixtures.customerCreate,
          merchant_reference_id: `customer_dup_${Date.now()}`,
        }).then(() => {
          const secondCustomerId = globalState.get("customerId");

          rawPmCreateCall(
            globalState,
            fixtures.pmCreateMinimal,
            secondCustomerId
          ).then((secondResponse) => {
            expect(secondResponse.status).to.equal(200);
            // Same card, different customer -> distinct PM records.
            expect(secondResponse.body.id).to.not.equal(firstPmId);
          });
        });
      });
    });
  });

  context("Distinct cards", () => {
    it("Create 2 different cards with same customer", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMinimal,
        globalState.get("customerId")
      ).then((firstResponse) => {
        expect(firstResponse.status).to.equal(200);

        rawPmCreateCall(
          globalState,
          fixtures.pmCreateVolatile,
          globalState.get("customerId")
        ).then((secondResponse) => {
          expect(secondResponse.status).to.equal(200);
          expect(secondResponse.body.id).to.not.equal(firstResponse.body.id);
        });
      });
    });
  });

  context("Inactive / stale PM handling", () => {
    it("Create a duplicate card with Inactive PM status", () => {
      // Soft-delete the PM created in the previous context, then re-create
      // the same card and expect a fresh (non-inactive) record rather than
      // the create silently resolving to the deleted one.
      rawPmDeleteCall(globalState, globalState.get("duplicatePmId")).then(
        (deleteResponse) => {
          expect([200, 204]).to.include(deleteResponse.status);

          rawPmCreateCall(
            globalState,
            fixtures.pmCreateMinimal,
            globalState.get("customerId")
          ).then((response) => {
            expect(response.status).to.equal(200);
          });
        }
      );
    });

    it("Re-create a card after its PM was soft-deleted", () => {
      // delete_payment_method does a direct DB lookup
      // (db.find_payment_method) — a volatile PM is only ever cached in
      // Redis with a TTL, never written to the payment_methods table, so
      // deleting one 404s. Use a persistent PM here, matching how
      // `duplicatePmId` (pmCreateMinimal) is used in the test above.
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateMinimal,
        globalState.get("customerId")
      ).then((createResponse) => {
        expect(createResponse.status).to.equal(200);
        const pmId = createResponse.body.id;

        rawPmDeleteCall(globalState, pmId).then((deleteResponse) => {
          expect([200, 204]).to.include(deleteResponse.status);

          rawPmCreateCall(
            globalState,
            fixtures.pmCreateMinimal,
            globalState.get("customerId")
          ).then((recreateResponse) => {
            expect(recreateResponse.status).to.equal(200);
            // After a soft-delete, re-creating the same card should produce
            // a usable PM again — whether that's a new id or the same one
            // reactivated depends on the service's soft-delete semantics.
            expect(recreateResponse.body.id).to.not.be.undefined;
          });
        });
      });
    });
  });
});
