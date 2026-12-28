// Payment method flow selection for the payments suite.
//
// By default the suite runs against the legacy (v1) payment method flow. When
// PM_FLOW=modular and PM_CARD_MODE=raw_card are set, every merchant the suite
// creates is switched onto the Modular Payment Method Service through
// superposition, and the customer / payment method commands are served by the
// modular service at PM_SERVICE_URL instead of the router's legacy endpoints
// (which the router rejects with 403 once the modular service is enabled, see
// `validate_legacy_endpoint_access` in crates/router/src/core/utils.rs).
//
// This module has no Cypress globals at import time, so cypress.config.js can
// use it to validate the environment before the run starts.

export const PM_FLOWS = Object.freeze({
  LEGACY: "legacy",
  MODULAR: "modular",
});

export const PM_CARD_MODES = Object.freeze({
  RAW_CARD: "raw_card",
});

// Same configs and contexts as spec/Payment/57-ModularPmCoreFlows.cy.js.
// `should_call_pm_modular_service` is org scoped
// (DimensionsWithProviderMerchantIdAndOrgId), while
// `should_return_raw_payment_method_details` only resolves against a merchant
// scoped context (DimensionsWithProviderMerchantId), so they need two contexts.
export const MODULAR_PM_ORG_OVERRIDES = Object.freeze({
  "system.should_call_pm_modular_service": true,
});

export const RAW_CARD_MERCHANT_OVERRIDES = Object.freeze({
  "payments.should_return_raw_payment_method_details": true,
});

// Variables a modular run cannot do without
const MODULAR_REQUIRED_ENV = [
  "PM_SERVICE_URL",
  "SUPERPOSITION_BASE_URL",
  "SUPERPOSITION_SECRET",
  "SUPERPOSITION_AUTH_TOKEN",
];

export function normalizeFlowValue(value) {
  if (value === undefined || value === null) return "";
  return String(value)
    .trim()
    .toLowerCase()
    .replace(/[\s-]+/g, "_");
}

/**
 * Validates the PM flow environment once, before Cypress starts.
 *
 * @param {(name: string) => string | undefined} readEnv reads a variable by its
 *   unprefixed name, whether it was exported with the CYPRESS_ prefix or not
 * @returns {{ pmFlow: string, pmCardMode: string, warnings: string[] }}
 * @throws {Error} when modular mode is requested but not fully configured
 */
export function validatePmFlowEnv(readEnv) {
  const pmFlow = normalizeFlowValue(readEnv("PM_FLOW")) || PM_FLOWS.LEGACY;
  const pmCardMode = normalizeFlowValue(readEnv("PM_CARD_MODE"));
  const warnings = [];

  if (!Object.values(PM_FLOWS).includes(pmFlow)) {
    throw new Error(
      `PM_FLOW must be one of ${Object.values(PM_FLOWS).join(", ")}; got "${readEnv("PM_FLOW")}"`
    );
  }

  if (pmFlow === PM_FLOWS.LEGACY) {
    if (pmCardMode) {
      warnings.push(
        `PM_CARD_MODE="${pmCardMode}" is ignored because PM_FLOW is legacy`
      );
    }
    return { pmFlow, pmCardMode, warnings };
  }

  const errors = [];
  if (pmCardMode !== PM_CARD_MODES.RAW_CARD) {
    errors.push(
      `PM_CARD_MODE must be "${PM_CARD_MODES.RAW_CARD}" when PM_FLOW=modular (got "${readEnv("PM_CARD_MODE") ?? ""}")`
    );
  }
  const missing = MODULAR_REQUIRED_ENV.filter((name) => !readEnv(name));
  if (missing.length) {
    errors.push(`missing ${missing.join(", ")}`);
  }
  if (errors.length) {
    throw new Error(
      `PM_FLOW=modular is not fully configured: ${errors.join("; ")}`
    );
  }

  return { pmFlow, pmCardMode, warnings };
}

/** True when this run exercises the modular payment method service. */
export function isModularPmFlow(globalState) {
  if (!globalState || typeof globalState.get !== "function") return false;
  return (
    normalizeFlowValue(globalState.get("pmFlow")) === PM_FLOWS.MODULAR &&
    normalizeFlowValue(globalState.get("pmCardMode")) === PM_CARD_MODES.RAW_CARD
  );
}

