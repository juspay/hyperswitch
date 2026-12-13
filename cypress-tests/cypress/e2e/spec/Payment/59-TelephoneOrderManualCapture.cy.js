import State from "../../../utils/State";

let globalState;

// #15211: the Twilio telephone-order charge endpoint reads an optional
// capture_method out of the IVR's own <Parameter> tags instead of always
// auto-capturing. A manual capture settles at requires_capture with a
// non-zero amount_capturable; omitting it keeps the old automatic behaviour.
describe("Telephone order charge - manual capture from IVR parameters", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  const chargeViaIvr = (parameters) => {
    const baseUrl = globalState.get("baseUrl");
    const merchantId = globalState.get("merchantId");
    const apiKey = globalState.get("apiKey");
    const profileId = globalState.get("profileId");

    return cy.request({
      method: "POST",
      url: `${baseUrl}/telephone_order/${merchantId}/twilio`,
      auth: { username: "ivr", password: apiKey },
      headers: { "Content-Type": "application/json" },
      body: {
        method: "charge",
        transaction_id: `ivr-${Date.now()}`,
        cardnumber: "4242424242424242",
        cvv: "123",
        expiry_month: "12",
        expiry_year: "28",
        amount: "10.00",
        currency_code: "USD",
        parameters: { profile_id: profileId, ...parameters },
      },
      failOnStatusCode: false,
    });
  };

  it("capture_method=manual settles at requires_capture with amount_capturable set", () => {
    chargeViaIvr({ capture_method: "manual" }).then((response) => {
      expect(response.status).to.equal(200);
      expect(response.body.parameters.status).to.equal("requires_capture");
      expect(response.body.parameters.amount_capturable).to.equal("1000");
      expect(response.body.parameters.connector).to.equal("stripe");
    });
  });

  it("no capture_method falls back to automatic capture (succeeded, nothing left capturable)", () => {
    chargeViaIvr({}).then((response) => {
      expect(response.status).to.equal(200);
      expect(response.body.parameters.status).to.equal("succeeded");
      expect(response.body.parameters.amount_capturable).to.equal("0");
      expect(response.body.parameters.connector).to.equal("stripe");
    });
  });
});
