import crypto from "crypto";
import { defineConfig } from "cypress";
import mochawesome from "cypress-mochawesome-reporter/plugin.js";
import fs from "fs";
import { validatePmFlowEnv } from "./cypress/utils/modularPmFlow.js";
import { pmFlowScope } from "./cypress/utils/PmFlowTracker.js";
import { getTimeoutMultiplier } from "./cypress/utils/RequestBodyUtils.js";

let globalState;

// Header the router sets on every response to its build's git tag
// (crates/router/src/middleware.rs), e.g. "2026.12.21.0-hotfix1"
const VERSION_HEADER = "x-hyperswitch-version";
const VERSION_PROBE_TIMEOUT_MS = 5000;

// Record which router tag this run tests, for the dashboard. DEPLOYED_TAG
// wins when CI knows the tag; otherwise ask the router. Written next to the
// connector report folders (not inside one, where it would be read as a
// mochawesome report) and picked up by scripts/report-generator.js.
async function recordDeployedTag(connector) {
  const baseUrl = (process.env.CYPRESS_BASEURL || "").replace(/\/+$/, "");
  let deployedTag = process.env.DEPLOYED_TAG || null;
  let source = deployedTag ? "env" : null;

  if (!deployedTag && baseUrl) {
    try {
      const response = await fetch(`${baseUrl}/health`, {
        signal: AbortSignal.timeout(VERSION_PROBE_TIMEOUT_MS),
      });
      deployedTag = response.headers.get(VERSION_HEADER);
      source = deployedTag ? "header" : null;
    } catch (error) {
      // eslint-disable-next-line no-console
      console.warn(
        `[deployed-tag] could not reach ${baseUrl}/health: ${error.message}`
      );
    }
  }

  // eslint-disable-next-line no-console
  console.log(
    `[deployed-tag] ${deployedTag || "unknown"}${source ? ` (from ${source})` : ""}`
  );

  const reportsDir = "cypress/reports";
  fs.mkdirSync(reportsDir, { recursive: true });
  fs.writeFileSync(
    `${reportsDir}/run-meta.${connector}.json`,
    JSON.stringify(
      {
        connector,
        deployedTag,
        source,
        baseUrl,
        capturedAt: new Date().toISOString(),
      },
      null,
      2
    )
  );
}

// Payment method flow set through the superposition flag, by scope
// ("org:<id>", "merchant:<id>" or "workspace"), for the life of this run.
// See cypress/utils/PmFlowTracker.js.
const pmFlows = {};

// Fetch from environment variable
const connectorId = process.env.CYPRESS_CONNECTOR || "service";
const screenshotsFolderName = `screenshots/${connectorId}`;
const reportName = process.env.REPORT_NAME || `${connectorId}_report`;
const retries = process.env.CYPRESS_MOCK_SERVER === "true" ? 0 : 2;

// Cypress only auto-maps `CYPRESS_` prefixed variables onto `Cypress.env()`, so
// these are forwarded explicitly and can be exported without the prefix. A
// CYPRESS_ prefixed variable still wins, since those override the config file.
// Names must match what `cypress/utils/State.js` reads.
const forwardedEnv = [
  "PM_FLOW",
  "PM_CARD_MODE",
  "PM_SERVICE_URL",
  "SUPERPOSITION_BASE_URL",
  "SUPERPOSITION_SECRET",
  "SUPERPOSITION_API_KEY",
  "SUPERPOSITION_AUTH_TOKEN",
  "SUPERPOSITION_ORG_ID",
  "SUPERPOSITION_WORKSPACE_ID",
  "OFFER_ENGINE_API_KEY",
].reduce((acc, name) => {
  // Only forward what is actually set, so an absent variable never shadows a
  // CYPRESS_ prefixed one
  if (process.env[name] !== undefined) {
    acc[name] = process.env[name];
  }
  return acc;
}, {});

// PM_FLOW=modular + PM_CARD_MODE=raw_card runs the payments suite against the
// Modular Payment Method Service. Fail here, before any spec runs, if that
// mode is requested without what it needs — otherwise the suite would quietly
// fall back to legacy endpoints that the router then rejects.
const pmFlowEnv = validatePmFlowEnv(
  (name) => process.env[`CYPRESS_${name}`] || process.env[name]
);
pmFlowEnv.warnings.forEach((warning) =>
  // eslint-disable-next-line no-console
  console.warn(`[pm-flow] ${warning}`)
);
// eslint-disable-next-line no-console
console.log(
  `[pm-flow] payment method flow: ${pmFlowEnv.pmFlow}${pmFlowEnv.pmCardMode ? ` (${pmFlowEnv.pmCardMode})` : ""}`
);
if (pmFlowEnv.pmFlow === "modular") {
  // In modular mode customers and payment methods go to PM_SERVICE_URL while
  // payments go to BASEURL, so the two must point at the same environment.
  // A CYPRESS_ prefixed variable wins over the unprefixed one, as in Cypress.
  const readUrl = (name) => process.env[`CYPRESS_${name}`] || process.env[name];
  const baseUrl = readUrl("BASEURL");
  const pmServiceUrl = readUrl("PM_SERVICE_URL");
  // eslint-disable-next-line no-console
  console.log(
    `[pm-flow] payments -> ${baseUrl}\n[pm-flow] customers / payment methods -> ${pmServiceUrl}`
  );
  const envTag = (url) =>
    (url || "").match(/integ|sandbox/i)?.[0].toLowerCase();
  const [baseTag, pmTag] = [envTag(baseUrl), envTag(pmServiceUrl)];
  if (baseTag && pmTag && baseTag !== pmTag) {
    throw new Error(
      `PM_SERVICE_URL (${pmServiceUrl}) points at ${pmTag} but BASEURL (${baseUrl}) points at ${baseTag}; ` +
        "export PM_SERVICE_URL for the same environment (and unset CYPRESS_PM_SERVICE_URL if it is stale)"
    );
  }
}

