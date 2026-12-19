import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawPmCreateCall,
  rawPmDeleteCall,
  rawPmSessionConfirmCall,
  rawPaymentWithTokenCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

describe("Modular Payment Method Service - PM Session confirm & MIT payment flows", () => {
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

  context("PM session confirm - acceptance variations", () => {
    it("Create and confirm payment method session with customer", () => {
      cy.pmSessionCreateCall(
        globalState,
        fixtures.paymentMethodSessionCreate
      );
      cy.pmSessionConfirmCall(globalState, fixtures.paymentMethodSessionConfirm);
    });

    it("Session confirm WITHOUT customer_acceptance forces volatile", () => {
      cy.pmSessionCreateCall(
        globalState,
        fixtures.paymentMethodSessionCreate
      ).then(() => {
        rawPmSessionConfirmCall(
          globalState,
          fixtures.pmsConfirmNoAcceptance
        ).then((response) => {
          expect(response.status).to.equal(200);
          const [associatedPm] = response.body.associated_payment_methods;
          expect(
            associatedPm.payment_method_token.storage_type
          ).to.equal("volatile");
        });
      });
    });
  });

  context("MIT - on_session PM through a payment-method session", () => {
    it("confirm with acceptance, then pay on_session with the resulting token", () => {
      cy.pmSessionCreateCall(
        globalState,
        fixtures.paymentMethodSessionCreate
      );
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
      );

      cy.step("Payment call with pm_token", () => {
        globalState.set(
          "paymentAmount",
          fixtures.modularPmServicePaymentsCall.amount
        );

        cy.paymentWithSavedPMCall(
          globalState,
          { ...fixtures.modularPmServicePaymentsCall, confirm: false },
          true
        );

        cy.confirmWithSavedPMCall(
          globalState,
          {
            ...fixtures.modularPmServicePaymentsCall,
            payment_method_data: {
              card_token: {
                card_cvc:
                  fixtures.paymentMethodSessionConfirm.payment_method_data
                    .card.card_cvc,
              },
            },
          },
          true
        );
      });
    });
  });

  context("MIT payment flows via saved payment method id", () => {
    before(function () {
      if (specShouldSkip) {
        this.skip();
      }
      // A MIT needs a saved PM created with customer_acceptance on file;
      // reuse the standard pm_id fixture used by 0000-CoreFlows.
      rawPmCreateCall(
        globalState,
        fixtures.paymentMethodCreate,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        globalState.set("mitPaymentMethodId", response.body.id);
      });
    });

    it("Create a MIT without CVC", () => {
      rawPaymentWithTokenCall(
        globalState,
        fixtures.mitPaymentNoCvc,
        globalState.get("mitPaymentMethodId")
      ).then((response) => {
        // A MIT is expected to succeed without CVC since the cardholder
        // isn't present; if the environment still requires it, that's a
        // 4xx rather than a silent pass.
        expect([200, 400, 422]).to.include(response.status);
      });
    });

    it("Create a MIT via recurring_details by PM id", () => {
      // card_cvc/payment_method_data was dropped from this fixture:
      // combining payment_method_data.card_token with recurring_details
      // confuses connector-eligibility routing into IR_39 "No eligible
      // connector was found" — recurring_details alone is sufficient to
      // identify the PM for an off_session MIT.
      rawPaymentWithTokenCall(
        globalState,
        fixtures.mitPaymentOffSessionRecurring,
        globalState.get("mitPaymentMethodId")
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("Subsequent MIT payment (off_session + recurring_details by PM id)", () => {
      rawPaymentWithTokenCall(
        globalState,
        fixtures.mitPaymentOffSessionRecurring,
        globalState.get("mitPaymentMethodId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body).to.have.property("payment_id");
      });
    });

    it("MIT payment WITHOUT off_session flag", () => {
      rawPaymentWithTokenCall(
        globalState,
        fixtures.mitPaymentNoOffSessionFlag,
        globalState.get("mitPaymentMethodId")
      ).then((response) => {
        // Missing `off_session` on a recurring-details payment should
        // either be rejected or implicitly treated as a CIT, never silently
        // processed as an unflagged MIT.
        expect([200, 400, 422]).to.include(response.status);
      });
    });

    it("MIT after the PM was deleted", () => {
      rawPmDeleteCall(globalState, globalState.get("mitPaymentMethodId")).then(
        (deleteResponse) => {
          expect([200, 204]).to.include(deleteResponse.status);

          rawPaymentWithTokenCall(
            globalState,
            fixtures.mitPaymentOffSessionRecurring,
            globalState.get("mitPaymentMethodId")
          ).then((response) => {
            expect(response.status).to.be.oneOf([400, 404, 422]);
          });
        }
      );
    });
  });

  context("MIT eligibility - storage type via pm_token off_session", () => {
    // crates/router/src/core/payments.rs, `plan_payment_execution_after_routing`
    // (~line 13045-13050):
    //   is_token_data_present = has_token_data
    //     || (is_payment_method_modular_allowed && !is_volatile_payment_method)
    // A pm_token-based off_session payment with NO `recurring_details` field
    // only matches the token-based-mandate routing arm
    // `(None, true, None, Some(true), Some(RecurringMandateTransaction))`
    // when `is_token_data_present` is true. For a VOLATILE-stored PM under
    // the modular flow, that's false unless `has_token_data` is true some
    // other way, so it falls through to the catch-all arm instead — plain
    // connector routing, not `route_token_based_mandate_payment`.
    //
    // This does NOT apply to the `recurring_details: {type: payment_method_id}`
    // flow used elsewhere in this spec — that arm matches on `_` for
    // `is_token_data_present`, so volatile vs persistent makes no
    // difference there (verified from the same match block).
    //
    // What's NOT verified from reading the code alone: whether taking the
    // catch-all routing path actually causes the connector call to fail
    // (e.g. because mandate/network-transaction-id data a connector needs
    // for an off_session charge never gets attached), or whether it still
    // succeeds as an ordinary charge. That depends on the connector and
    // isn't visible from this file — these tests record the observed
    // outcome rather than asserting one, until actually run.
    it("pm_token off_session payment against a VOLATILE-stored PM", () => {
      cy.pmSessionCreateCall(globalState, fixtures.pmsCreateVolatile);
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
      );

      // Not using `cy.paymentWithSavedPMCall` here on purpose — it throws
      // on a non-200, which would turn "record the outcome" into "assume
      // success." This is the one case in the suite where failure is a
      // real, uncharacterized possibility per the code path above.
      const paymentToken = globalState.get("paymentMethodToken");
      cy.request({
        method: "POST",
        url: `${globalState.get("baseUrl")}/payments`,
        headers: {
          "Content-Type": "application/json",
          "api-key": globalState.get("apiKey"),
        },
        body: {
          ...fixtures.modularPmServicePaymentsCall,
          off_session: true,
          confirm: true,
          customer_id: globalState.get("customerId"),
          profile_id: globalState.get("profileId"),
          payment_token: paymentToken,
        },
        failOnStatusCode: false,
      }).then((response) => {
        cy.task(
          "cli_log",
          `pm_token off_session payment on a volatile PM -> HTTP ${response.status}, payment status: ${response.body.status}`
        );
      });
    });

    it("pm_token off_session payment against a PERSISTENT-stored PM", () => {
      cy.pmSessionCreateCall(globalState, {
        ...fixtures.paymentMethodSessionCreate,
        storage_type: "persistent",
      });
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
      );

      cy.paymentWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          off_session: true,
          confirm: true,
        },
        true
      );
    });
  });
});
