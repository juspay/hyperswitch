import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawCustomerCreateCall,
  rawPmCreateCall,
  rawPmGetCall,
  rawPaymentWithTokenCall,
  rawPaymentIntentCreateCall,
  rawProfileUpdateCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

// Sections 09 (MIT & token edge cases) and 11 (NTID MIT, network
// tokenization) of the Supergroup_Modular_PM collection, minus what
// 0006/0008/0010/0015 already cover (MIT-without-CVC, MIT-after-delete,
// pm_token off_session against volatile/persistent, zero-auth CIT -> MIT).
describe("Modular Payment Method Service - MIT edge cases, NTID MIT, network tokenization", () => {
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

  const CIT_BODY = {
    currency: "USD",
    confirm: true,
    capture_method: "automatic",
    authentication_type: "no_three_ds",
    setup_future_usage: "off_session",
    payment_method: "card",
    payment_method_data: { card_token: { card_cvc: "100" } },
    customer_acceptance: {
      acceptance_type: "offline",
      accepted_at: "1963-05-03T04:07:52.723Z",
      online: { ip_address: "127.0.0.1", user_agent: "cypress-test" },
    },
  };

  const MIT_BODY = {
    currency: "USD",
    confirm: true,
    capture_method: "automatic",
    off_session: true,
    authentication_type: "no_three_ds",
    payment_method: "card",
    useRecurringDetailsByPmId: true,
  };

  const createCustomerAndPm = (prefix, storageType = "persistent") => {
    rawCustomerCreateCall(globalState, {
      ...fixtures.customerCreate,
      merchant_reference_id: `${prefix}_${Date.now()}`,
    }).then((custResponse) => {
      expect(custResponse.status, "customer create status").to.equal(200);
      globalState.set("customerId", custResponse.body.id);

      rawPmCreateCall(
        globalState,
        { ...fixtures.paymentMethodCreate, storage_type: storageType },
        custResponse.body.id
      ).then((pmResponse) => {
        expect(pmResponse.status, "PM create status").to.equal(200);
        globalState.set("paymentMethodId", pmResponse.body.id);
      });
    });
  };

  context("MIT request-shape edge cases", () => {
    it("Create customer and a persistent card PM", () => {
      createCustomerAndPm("s2s_mit_edge");
    });

    it("off_session=true WITHOUT recurring_details -> 400", () => {
      rawPaymentIntentCreateCall(globalState, {
        amount: 1000,
        currency: "USD",
        confirm: true,
        capture_method: "automatic",
        off_session: true,
        authentication_type: "no_three_ds",
        payment_method: "card",
        payment_token: globalState.get("paymentMethodId"),
      }).then((response) => {
        expect(response.status, "status").to.equal(400);
        expect(response.body.error, "error body").to.be.an("object");
      });
    });

    it("recurring_details WITHOUT the off_session flag - clean response", () => {
      rawPaymentWithTokenCall(
        globalState,
        { ...MIT_BODY, amount: 1000, off_session: undefined },
        globalState.get("paymentMethodId")
      ).then((response) => {
        // Not pinned to a single status by the collection itself - assert
        // a clean 2xx/4xx, never a 5xx.
        expect(response.status, "status").to.be.oneOf([200, 400]);
      });
    });

    it("MIT on a FRESH volatile PM (never paid, never consented) -> not eligible", () => {
      createCustomerAndPm("s2s_mit_vol", "volatile");

      cy.then(() => {
        rawPaymentWithTokenCall(
          globalState,
          { ...MIT_BODY, amount: 1000 },
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "status").to.be.oneOf([400, 404, 422]);
          expect(response.body.error, "error body").to.be.an("object");
        });
      });
    });

    it("Pay with a guest volatile PM (no customer)", () => {
      rawPmCreateCall(globalState, {
        ...fixtures.pmCreateVolatile,
        customer_id: undefined,
      }).then((pmResponse) => {
        expect(pmResponse.status, "guest volatile PM create status").to.equal(
          200
        );
        globalState.set("customerId", undefined);

        rawPaymentIntentCreateCall(globalState, {
          amount: 1000,
          currency: "USD",
          confirm: true,
          capture_method: "automatic",
          authentication_type: "no_three_ds",
          payment_method: "card",
          payment_token: pmResponse.body.id,
        }).then((response) => {
          expect(response.status, "guest payment status").to.equal(200);
        });
      });
    });
  });

  context("NTID MIT (connector-agnostic MIT enabled on the profile)", () => {
    before(() => {
      rawProfileUpdateCall(globalState, {
        is_connector_agnostic_mit_enabled: true,
      }).then((response) => {
        expect(response.status, "profile update status").to.equal(200);
      });
    });

    after(() => {
      rawProfileUpdateCall(globalState, {
        is_connector_agnostic_mit_enabled: false,
      }).then((response) => {
        expect(response.status, "profile reset status").to.equal(200);
      });
    });

    it("Create player + card, run the consented CIT that carries the network transaction id", () => {
      createCustomerAndPm("s2s_ntid");

      cy.then(() => {
        rawPaymentWithTokenCall(
          globalState,
          { ...CIT_BODY, amount: 1501 },
          globalState.get("paymentMethodId")
        ).then((response) => {
          expect(response.status, "CIT status").to.equal(200);
        });
      });
    });

    it("Saved card carries the network transaction id from the CIT", () => {
      rawPmGetCall(globalState, globalState.get("paymentMethodId")).then(
        (response) => {
          expect(response.status, "PM get status").to.equal(200);
          expect(
            response.body.network_transaction_id,
            "network_transaction_id"
          ).to.be.a("string").and.not.be.empty;
        }
      );
    });

    it("MIT by payment_method_id succeeds", () => {
      rawPaymentWithTokenCall(
        globalState,
        { ...MIT_BODY, amount: 1503 },
        globalState.get("paymentMethodId")
      ).then((response) => {
        expect(response.status, "MIT status").to.equal(200);
        expect(response.body.status, "payment status").to.equal("succeeded");
      });
    });

    it("NTID MIT without network_transaction_id -> rejected", () => {
      rawPaymentIntentCreateCall(globalState, {
        amount: 1506,
        currency: "USD",
        confirm: true,
        capture_method: "automatic",
        off_session: true,
        authentication_type: "no_three_ds",
        payment_method: "card",
        recurring_details: {
          type: "network_transaction_id_and_card_details",
          data: {
            card_number: "4242424242424242",
            card_exp_month: "01",
            card_exp_year: "30",
            card_holder_name: "Joseph Doe",
          },
        },
      }).then((response) => {
        expect(response.status, "status").to.be.oneOf([400, 422]);
        expect(response.body.error, "error body").to.be.an("object");
      });
    });
  });

  context("Network tokenization (enabled on the profile)", () => {
    before(() => {
      rawProfileUpdateCall(globalState, {
        is_network_tokenization_enabled: true,
      }).then((response) => {
        expect(response.status, "profile update status").to.equal(200);
      });
    });

    after(() => {
      rawProfileUpdateCall(globalState, {
        is_network_tokenization_enabled: false,
      }).then((response) => {
        expect(response.status, "profile reset status").to.equal(200);
      });
    });

    it("Save a card on the network-tokenization profile", () => {
      createCustomerAndPm("s2s_nwt");
    });

    it("Retrieve the saved card -> still carries the network-tokenization data field", () => {
      rawPmGetCall(globalState, globalState.get("paymentMethodId")).then(
        (response) => {
          expect(response.status, "PM get status").to.equal(200);
          // network_tokenization_data is populated asynchronously (see
          // vtracker.md P8) - assert the field is present in the contract,
          // not that it is already non-null at the first read.
          expect(response.body, "PM body").to.have.property(
            "network_tokenization_data"
          );
        }
      );
    });
  });
});
