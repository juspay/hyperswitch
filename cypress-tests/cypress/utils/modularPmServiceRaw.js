// Non-throwing PM-service request helpers for Modular PM Service specs.
//
// `cy.paymentMethodCreateCall` / `cy.pmSessionCreateCall` (cypress/support/commands.js)
// throw on a non-200 response, which is right for happy-path flows but wrong
// for the negative / validation / duplicate-detection scenarios these specs
// need: those assert on the status code and body themselves.

export const rawPmCreateCall = (state, pmData, customerId) => {
  const apiKey = state.get("apiKey");
  const profileId = state.get("profileId");

  return cy.request({
    method: "POST",
    url: `${state.get("pmServiceUrl")}/v1/payment-methods`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      "X-Profile-Id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    body: {
      ...pmData,
      ...(customerId !== undefined ? { customer_id: customerId } : {}),
    },
    failOnStatusCode: false,
  });
};

export const rawPmDeleteCall = (state, paymentMethodId) => {
  const apiKey = state.get("apiKey");
  const profileId = state.get("profileId");

  return cy.request({
    method: "DELETE",
    url: `${state.get("pmServiceUrl")}/v1/payment-methods/${paymentMethodId}`,
    headers: {
      "Content-Type": "application/json",
      "X-Profile-Id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    failOnStatusCode: false,
  });
};
