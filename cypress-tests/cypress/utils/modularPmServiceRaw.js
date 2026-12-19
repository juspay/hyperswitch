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

// `cy.UpdateBusinessProfileTest` is shaped around the wallet billing/shipping
// collect flags and always overwrites them; this posts only the fields the
// caller passes (e.g. is_connector_agnostic_mit_enabled,
// is_network_tokenization_enabled) to the same profile-update endpoint.
export const rawProfileUpdateCall = (state, profileUpdate) => {
  return cy.request({
    method: "POST",
    url: `${state.get("baseUrl")}/account/${state.get("merchantId")}/business_profile/${state.get("profileId")}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": state.get("apiKey"),
    },
    body: profileUpdate,
    failOnStatusCode: false,
  });
};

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

export const rawPmSessionConfirmCall = (state, confirmData) => {
  const profileId = state.get("profileId");
  const sessionId = state.get("paymentMethodSessionId");
  const publishableKey = state.get("publishableKey");
  const clientSecret = state.get("clientSecret");

  return cy.request({
    method: "POST",
    url: `${state.get("pmServiceUrl")}/v1/payment-method-sessions/${sessionId}/confirm`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": profileId,
      Authorization: `publishable-key=${publishableKey},client-secret=${clientSecret}`,
    },
    body: confirmData,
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

export const rawPaymentWithTokenCall = (state, paymentData, paymentToken) => {
  const baseUrl = state.get("baseUrl");
  const apiKey = state.get("apiKey");
  const customerId = state.get("customerId");
  const profileId = state.get("profileId");

  // `RecurringDetails` is `#[serde(tag = "type", content = "data")]`
  // (hyperswitch_domain_models::payment_method_data::RecurringDetails) — the
  // wire shape is `{"type": "payment_method_id", "data": "<pm_id>"}`. The
  // PM id is only known at test run time, so fixtures set the
  // `useRecurringDetailsByPmId` marker instead of a (necessarily incomplete)
  // static `recurring_details` object, and this call fills in `data` here.
  const { useRecurringDetailsByPmId, ...restPaymentData } = paymentData;
  // The API rejects a request that sets both: "Expected one out of
  // recurring_details and payment_token but got both" (IR_16). So when a
  // fixture opts into the recurring_details-by-pm-id shape, send that and
  // omit payment_token, rather than sending both.
  const pmReference = useRecurringDetailsByPmId
    ? { recurring_details: { type: "payment_method_id", data: paymentToken } }
    : { payment_token: paymentToken };

  return cy.request({
    method: "POST",
    url: `${baseUrl}/payments`,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    body: {
      ...restPaymentData,
      ...pmReference,
      customer_id: customerId,
      profile_id: profileId,
    },
    failOnStatusCode: false,
  });
};
