import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { rawPmCreateCall } from "../../../utils/modularPmServiceRaw";

let globalState;

// Runs after 0000-CoreFlows, reusing its merchant/api key/connector/customer
// setup rather than recreating it — same convention v1's 04+ specs use for
// 00-03.
describe("Modular Payment Method Service - PM Create: storage type variations", () => {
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

  context("Persistent storage", () => {
    it("Create persistent card payment method", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.paymentMethodCreate);
    });

    it("Minimal persistent card create (required fields only)", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.pmCreateMinimal);
    });

    it("Persistent create without customer_id", () => {
      // Verified against integ.hyperswitch.io: unlike volatile (guest
      // checkout is fine without a customer), persistent storage requires
      // a customer_id to persist against — the service correctly rejects
      // this rather than silently storing an orphaned persistent PM.
      rawPmCreateCall(globalState, fixtures.pmCreateMinimal, null).then(
        (response) => {
          expect(response.status).to.equal(400);
          expect(response.body.error.code).to.equal("IR_04");
          expect(response.body.error.message).to.equal(
            "Missing required param: customer_id"
          );
        }
      );
    });
  });

  context("Volatile storage", () => {
    it("Create volatile card payment method with customer", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.pmCreateVolatile);
    });

    it("Create volatile card payment method without customer_id - guest customer", () => {
      rawPmCreateCall(globalState, fixtures.pmCreateVolatile, null).then(
        (response) => {
          expect(response.status).to.equal(200);
          expect(response.body.customer_id).to.be.oneOf([null, undefined]);
          expect(response.body.storage_type).to.equal("volatile");
        }
      );
    });
  });

  context("Proxy storage - does not exist as a storage_type", () => {
    // `common_enums::StorageType` (crates/common_enums/src/enums.rs:12497-12502)
    // only has `Volatile`/`Persistent` — there is no `Proxy` variant in this
    // checkout. Confirmed against integ.hyperswitch.io too (see vtracker.md
    // N14): `storage_type: "proxy"` gets a clean 400 IR_06, not a
    // vault-configuration-dependent 200/400/422 as this test previously
    // assumed. `pm-create-proxy.json` is stale/aspirational against both the
    // deployed environment and this codebase — kept only to pin down this
    // rejection, not to exercise a real proxy/external-vault path.
    it("Create proxy card payment method - rejected, storage_type has no proxy variant", () => {
      rawPmCreateCall(
        globalState,
        fixtures.pmCreateProxy,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status, "status").to.equal(400);
        expect(response.body.error.code, "error code").to.equal("IR_06");
        expect(
          response.body.error.message,
          "error message"
        ).to.contain("unknown variant `proxy`");
      });
    });
  });

  context("CIT via setup_future_usage=off_session", () => {
    it("Create persistent card payment method with setup_future_usage=off_session (CIT)", () => {
      cy.paymentMethodCreateCall(
        globalState,
        fixtures.pmCreateOffSessionPersistent
      );
    });

    it("Create volatile card payment method with setup_future_usage=off_session (CIT)", () => {
      cy.paymentMethodCreateCall(
        globalState,
        fixtures.pmCreateOffSessionVolatile
      );
    });
  });
});
