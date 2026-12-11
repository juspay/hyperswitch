import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";

let globalState;

// PT-4509: ACI can answer a status request with a `redirect` that carries only
// `preconditions` (the 3DS method step) and no top-level `url`, even for a
// payment it has already settled. The router used to reject the whole
// response ("missing field `url`"), so force-sync and the 3DS return route
// answered 500 HE_00 and the payment stayed pending.
//
// The ACI mock (configs/mock-server/Connectors/Aci.ts) reproduces this by
// amount: authorize is pending, and the status GET answers with a
// precondition-only redirect. Authorize has to be pending because force_sync
// on a payment that is already terminal is served from the DB and never
// reaches ACI. Runs only against the mock.
const SCENARIOS = [
  {
    name: "settled-sync-with-stale-preconditions",
    amount: 4509,
    expectedSyncStatus: "succeeded",
  },
  {
    name: "pending-sync-with-only-preconditions",
    amount: 4510,
    expectedSyncStatus: "processing",
  },
];

// From the permitted test cards; the holder is fictitious.
const CARD = {
  card_number: "4242424242424242",
  card_exp_month: "01",
  card_exp_year: "2045",
  card_holder_name: "Ada Quill",
  card_cvc: "737",
};

function headers() {
  return {
    "Content-Type": "application/json",
    "api-key": globalState.get("apiKey"),
  };
}

function createConfirmCardPayment(amount) {
  const { billing, browser_info, email } = fixtures.createConfirmPaymentBody;
  return cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payments`,
    headers: headers(),
    failOnStatusCode: false,
    body: {
      amount,
      currency: "USD",
      confirm: true,
      capture_method: "automatic",
      authentication_type: "no_three_ds",
      customer_id: globalState.get("customerId"),
      email,
      billing,
      browser_info,
      return_url: "https://example.com",
      payment_method: "card",
      payment_method_type: "credit",
      payment_method_data: { card: CARD },
    },
  });
}

describe("ACI - redirect with preconditions but no url (PT-4509)", () => {
  before(function () {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      if (
        globalState.get("connectorId") !== "aci" ||
        String(Cypress.env("MOCK_SERVER")) !== "true"
      ) {
        this.skip();
      }
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  for (const scenario of SCENARIOS) {
    it(scenario.name, () => {
      createConfirmCardPayment(scenario.amount)
        .then((confirmResponse) => {
          expect(confirmResponse.status, "confirm HTTP status").to.equal(200);
          expect(confirmResponse.body.status, "status after confirm").to.equal(
            "processing"
          );
          return cy.request({
            method: "GET",
            url: `${globalState.get("baseUrl")}/payments/${confirmResponse.body.payment_id}?force_sync=true`,
            headers: headers(),
            failOnStatusCode: false,
          });
        })
        .then((syncResponse) => {
          expect(
            syncResponse.status,
            `force_sync HTTP status (body: ${JSON.stringify(syncResponse.body.error ?? null)})`
          ).to.equal(200);
          expect(syncResponse.body.status, "status after force_sync").to.equal(
            scenario.expectedSyncStatus
          );
          expect(syncResponse.body.next_action, "next_action").to.not.exist;
        });
    });
  }
});