// Get timeout multiplier from shared utility
const timeoutMultiplier = getTimeoutMultiplier();

// Named ONLY_SPECS/SKIP_SPECS rather than SPEC_PATTERN/EXCLUDE_SPEC_PATTERN:
// Cypress auto-maps any CYPRESS_<X> env var directly onto the matching
// top-level config key (specPattern, excludeSpecPattern) before this file
// even runs, with the raw unsplit string, bypassing the split(",") below
// entirely — so the env var name must not collide with a real config key.
const excludeSpecPattern = process.env.CYPRESS_SKIP_SPECS
  ? process.env.CYPRESS_SKIP_SPECS.split(",")
  : [];

const specPattern = process.env.CYPRESS_ONLY_SPECS
  ? process.env.CYPRESS_ONLY_SPECS.split(",")
  : "cypress/e2e/**/*.cy.{js,jsx,ts,tsx}";

export default defineConfig({
  env: forwardedEnv,
  e2e: {
    setupNodeEvents(on, config) {
      // Cypress keeps one handler per event, so take the reporter's
      // before:run / after:run handlers and call them from ours
      const reporterHooks = {};
      mochawesome((event, handler) => {
        reporterHooks[event] = handler;
      });
      on("before:run", async (details) => {
        await reporterHooks["before:run"]?.(details);
        await recordDeployedTag(connectorId);
      });
      on("after:run", async (results) => {
        await reporterHooks["after:run"]?.(results);
      });

      on("task", {
        setGlobalState: (val) => {
          return (globalState = val || {});
        },
        getGlobalState: () => {
          return globalState || {};
        },
        recordPmFlow: ({ context, flow }) => {
          pmFlows[pmFlowScope(context)] = flow;
          return null;
        },
        clearPmFlow: (context) => {
          delete pmFlows[pmFlowScope(context)];
          return null;
        },
        pmFlows: () => ({ ...pmFlows }),
        readFileOrNull: (filePath) => {
          if (!fs.existsSync(filePath)) return null;
          try {
            return JSON.parse(fs.readFileSync(filePath, "utf8"));
          } catch {
            return null;
          }
        },
        cli_log: (message) => {
          // eslint-disable-next-line no-console
          console.log("Logging console message from task");
          // eslint-disable-next-line no-console
          console.log(message);
          return null;
        },
        computeHmac: ({ key, message, algorithm = "sha512" }) => {
          if (!key || !message) {
            throw new Error(
              `computeHmac: 'key' and 'message' are required (got key=${!!key}, message=${!!message})`
            );
          }
          const signature = crypto
            .createHmac(algorithm, key)
            .update(message)
            .digest("hex");
          return signature;
        },
      });
      on("after:spec", (spec, results) => {
        // Clean up resources after each spec
        if (
          results &&
          results.video &&
          !results.tests.some((test) =>
            test.attempts.some((attempt) => attempt.state === "failed")
          )
        ) {
          // Only try to delete if the video file exists
          try {
            if (fs.existsSync(results.video)) {
              fs.unlinkSync(results.video);
            }
          } catch (error) {
            // Log the error but don't fail the test
            // eslint-disable-next-line no-console
            console.warn(
              `Warning: Could not delete video file: ${results.video}`
            );
            // eslint-disable-next-line no-console
            console.warn(error);
          }
        }
      });
      return config;
    },
    experimentalRunAllSpecs: true,

    specPattern,
    excludeSpecPattern,
    supportFile: "cypress/support/e2e.js",

    reporter: "cypress-mochawesome-reporter",
    reporterOptions: {
      reportDir: `cypress/reports/${connectorId}`,
      reportFilename: reportName,
      reportPageTitle: `[${connectorId}] Cypress test report`,
      embeddedScreenshots: true,
      overwrite: false,
      inlineAssets: true,
      saveJson: true,
    },
    defaultCommandTimeout: Math.round(30000 * timeoutMultiplier),
    pageLoadTimeout: Math.round(90000 * timeoutMultiplier), // 90s local, 135s (2.25min) CI
    responseTimeout: Math.round(60000 * timeoutMultiplier),
    requestTimeout: Math.round(45000 * timeoutMultiplier),
    taskTimeout: Math.round(120000 * timeoutMultiplier),
    screenshotsFolder: screenshotsFolderName,
    retries: retries,
    video: true,
    videoCompression: 32,
    videosFolder: `cypress/videos/${connectorId}`,
    chromeWebSecurity: false,
  },
});
