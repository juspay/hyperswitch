import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

import { CONNECTOR_PAYMENT_METHODS, SERVICES } from "./config.js";

// Payment methods the Modular Payment Method Service is tested with today.
// PM_FLOW=modular runs only these, see `resolveSpecs`.
export const MODULAR_PM_FLOW_PAYMENT_METHODS = Object.freeze(["card"]);

export { PAYMENT_METHODS, SERVICES } from "./config.js";

// .../cypress-tests/cypress/utils/specSelection -> .../cypress-tests
const PACKAGE_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);

/**
 * Resolves the spec files to hand to Cypress for a connector + service pair.
 *
 * Filtering is opt-in: every spec of the service is returned unless the
 * connector has a `CONNECTOR_PAYMENT_METHODS` entry. An unlisted or newly
 * onboarded connector therefore runs everything rather than silently running
 * nothing.
 *
 * @param {object} options
 * @param {string} options.service - Key of `SERVICES`.
 * @param {string} [options.connectorId] - Value of `CYPRESS_CONNECTOR`.
 * @param {boolean} [options.modularPmFlow] - PM_FLOW=modular: run only the
 *   prerequisites and the specs tagged with `MODULAR_PM_FLOW_PAYMENT_METHODS`.
 *   Unlike the connector filter, untagged specs are skipped here, so nothing
 *   outside card coverage runs against the modular service by accident.
 * @returns {{ specs: string[], skipped: string[], filtered: boolean, reason: string }}
 */
export function resolveSpecs({ service, connectorId, modularPmFlow = false }) {
  const config = SERVICES[service];
  if (!config) {
    throw new Error(
      `Unknown Cypress service "${service}". Known services: ${Object.keys(SERVICES).join(", ")}`
    );
  }

  const { specDir, specMethods } = config;

  // Sorted to match the order Cypress would have globbed the directory in,
  // which the `0x-` prerequisite specs depend on.
  const files = fs
    .readdirSync(path.join(PACKAGE_ROOT, specDir))
    .filter((file) => file.endsWith(".cy.js"))
    .sort();

  const toSpecPath = (file) => `${specDir}/${file}`;

  const connectorMethods =
    CONNECTOR_PAYMENT_METHODS[String(connectorId).toLowerCase()];

  if (modularPmFlow) {
    // An unlisted connector is treated as a card connector, as elsewhere
    const methods = (
      connectorMethods || MODULAR_PM_FLOW_PAYMENT_METHODS
    ).filter((m) => MODULAR_PM_FLOW_PAYMENT_METHODS.includes(m));
    const specs = [];
    const skipped = [];
    for (const file of files) {
      const methodsOfSpec = specMethods[file];
      const isPrerequisite = methodsOfSpec === null;
      const shouldRun =
        isPrerequisite ||
        (Array.isArray(methodsOfSpec) &&
          methodsOfSpec.some((m) => methods.includes(m)));
      (shouldRun ? specs : skipped).push(toSpecPath(file));
    }
    const untagged = files.filter((file) => !(file in specMethods));
    return {
      specs,
      skipped,
      filtered: true,
      reason:
        `PM_FLOW=modular runs ${MODULAR_PM_FLOW_PAYMENT_METHODS.join(", ")} specs only` +
        (methods.length
          ? ""
          : ` — connector "${connectorId}" supports none of them, so only the prerequisites run`) +
        (untagged.length
          ? `; untagged (skipped, tag them in specSelection/config.js to include): ${untagged.join(", ")}`
          : ""),
    };
  }

  const supported = connectorMethods;

  if (!supported) {
    return {
      specs: files.map(toSpecPath),
      skipped: [],
      filtered: false,
      reason: `no CONNECTOR_PAYMENT_METHODS entry for "${connectorId || "(unset)"}"`,
    };
  }

  const specs = [];
  const skipped = [];

  for (const file of files) {
    // No payment methods means "always run": a prerequisite, or a spec that has
    // not been tagged yet.
    const methods = specMethods[file];
    const shouldRun = !methods || methods.some((m) => supported.includes(m));

    (shouldRun ? specs : skipped).push(toSpecPath(file));
  }

  return {
    specs,
    skipped,
    filtered: true,
    reason: `connector "${connectorId}" supports ${supported.join(", ")}`,
  };
}