// Connectors the modular PM specs (the standalone *ModularPm* specs and the
// "Modular Payment Method Service" blocks inside the legacy specs) are written
// for: their expected configs and test cards come from this connector's
// sandbox. Other connectors skip these specs, like the other INCLUDE lists in
// CONNECTOR_LISTS (Utils.js).
export const MODULAR_PM_SERVICE_CONNECTORS = Object.freeze(["stripe"]);

/**
 * True when the modular-only specs should run: a modular run, on a connector
 * the modular specs support.
 */
export function isModularPmSpecEnabled(globalState) {
  return (
    isModularPmFlow(globalState) &&
    MODULAR_PM_SERVICE_CONNECTORS.includes(globalState.get("connectorId"))
  );
}

/** Headers the modular service authenticates with. */
export function modularPmHeaders(globalState) {
  return {
    "Content-Type": "application/json",
    Accept: "application/json",
    "x-profile-id": globalState.get("profileId"),
    Authorization: `api-key=${globalState.get("apiKey")}`,
  };
}

// v2 AddressDetails has no `origin_zip`
function toModularAddress(legacyAddress) {
  const address = { ...legacyAddress };
  delete address.origin_zip;
  return address;
}

const CUSTOMER_PASSTHROUGH_FIELDS = [
  "name",
  "email",
  "phone",
  "phone_country_code",
  "description",
  "metadata",
  "tax_registration_id",
  "document_details",
];

/**
 * Maps a legacy (v1) customer create body onto the modular (v2) shape.
 *
 * - `customer_id` becomes `merchant_reference_id`. A body that names the
 *   current customer's global id (the duplicate-customer test does this) is
 *   mapped back to that customer's reference id, so it still collides.
 * - `address` becomes `default_billing_address` and `default_shipping_address`.
 */
export function toModularCustomerBody(legacyBody, globalState) {
  const body = {};
  for (const field of CUSTOMER_PASSTHROUGH_FIELDS) {
    if (legacyBody[field] !== undefined) body[field] = legacyBody[field];
  }

  const requestedId = legacyBody.customer_id;
  if (requestedId && requestedId === globalState.get("customerId")) {
    body.merchant_reference_id =
      globalState.get("customerReferenceId") || requestedId;
  } else if (requestedId) {
    body.merchant_reference_id = requestedId;
  } else {
    body.merchant_reference_id = `customer_${Date.now()}_${Math.random()
      .toString(36)
      .slice(2, 8)}`;
  }

  if (legacyBody.address) {
    const address = toModularAddress(legacyBody.address);
    body.default_billing_address = address;
    body.default_shipping_address = address;
  }

  return body;
}

/** Maps a legacy customer update body onto the modular shape. */
export function toModularCustomerUpdateBody(legacyBody) {
  const body = {};
  for (const field of CUSTOMER_PASSTHROUGH_FIELDS) {
    if (legacyBody[field] !== undefined) body[field] = legacyBody[field];
  }
  if (legacyBody.address) {
    body.default_billing_address = toModularAddress(legacyBody.address);
  }
  return body;
}

/**
 * Maps a legacy payment method create body
 *   { payment_method: "card", payment_method_type: "credit", card: {...} }
 * onto the modular one
 *   { payment_method_type: "card", payment_method_subtype: "credit",
 *     payment_method_data: { card: {...} }, storage_type, customer_id }
 */
export function toModularPaymentMethodBody(legacyBody, customerId) {
  const body = {
    payment_method_type: legacyBody.payment_method,
    payment_method_subtype: legacyBody.payment_method_type,
    payment_method_data: legacyBody.payment_method_data ?? {
      card: legacyBody.card,
    },
    storage_type: legacyBody.storage_type ?? "persistent",
    customer_id: customerId,
  };
  if (legacyBody.metadata !== undefined) body.metadata = legacyBody.metadata;
  if (legacyBody.billing !== undefined) body.billing = legacyBody.billing;
  return body;
}
