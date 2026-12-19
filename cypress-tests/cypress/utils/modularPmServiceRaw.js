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

// `cy.createPaymentIntentTest` deep-asserts the full happy-path response
// shape and is not meant for a deliberately-rejected intent create (e.g. an
// unsupported authentication_type). This posts a bare /payments body as-is.
export const rawPaymentIntentCreateCall = (state, paymentData) => {
  const baseUrl = state.get("baseUrl");
  const apiKey = state.get("apiKey");
  const customerId = state.get("customerId");
  const profileId = state.get("profileId");

  return cy.request({
    method: "POST",
    url: `${baseUrl}/payments`,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    body: {
      ...paymentData,
      customer_id: customerId,
      profile_id: profileId,
    },
    failOnStatusCode: false,
  });
};
