// Non-throwing PM-service request helpers for Modular PM Service specs.
//
// `cy.paymentMethodCreateCall` / `cy.pmSessionCreateCall` (cypress/support/commands.js)
// throw on a non-200 response, which is right for happy-path flows but wrong
// for the negative / validation / duplicate-detection scenarios these specs
// need: those assert on the status code and body themselves.

export const rawPmSessionCreateCall = (state, sessionData, customerId) => {
  const apiKey = state.get("apiKey");
  const profileId = state.get("profileId");

  return cy.request({
    method: "POST",
    url: `${state.get("pmServiceUrl")}/v1/payment-method-sessions`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    body: {
      ...sessionData,
      ...(customerId !== undefined ? { customer_id: customerId } : {}),
    },
    failOnStatusCode: false,
  });
};
