// Non-throwing PM-service request helpers for Modular PM Service specs.
//
// `cy.paymentMethodCreateCall` / `cy.pmSessionCreateCall` (cypress/support/commands.js)
// throw on a non-200 response, which is right for happy-path flows but wrong
// for the negative / validation / duplicate-detection scenarios these specs
// need: those assert on the status code and body themselves.

// `cy.customerCreateCall` always overwrites `merchant_reference_id` with a
// fresh `customer_${Date.now()}` value, so it can't be used to deliberately
// re-create the SAME player/customer twice (the "already exists" check in
// the Supergroup returning-customer flow). This sends whatever
// merchant_reference_id the caller puts in `customerData` unchanged.
export const rawCustomerCreateCall = (state, customerData) => {
  const apiKey = state.get("apiKey");
  const profileId = state.get("profileId");

  return cy.request({
    method: "POST",
    url: `${state.get("pmServiceUrl")}/v1/customers`,
    headers: {
      "Content-Type": "application/json",
      Authorization: `api-key=${apiKey}`,
      "x-profile-id": profileId,
    },
    body: customerData,
    failOnStatusCode: false,
  });
};

export const rawPmGetCall = (state, paymentMethodId) => {
  const apiKey = state.get("apiKey");
  const profileId = state.get("profileId");

  return cy.request({
    method: "GET",
    url: `${state.get("pmServiceUrl")}/v1/payment-methods/${paymentMethodId}`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      "X-Profile-Id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    failOnStatusCode: false,
  });
};
