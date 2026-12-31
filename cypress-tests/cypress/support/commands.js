// ***********************************************

// This example commands.js shows you how to
// create various custom commands and overwrite
// existing commands.
//
// For more comprehensive examples of custom
// commands please read more here:
// https://on.cypress.io/custom-commands
// ***********************************************
//
//
// -- This is a parent command --
// Cypress.Commands.add('login', (email, password) => { ... })
//
//
// -- This is a child command --
// Cypress.Commands.add('drag', { prevSubject: 'element'}, (subject, options) => { ... })
//
//
// -- This is a dual command --
// Cypress.Commands.add('dismiss', { prevSubject: 'optional'}, (subject, options) => { ... })
//
//
// -- This will overwrite an existing command --
// Cypress.Commands.overwrite('visit', (originalFn, url, options) => { ... })
// commands.js or your custom support file
import {
  connectorDetails as commonConnectorDetails,
  integrationTypeMismatchMessage,
  OFFER_QUOTE_ID_PLACEHOLDER,
} from "../e2e/configs/Payment/Commons";
import getConnectorDetails, {
  CONNECTOR_LISTS,
  defaultErrorHandler,
  extractIntegerAtEnd,
  getOriginalConnectorName,
  getValueByKey,
  injectHelcimTestCard,
  setNormalizedValue,
  shouldIncludeConnector,
  stringifyWithBigInt,
} from "../e2e/configs/Payment/Utils";
import { injectGotymePayoutBankTransfer } from "../e2e/configs/Payout/Utils";
import { execConfig, validateConfig } from "../utils/featureFlags";
import { isModularPmFlow } from "../utils/modularPmFlow";
import * as RequestBodyUtils from "../utils/RequestBodyUtils";
import { isoTimeTomorrow, validateEnv } from "../utils/RequestBodyUtils.js";
import {
  clearPmFlowLocally,
  flowOf,
  PM_MODULAR_FLAG,
  recordPmFlowLocally,
} from "../utils/PmFlowTracker.js";
import { recordRequestId } from "../utils/RequestIdTracker.js";
import { isTokenized, maskedUrl } from "../utils/webhookToken";
import {
  isMockServer,
  isRecordMode,
  isReplayMode,
  mockRecord3ds,
  mockRecordBankRedirect,
  mockReplay3ds,
  mockReplayBankRedirect,
  resetMitmRedirectSeq,
} from "./mitmProxy";
import {
  handleQRCodeRedirection,
  handleRedirection,
  MICRODEPOSIT_CONFIG,
} from "./redirectionHandler";

function getManagementAuthHeaders(globalState) {
  const managementApiKey = globalState.get("managementApiKey");
  return managementApiKey
    ? { "api-key": managementApiKey }
    : { Authorization: `admin-api-key=${globalState.get("adminApiKey")}` };
}

function assertPaymentChannel(
  response,
  requestData,
  skipPaymentChannelAssertion = false
) {
  if (
    !skipPaymentChannelAssertion &&
    Object.prototype.hasOwnProperty.call(requestData || {}, "payment_channel")
  ) {
    expect(response.body.payment_channel, "payment_channel").to.equal(
      requestData.payment_channel
    );
  }
}

// Returns true (after logging a consistent skip line) when a redirection
// command should bail out early because we're in replay mode.
function skipRedirectionInMockServer(commandName) {
  if (!isMockServer()) {
    return false;
  }
  cy.task("cli_log", `Skipping ${commandName}: MOCK_SERVER=true`);
  return true;
}

function getOriginalConnectorId(globalState) {
  return (
    globalState.get("originalConnectorId") || globalState.get("connectorId")
  );
}

function getConnectorIdForRedirect(globalState) {
  const connectorId = getOriginalConnectorId(globalState);

  // Trustly auth/config entries can be variant-specific, but UCS rollout keys
  // are stored under the base connector name.
  if (typeof connectorId === "string" && connectorId.startsWith("trustly")) {
    return "trustly";
  }

  return connectorId;
}

// True for test-only connector IDs (stripeconnect, payloadconnect, ...)
// that alias a real backend connector under a different merchant-connector
// -account configuration -- see getOriginalConnectorName.
function isAliasedConnector(globalState) {
  const connectorId = getOriginalConnectorId(globalState);
  return (
    typeof connectorId === "string" &&
    getOriginalConnectorName(connectorId.toLowerCase()) !==
      connectorId.toLowerCase()
  );
}

function supportsSplitPayments(globalState) {
  const connectorId = getOriginalConnectorId(globalState);
  return (
    typeof connectorId === "string" &&
    !shouldIncludeConnector(
      connectorId.toLowerCase(),
      CONNECTOR_LISTS.INCLUDE.SPLIT_PAYMENTS
    )
  );
}

function shouldAssertAuthCode(globalState) {
  return CONNECTOR_LISTS.INCLUDE.AUTH_CODE.includes(
    globalState.get("connectorId")
  );
}

function updateConnectorState(globalState, responseConnector) {
  if (isAliasedConnector(globalState)) {
    const originalConnectorId = getOriginalConnectorId(globalState);
    globalState.set("connectorId", originalConnectorId);
    return;
  }

  globalState.set("connectorId", responseConnector);
}

function getExpectedMerchantConnectorId(
  globalState,
  merchantConnectorPrefix,
  responseBody
) {
  const stateKey = `${merchantConnectorPrefix}Id`;
  const merchantConnectorId = globalState.get(stateKey);

  if (merchantConnectorId) {
    return merchantConnectorId;
  }

  if (responseBody?.merchant_connector_id) {
    globalState.set(stateKey, responseBody.merchant_connector_id);
    return responseBody.merchant_connector_id;
  }

  return merchantConnectorId;
}

// Assert set-backed API arrays without depending on serialization order.
function expectSameMembers(actual, expected, fieldName) {
  expect(actual, fieldName).to.be.an("array");
  expect(actual, fieldName).to.have.members(expected);
}

const WEBHOOK_STATUS_FIELDS = [
  "payment_statuses_enabled",
  "refund_statuses_enabled",
  "payout_statuses_enabled",
  "dispute_statuses_enabled",
  "mandate_statuses_enabled",
  "invoice_statuses_enabled",
];

// Verify every configured webhook status collection returned by the API.
function expectWebhookStatusMembers(actualWebhook, expectedWebhook) {
  WEBHOOK_STATUS_FIELDS.forEach((fieldName) => {
    if (expectedWebhook[fieldName]) {
      expectSameMembers(
        actualWebhook[fieldName],
        expectedWebhook[fieldName],
        fieldName
      );
    }
  });
}

// Helper function for creating individual rollout config
function createIndividualRolloutConfig(
  methodFlow,
  globalState,
  configType = "rollout",
  configValueOverride = null
) {
  const merchantId = globalState.get("merchantId");
  const baseUrl = globalState.get("baseUrl");
  const connector = getConnectorIdForRedirect(globalState);
  const httpUrl = globalState.get("proxyHttp");
  const httpsUrl = globalState.get("proxyHttps");

  // Shadow and rollout configs are now merged - no key suffix needed
  // Set rollout_percent to 1.0 to ensure flows go through
  const rolloutPercent = 1.0;
  const key = `ucs_rollout_config_${merchantId}_${connector}_${methodFlow}`;
  // UCS-only connectors (no working classic direct-integration fallback)
  // must route "primary" so the classic connector is never invoked; every
  // other connector keeps mirroring to UCS via "shadow" for comparison.
  const executionMode = CONNECTOR_LISTS.INCLUDE.UCS_CONNECTORS.includes(
    connector
  )
    ? "primary"
    : "shadow";

  const configValue = configValueOverride
    ? { ...configValueOverride }
    : {
        rollout_percent: rolloutPercent,
        http_url: httpUrl,
        https_url: httpsUrl,
        execution_mode: executionMode,
      };
  const value = JSON.stringify(configValue);

  const headers = {
    "Content-Type": "application/json",
    ...getManagementAuthHeaders(globalState),
  };

  const url = `${baseUrl}/configs/`;

  // Keep non-retryable config failures visible while preserving the Cypress chain.
  const handleConfigCreateFailure = (response) => {
    const errorMsg = response.body?.error?.message || "Unknown error";
    return cy
      .task(
        "cli_log",
        `FAIL: ${configType} config creation failed: ${merchantId}_${connector}_${methodFlow}`
      )
      .then(() => {
        return cy.task("cli_log", `   Status: ${response.status}`).then(() => {
          return cy.task("cli_log", `   Error: ${errorMsg}`).then(() => {
            return cy.wrap({
              success: false,
              flow: methodFlow,
              error: errorMsg,
            });
          });
        });
      });
  };

  // setConfigs only logs the response; this helper returns the result object
  // consumed by createUcsConfigs' success/failure aggregation.
  const makeRequest = (method, requestUrl, body, operationType) => {
    return cy
      .request({
        method: method,
        url: requestUrl,
        headers: headers,
        body: body,
        failOnStatusCode: false,
      })
      .then((response) => {
        if (response.status === 200) {
          expect(response.body).to.have.property("key").to.equal(key);
          expect(response.body).to.have.property("value").to.equal(value);
          return cy
            .task(
              "cli_log",
              `PASS: ${configType} config ${operationType} successfully: ${merchantId}_${connector}_${methodFlow}`
            )
            .then(() => {
              return cy.wrap({ success: true, flow: methodFlow });
            });
        }
        return response;
      });
  };

  const createConfig = () => {
    const requestBody = {
      key: key,
      value: value,
    };

    return makeRequest("POST", url, requestBody, "created").then((response) => {
      // makeRequest resolves { success: true } on HTTP 200; a raw response
      // object (with .status/.body) is only returned for non-200 outcomes.
      if (response.success) {
        return cy.wrap({ success: true, flow: methodFlow });
      }

      if (
        response.body?.error?.code === "HE_01" ||
        response.body?.error?.message?.includes("already exists")
      ) {
        return updateConfig();
      }

      return handleConfigCreateFailure(response);
    });
  };

  const updateConfig = () => {
    return makeRequest("POST", `${url}${key}`, { value }, "updated").then(
      (updateResponse) => {
        // makeRequest resolves { success: true } on HTTP 200; a raw response
        // object (with .status/.body) is only returned for non-200 outcomes.
        if (updateResponse.success) {
          return cy.wrap({ success: true, flow: methodFlow });
        }

        const updateErrorMsg =
          updateResponse.body?.error?.message || "Unknown error";

        if (
          updateResponse.status === 404 ||
          updateResponse.body?.error?.code === "HE_02" ||
          updateErrorMsg.includes("not found") ||
          updateErrorMsg.includes("does not exist")
        ) {
          return cy
            .task(
              "cli_log",
              `INFO: ${configType} config does not exist, creating: ${merchantId}_${connector}_${methodFlow}`
            )
            .then(() => createConfig());
        }

        return cy
          .task(
            "cli_log",
            `FAIL: ${configType} config update failed: ${merchantId}_${connector}_${methodFlow}`
          )
          .then(() => {
            return cy
              .task("cli_log", `   Status: ${updateResponse.status}`)
              .then(() => {
                return cy
                  .task("cli_log", `   Error: ${updateErrorMsg}`)
                  .then(() => {
                    return cy.wrap({
                      success: false,
                      flow: methodFlow,
                      error: updateErrorMsg,
                    });
                  });
              });
          });
      }
    );
  };

  return cy
    .task(
      "cli_log",
      `INFO: Upserting ${configType} config: ${merchantId}_${connector}_${methodFlow}`
    )
    .then(() => {
      return updateConfig();
    });
}

function normalizeMethodFlow(methodFlow, connector) {
  let normalizedFlow = methodFlow.trim();

  if (connector && normalizedFlow.startsWith(`${connector}_`)) {
    normalizedFlow = normalizedFlow.slice(connector.length + 1);
  }

  return normalizedFlow.replace(
    /^bank_redirect_openbanking_/,
    "bank_redirect_open_banking_"
  );
}

function parseMethodFlows(methodFlowInput, connector) {
  if (!methodFlowInput) {
    throw new Error("methodFlow input is required");
  }

  const methodFlows = methodFlowInput.includes(",")
    ? methodFlowInput
        .split(",")
        .map((flow) => flow.trim())
        .filter((flow) => flow.length > 0)
    : [methodFlowInput.trim()];

  return [
    ...new Set(methodFlows.map((flow) => normalizeMethodFlow(flow, connector))),
  ];
}

function createUcsConfigs(globalState, flow, type, configValueOverride = null) {
  // --- Phase 1: Environment Setup & Validation ---
  const ucsEnabled = globalState.get("ucsEnabled");
  if (!ucsEnabled) {
    cy.task(
      "cli_log",
      `UCS ${type} config creation skipped - ucsEnabled is false or not set`
    );
    return;
  }

  const httpUrl = globalState.get("proxyHttp");
  const httpsUrl = globalState.get("proxyHttps");
  const connector = getConnectorIdForRedirect(globalState);
  const methodFlowInput = flow || globalState.get("methodFlow");

  // Proxy URLs are optional: since #14222 the router sources UCS/comparison
  // endpoints from its own deployment config and ignores http_url/https_url
  // in the rollout config value. Warn and continue when they are absent -
  // hard failing here breaks otherwise valid runs (e.g. distributed UCS and
  // sharded CI would never run a season without PROXY_HTTP/PROXY_HTTPS set).
  if (!httpUrl || !httpsUrl) {
    cy.task(
      "cli_log",
      "INFO: proxyHttp/proxyHttps not set - creating rollout config without http_url/https_url; the router will use its deployment-configured UCS endpoints"
    );
  }

  if (!connector || !methodFlowInput) {
    cy.task(
      "cli_log",
      `UCS ${type} config creation skipped - connectorId or methodFlow not set in globalState`
    );
    return;
  }

  if (!globalState) {
    throw new Error("Missing required parameter: globalState");
  }

  // --- Phase 2: Data Preparation ---
  const merchantId = globalState.get("merchantId");
  const adminApiKey = globalState.get("adminApiKey");
  const baseUrl = globalState.get("baseUrl");

  if (!merchantId || !adminApiKey || !baseUrl) {
    throw new Error(
      "Missing merchantId, adminApiKey, or baseUrl in globalState"
    );
  }

  const methodFlows = parseMethodFlows(methodFlowInput, connector);

  return cy
    .task(
      "cli_log",
      `Creating ${type} rollout config for merchant: ${merchantId}`
    )
    .then(() => {
      return cy
        .task(
          "cli_log",
          `Processing ${methodFlows.length} flows: ${methodFlows.join(", ")}`
        )
        .then(() => {
          // --- Phase 3: Sequential Config Creation ---
          function processFlowsSequentially(flows, index, results) {
            if (index >= flows.length) {
              // --- Phase 4: Final Summary ---
              const successCount = results.filter((r) => r.success).length;
              const failureCount = results.filter((r) => !r.success).length;
              const failedConfigs = results.filter((r) => !r.success);

              return cy
                .task(
                  "cli_log",
                  `${type} rollout config creation completed: ${successCount} success, ${failureCount} failures`
                )
                .then(() => {
                  if (failedConfigs.length > 0) {
                    return cy.task(
                      "cli_log",
                      `Failed configs: ${JSON.stringify(failedConfigs)}`
                    );
                  }
                });
            }

            const currentFlow = flows[index];
            return cy
              .task(
                "cli_log",
                `INFO: Creating ${type} config ${index + 1}/${flows.length}: ${currentFlow}`
              )
              .then(() => {
                return createIndividualRolloutConfig(
                  currentFlow,
                  globalState,
                  type,
                  configValueOverride
                );
              })
              .then((result) => {
                results.push(result);
                return processFlowsSequentially(flows, index + 1, results);
              });
          }

          return processFlowsSequentially(methodFlows, 0, []);
        });
    });
}

/**
 * Deletes a business profile by ID, resolving the profile from globalState.
 * @param {Object} globalState - The global state object
 * @param {string} [profilePrefix="profile"] - Prefix used to namespace the profile ID in globalState (e.g. "webhookConfigProfile" resolves to globalState.get("webhookConfigProfileId")). Defaults to "profile" for backward compatibility.
 */
Cypress.Commands.add(
  "deleteBusinessProfileTest",
  (globalState, profilePrefix = "profile") => {
    const baseUrl = globalState.get("baseUrl");
    const profileId = globalState.get(`${profilePrefix}Id`);
    const merchantId = globalState.get("merchantId");
    const url = `${baseUrl}/account/${merchantId}/business_profile/${profileId}`;

    if (!profileId) {
      cy.log(`No ${profilePrefix}Id found in globalState, skipping delete`);
      return;
    }

    cy.request({
      method: "DELETE",
      url: url,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          cy.log(`Business profile ${profileId} deleted successfully`);
        } else {
          cy.log(
            `Failed to delete business profile: ${response.body.error?.message || response.statusText}`
          );
        }
      });
    });
  }
);

function storeRequestId(xRequestId, globalState) {
  if (xRequestId && globalState) {
    // Get existing request IDs array or initialize empty array
    const requestIds = globalState.get("requestIds") || [];
    requestIds.push(xRequestId);
    globalState.set("requestIds", requestIds);
    cy.task("cli_log", "x-request-id stored in global state: " + xRequestId);
  }
}

function sanitizeValidationServiceUrl(url) {
  if (!url || typeof url !== "string") {
    return null;
  }

  const markdownLinkMatch = url.match(/^\[(https?:\/\/[^\]]+)\]/);
  const normalizedUrl = (markdownLinkMatch ? markdownLinkMatch[1] : url).trim();
  return normalizedUrl.replace(/\/+$/, "");
}

function getValidationServiceUrl(globalState) {
  const validationServiceUrl = sanitizeValidationServiceUrl(
    globalState.get("validationServiceUrl") ||
      Cypress.env("VALIDATION_SERVICE_URL")
  );

  if (!validationServiceUrl) {
    return null;
  }

  if (validationServiceUrl.includes(".svc.cluster.local")) {
    throw new Error(
      `CYPRESS_VALIDATION_SERVICE_URL is not reachable from Cypress: ${validationServiceUrl}. Use a local port-forward or an externally reachable validation service URL.`
    );
  }

  globalState.set("validationServiceUrl", validationServiceUrl);

  return validationServiceUrl;
}

// Helper function for validating diff check input
function validateDiffCheckInput(globalState) {
  if (!globalState || !globalState.get("ucsEnabled")) {
    cy.task(
      "cli_log",
      "ERROR: globalState parameter is required for diffCheckResult"
    );
    return {
      isValid: false,
      reason: "Missing globalState or ucsEnabled is false",
    };
  }

  const storedRequestIds = globalState.get("requestIds") || [];
  if (storedRequestIds.length === 0) {
    cy.task(
      "cli_log",
      "No stored request IDs found. Skipping diff check validation."
    );
    return { isValid: false, reason: "No request IDs" };
  }

  const validationServiceUrl = getValidationServiceUrl(globalState);
  if (!validationServiceUrl) {
    cy.task(
      "cli_log",
      "No CYPRESS_VALIDATION_SERVICE_URL found. Skipping diff check validation."
    );
    return { isValid: false, reason: "Missing validationServiceUrl" };
  }

  return { isValid: true, requestIds: storedRequestIds, validationServiceUrl };
}

// Helper function for filtering matching validation results
function filterMatchingResults(allResults, storedRequestIds) {
  const matchingResults = [];
  allResults.forEach((resultId) => {
    const isMatching = storedRequestIds.some((storedId) => {
      return resultId.includes(storedId);
    });
    if (isMatching) {
      matchingResults.push(resultId);
    }
  });
  return matchingResults;
}

// Helper function for safely encoding result IDs
function encodeResultId(resultId) {
  return encodeURIComponent(resultId);
}

// Helper function for validating comparison results
function validateComparisonResult(comparisonResult, resultId) {
  let validationsFailed = 0;

  // Validate headerComparison
  if (comparisonResult.headerComparison) {
    try {
      expect(
        comparisonResult.headerComparison.keyDiff,
        "headerComparison.keyDiff"
      ).to.deep.equal({});
      expect(
        comparisonResult.headerComparison.valueDiff,
        "headerComparison.valueDiff"
      ).to.deep.equal({});
    } catch (error) {
      validationsFailed++;
      cy.task(
        "cli_log",
        `FAIL: headerComparison validation failed for ${resultId}: ${error.message}`
      );
    }
  }

  // Validate methodComparison
  if (comparisonResult.methodComparison) {
    try {
      expect(comparisonResult.methodComparison.match, "methodComparison.match")
        .to.be.true;
    } catch (error) {
      validationsFailed++;
      cy.task(
        "cli_log",
        `FAIL: methodComparison validation failed for ${resultId}: ${error.message}`
      );
    }
  }

  // Validate bodyComparison
  if (comparisonResult.bodyComparison) {
    try {
      expect(
        comparisonResult.bodyComparison.keyDiff,
        "bodyComparison.keyDiff"
      ).to.deep.equal({});
      expect(
        comparisonResult.bodyComparison.valueDiff,
        "bodyComparison.valueDiff"
      ).to.deep.equal({});
      expect(
        comparisonResult.bodyComparison.typeDiff,
        "bodyComparison.typeDiff"
      ).to.deep.equal({});
    } catch (error) {
      validationsFailed++;
      cy.task(
        "cli_log",
        `FAIL: bodyComparison validation failed for ${resultId}: ${error.message}`
      );
    }
  }

  return validationsFailed === 0;
}

// Helper function for processing individual validation results
function processValidationResult(resultId, validationServiceUrl) {
  const encodedResultId = encodeResultId(resultId);
  const detailUrl = `${validationServiceUrl}/${encodedResultId}`;

  return cy
    .request({
      method: "GET",
      url: detailUrl,
      headers: {
        "Content-Type": "application/json",
      },
      timeout: 30000,
      failOnStatusCode: false,
    })
    .then((detailResponse) => {
      if (detailResponse.status === 200) {
        try {
          if (detailResponse.body?.data?.data?.comparisonResult) {
            const comparisonResult =
              detailResponse.body.data.data.comparisonResult;
            const isValid = validateComparisonResult(
              comparisonResult,
              resultId
            );
            return cy.wrap({ success: isValid, resultId });
          } else {
            cy.task(
              "cli_log",
              `FAIL: comparisonResult not found in response for ${resultId}`
            );
            return cy.wrap({ success: false, resultId });
          }
        } catch (error) {
          cy.task(
            "cli_log",
            `FAIL: Validation error for ${resultId}: ${error.message}`
          );
          return cy.wrap({ success: false, resultId });
        }
      } else {
        cy.task(
          "cli_log",
          `FAIL: Request failed for ${resultId} (Status: ${detailResponse.status})`
        );
        return cy.wrap({ success: false, resultId });
      }
    });
}

// Helper function for cleaning up processed request IDs
function cleanupProcessedRequestIds(
  globalState,
  matchingResults,
  storedRequestIds
) {
  const remainingRequestIds = storedRequestIds.filter((storedId) => {
    return !matchingResults.some((resultId) => resultId.includes(storedId));
  });
  globalState.set("requestIds", remainingRequestIds);
}

const EXPECTED_ALGORITHM = "HMAC-SHA512";
const HASH_ALGO = "sha512";
const SIGNATURE_HEX_LENGTH = 128;

function resolveAlgorithm(signatureAlgorithm) {
  expect(
    signatureAlgorithm,
    `signature_algorithm must be ${EXPECTED_ALGORITHM}`
  ).to.equal(EXPECTED_ALGORITHM);
  return HASH_ALGO;
}

function logRequestId(xRequestId) {
  if (xRequestId) {
    // Kept per test attempt so failures can report their request ids
    recordRequestId(xRequestId);
    cy.task("cli_log", "x-request-id -> " + xRequestId);
  } else {
    cy.task("cli_log", "x-request-id is not available in the response headers");
  }
}

// Checks the external surcharge a payment response carries (confirm and
// retrieve): the fields, the match with what eligibility returned when there
// was an eligibility step, and net_amount = amount + surcharge + tax on the
// surcharge + shipping cost + order tax (PaymentsResponse docs).
function assertPaymentSurcharge(paymentBody, globalState, expectation) {
  const surchargeDetails = paymentBody.surcharge_details;
  expect(surchargeDetails, "surcharge_details").to.be.an("object");
  expect(
    surchargeDetails.surcharge_amount,
    "surcharge_details.surcharge_amount"
  )
    .to.be.a("number")
    .and.to.be.at.least(0);
  expect(
    surchargeDetails.surcharge_percentage,
    "surcharge_details.surcharge_percentage"
  ).to.be.a("number");

  // The config may pin the percentage (ExpectSurcharge: { surcharge_percentage }).
  const expectedPercentage = expectation?.surcharge_percentage;
  if (expectedPercentage !== undefined) {
    expect(
      surchargeDetails.surcharge_percentage,
      "surcharge_details.surcharge_percentage"
    ).to.equal(expectedPercentage);
  }

  // The surcharge is the percentage of the order amount: 3% of 6000 is 180.
  expect(
    surchargeDetails.surcharge_amount,
    "surcharge_amount is the percentage of the order amount"
  ).to.be.closeTo(
    (paymentBody.amount * surchargeDetails.surcharge_percentage) / 100,
    0.5
  );

  expect(paymentBody.net_amount, "net_amount").to.equal(
    paymentBody.amount +
      surchargeDetails.surcharge_amount +
      (surchargeDetails.tax_amount ?? 0) +
      (paymentBody.shipping_cost ?? 0) +
      (paymentBody.order_tax_amount ?? 0)
  );
}

function validateErrorMessage(response, resData) {
  if (resData.body.status !== "failed") {
    expect(response.body.error_message, "error_message").to.be.null;
    expect(response.body.error_code, "error_code").to.be.null;
  }
}

Cypress.Commands.add("healthCheck", (globalState) => {
  const baseUrl = globalState.get("baseUrl");
  const url = `${baseUrl}/health`;

  cy.request({
    method: "GET",
    url: url,
    headers: {
      Accept: "application/json",
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body).to.equal("health is good");
      } else {
        throw new Error(
          `Health Check failed with status: \`${response.status}\` and body: \`${response.body}\``
        );
      }
    });
  });
});

/**
 * Creates a merchant account and optionally validates response fields.
 * @param {Object} merchantCreateBody - The merchant creation request body
 * @param {Object} globalState - The global state object
 * @param {Object} options - Options for merchant creation
 * @param {string|null} [options.expectedMerchantAccountType=null] - Expected merchant_account_type to validate (optional)
 * @param {string} [options.expectedProductType="orchestration"] - Expected product_type to validate. Pass a string value like "vault", "recon", "recovery", etc. to validate the response contains this product_type. Defaults to "orchestration".
 * @param {number} [options.expectedStatus=200] - Expected HTTP status code. Use 400 for negative test cases.
 * @param {string} [options.expectedErrorCode=null] - Expected error code in response body (for negative test cases, e.g. "IR_06")
 * @param {string} [options.merchantIdStateKey="merchantId"] - Key to store merchant ID in global state
 * @param {string} [options.profileIdStateKey="profileId"] - Key to store profile ID in global state
 * @param {string} [options.publishableKeyStateKey="publishableKey"] - Key to store publishable key in global state
 */
Cypress.Commands.add(
  "merchantCreateCallTest",
  (merchantCreateBody, globalState, options = {}) => {
    const {
      expectedMerchantAccountType = null,
      expectedProductType = "orchestration",
      expectedStatus = 200,
      expectedErrorCode = null,
      merchantIdStateKey = "merchantId",
      profileIdStateKey = "profileId",
      publishableKeyStateKey = "publishableKey",
    } = options;

    const merchantId = RequestBodyUtils.generateRandomString();
    RequestBodyUtils.setMerchantId(merchantCreateBody, merchantId);
    merchantCreateBody.payment_response_hash_key =
      RequestBodyUtils.getPaymentResponseHashKey();

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/accounts`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
      },
      body: merchantCreateBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);

        if (expectedStatus !== 200) {
          if (expectedErrorCode) {
            expect(response.body).to.have.property("error");
            expect(response.body.error.code).to.equal(expectedErrorCode);
          }
          return;
        }

        globalState.set(merchantIdStateKey, merchantId);

        if (expectedMerchantAccountType) {
          expect(response.body).to.have.property(
            "merchant_account_type",
            expectedMerchantAccountType
          );
        }

        if (expectedProductType) {
          expect(response.body).to.have.property(
            "product_type",
            expectedProductType
          );
        }

        globalState.set(profileIdStateKey, response.body.default_profile);
        globalState.set(publishableKeyStateKey, response.body.publishable_key);
        globalState.set("merchantDetails", response.body.merchant_details);
        globalState.set("organizationId", response.body.organization_id);

        // Prerequisite for PM_FLOW=modular + PM_CARD_MODE=raw_card: route this
        // merchant's payment method operations through the modular service
        if (isModularPmFlow(globalState)) {
          cy.enableModularPmFlow(globalState, {
            merchantId,
            organizationId: response.body.organization_id,
          });
        }

        if (globalState.get("kvEnabled")) {
          cy.merchantKvEnableCallTest(
            { merchant_id: merchantId, kv_enabled: true },
            globalState
          );
        }
      });
    });
  }
);

Cypress.Commands.add(
  "merchantKvEnableCallTest",
  (merchantKvEnableBody, globalState, options = {}) => {
    const { expectedStatus = 200, expectedErrorCode = null } = options;

    const merchant_id = globalState.get("merchantId");

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/accounts/${merchant_id}/kv`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
      },
      body: merchantKvEnableBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);

        if (expectedStatus !== 200) {
          if (expectedErrorCode) {
            expect(response.body).to.have.property("error");
            expect(response.body.error.code).to.equal(expectedErrorCode);
          }
          return;
        }
      });
    });
  }
);

Cypress.Commands.add("merchantRetrieveCall", (globalState, options = {}) => {
  const { expectedProductType = null } = options;
  const merchant_id = globalState.get("merchantId");
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/accounts/${merchant_id}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"], "content_headers").to.include(
        "application/json"
      );
      expect(response.body.merchant_id, "merchant_id").to.equal(merchant_id);
      expect(
        response.body.payment_response_hash_key,
        "payment_response_hash_key"
      ).to.not.be.null;
      expect(
        Array.from(response.body.payment_response_hash_key).length
      ).to.be.at.most(4);
      expect(response.body.publishable_key, "publishable_key").to.not.be.null;
      expect(response.body.default_profile, "default_profile").to.not.be.null;
      expect(response.body.organization_id, "organization_id").to.not.be.null;
      globalState.set("organizationId", response.body.organization_id);

      if (globalState.get("publishableKey") === undefined) {
        globalState.set("publishableKey", response.body.publishable_key);
      }

      if (expectedProductType) {
        expect(response.body).to.have.property(
          "product_type",
          expectedProductType
        );
      }
    });
  });
});

Cypress.Commands.add("merchantDeleteCall", (globalState) => {
  const merchant_id = globalState.get("merchantId");
  cy.request({
    method: "DELETE",
    url: `${globalState.get("baseUrl")}/accounts/${merchant_id}`,
    headers: {
      Accept: "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.body.merchant_id).to.equal(merchant_id);
      expect(response.body.deleted).to.equal(true);
    });
  });
});

Cypress.Commands.add("ListConnectorsFeatureMatrixCall", (globalState) => {
  const baseUrl = globalState.get("baseUrl");
  const url = `${baseUrl}/feature_matrix`;

  cy.request({
    method: "GET",
    url: url,
    headers: {
      Accept: "application/json",
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.body).to.have.property("connectors").and.not.empty;
      expect(response.body.connectors).to.be.an("array").and.not.empty;
      response.body.connectors.forEach((item) => {
        expect(item).to.have.property("description").and.not.empty;
        expect(item).to.have.property("category").and.not.empty;
        expect(item).to.have.property("integration_status").and.not.empty;
      });
    });
  });
});

Cypress.Commands.add("merchantListCall", (globalState) => {
  const organization_id = globalState.get("organizationId");

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/accounts/list?organization_id=${organization_id}`,
    headers: {
      Accept: "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      for (const key in response.body) {
        expect(response.body[key]).to.have.property("merchant_id").and.not
          .empty;
        expect(response.body[key]).to.have.property("organization_id").and.not
          .empty;
        expect(response.body[key]).to.have.property("default_profile").and.not
          .empty;
      }
    });
  });
});

Cypress.Commands.add(
  "merchantUpdateCall",
  (merchantUpdateBody, globalState) => {
    const merchant_id = globalState.get("merchantId");
    const organization_id = globalState.get("organizationId");
    const publishable_key = globalState.get("publishableKey");
    const merchant_details = globalState.get("merchantDetails");

    merchantUpdateBody.merchant_id = merchant_id;
    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/accounts/${merchant_id}`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
      },
      body: merchantUpdateBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        expect(response.body.merchant_id).to.equal(merchant_id);
        expect(response.body.publishable_key).to.equal(publishable_key);
        expect(response.body.organization_id).to.equal(organization_id);
        expect(response.body.merchant_details).to.not.equal(merchant_details);
      });
    });
  }
);

/**
 * Creates a business profile and stores the resulting profile_id in globalState.
 * @param {Object} createBusinessProfile - The business profile creation request body
 * @param {Object} globalState - The global state object
 * @param {string} [profilePrefix="profile"] - Prefix used to namespace the stored profile ID in globalState (e.g. "webhookConfigProfile" stores as globalState.set("webhookConfigProfileId", ...)). Defaults to "profile" for backward compatibility.
 * @param {number} [expectedStatus=200] - Expected HTTP status code (400 for malformed values, 422 for semantic validation errors).
 */
Cypress.Commands.add(
  "createBusinessProfileTest",
  (
    createBusinessProfile,
    globalState,
    profilePrefix = "profile",
    expectedStatus = 200
  ) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const connectorId = globalState.get("connectorId");
    const merchantId = globalState.get("merchantId");
    const url = `${baseUrl}/account/${merchantId}/business_profile`;

    if (expectedStatus === 200) {
      const profileName = `${profilePrefix}_${RequestBodyUtils.generateRandomString(connectorId)}`;
      createBusinessProfile.profile_name = profileName;
    }

    cy.request({
      method: "POST",
      url: url,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body: createBusinessProfile,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        // Validate response when success is expected otherwise assert the expected status
        if (expectedStatus === 200) {
          if (response.status === 200) {
            globalState.set(`${profilePrefix}Id`, response.body.profile_id);
            expect(response.body.profile_id).to.not.to.be.null;
            if (createBusinessProfile.webhook_details) {
              const reqWebhook = createBusinessProfile.webhook_details;
              const respWebhook = response.body.webhook_details;
              expect(respWebhook).to.not.be.undefined;
              expectWebhookStatusMembers(respWebhook, reqWebhook);
              if (reqWebhook.payment_failed_enabled !== undefined) {
                expect(respWebhook.payment_failed_enabled).to.equal(
                  reqWebhook.payment_failed_enabled
                );
              }
            }
          } else {
            throw new Error(
              `Business Profile call failed ${response.body.error.message}`
            );
          }
        } else {
          expect(response.status).to.equal(expectedStatus);
          expect(response.body.error).to.exist;
        }
      });
    });
  }
);

Cypress.Commands.add(
  "pollStatusCallTest",
  (pollId, data, globalState, usePublishableKey = true) => {
    const { Response: resData } = data || {};

    const apiKey = usePublishableKey
      ? globalState.get("publishableKey") || globalState.get("apiKey")
      : globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");

    cy.request({
      method: "GET",
      url: `${baseUrl}/poll/status/${pollId}`,
      headers: {
        "api-key": apiKey,
        "Content-Type": "application/json",
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (resData?.status) {
          expect(response.status, "status_code").to.equal(resData.status);
        }

        if (resData?.body) {
          for (const key in resData.body) {
            expect(response.body[key], [key]).to.deep.equal(resData.body[key]);
          }
        }

        if (response.status === 200 && response.body.poll_id) {
          expect(response.body.poll_id, "poll_id").to.equal(pollId);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "UpdateBusinessProfileTest",
  (
    updateBusinessProfileBody,
    is_connector_agnostic_mit_enabled,
    collect_billing_details_from_wallet_connector,
    collect_shipping_details_from_wallet_connector,
    always_collect_billing_details_from_wallet_connector,
    always_collect_shipping_details_from_wallet_connector,
    globalState,
    profilePrefix = "profile",
    use_billing_as_payment_method_billing = undefined
  ) => {
    updateBusinessProfileBody.is_connector_agnostic_mit_enabled =
      is_connector_agnostic_mit_enabled;
    updateBusinessProfileBody.collect_shipping_details_from_wallet_connector =
      collect_shipping_details_from_wallet_connector;
    updateBusinessProfileBody.collect_billing_details_from_wallet_connector =
      collect_billing_details_from_wallet_connector;
    updateBusinessProfileBody.always_collect_billing_details_from_wallet_connector =
      always_collect_billing_details_from_wallet_connector;
    updateBusinessProfileBody.always_collect_shipping_details_from_wallet_connector =
      always_collect_shipping_details_from_wallet_connector;
    if (typeof use_billing_as_payment_method_billing !== "undefined") {
      updateBusinessProfileBody.use_billing_as_payment_method_billing =
        use_billing_as_payment_method_billing;
    }

    const apiKey = globalState.get("apiKey");
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get(`${profilePrefix}Id`);

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body: updateBusinessProfileBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          globalState.set(
            "collectBillingDetails",
            response.body.collect_billing_details_from_wallet_connector
          );
          globalState.set(
            "collectShippingDetails",
            response.body.collect_shipping_details_from_wallet_connector
          );
          globalState.set(
            "alwaysCollectBillingDetails",
            response.body.always_collect_billing_details_from_wallet_connector
          );
          globalState.set(
            "alwaysCollectShippingDetails",
            response.body.always_collect_shipping_details_from_wallet_connector
          );
          globalState.set(
            "useBillingAsPaymentMethodBilling",
            response.body.use_billing_as_payment_method_billing
          );
          if (response.body.authentication_connector_details) {
            expect(
              response.body.authentication_connector_details
            ).to.have.property("authentication_connectors");
            globalState.set(
              "authConnectors",
              response.body.authentication_connector_details
                .authentication_connectors
            );
          }
          if (updateBusinessProfileBody.merchant_country_code) {
            expect(response.body.merchant_country_code).to.equal(
              updateBusinessProfileBody.merchant_country_code
            );
          }
          if (updateBusinessProfileBody.merchant_category_code) {
            expect(response.body.merchant_category_code).to.equal(
              updateBusinessProfileBody.merchant_category_code
            );
          }
          if (
            updateBusinessProfileBody.auto_fallback_capture_method !== undefined
          ) {
            expect(response.body.auto_fallback_capture_method).to.equal(
              updateBusinessProfileBody.auto_fallback_capture_method
            );
          }
          // Auto-retry specs rely on these flags being persisted on the
          // profile; assert them so a stale/rejected update fails at the
          // setup step instead of surfacing as a retry that never happened.
          if (
            typeof updateBusinessProfileBody.is_auto_retries_enabled !==
            "undefined"
          ) {
            expect(
              response.body.is_auto_retries_enabled,
              "is_auto_retries_enabled"
            ).to.equal(updateBusinessProfileBody.is_auto_retries_enabled);
          }
          if (
            typeof updateBusinessProfileBody.max_auto_retries_enabled !==
            "undefined"
          ) {
            expect(
              response.body.max_auto_retries_enabled,
              "max_auto_retries_enabled"
            ).to.equal(updateBusinessProfileBody.max_auto_retries_enabled);
          }
        } else {
          throw new Error(
            `Business Profile Update Failed: ${response.body.error?.message || response.status}`
          );
        }
      });
    });
  }
);
Cypress.Commands.add("verifyUrlParamExcluded", (paramName, message) => {
  cy.url().then((url) => {
    const urlParams = new URLSearchParams(new URL(url).search);
    expect(urlParams.has(paramName), paramName).to.be.false;
    cy.task("cli_log", message);
  });
});

Cypress.Commands.add("verifyUrlParamIncluded", (paramName, message) => {
  cy.url().then((url) => {
    const urlParams = new URLSearchParams(new URL(url).search);
    expect(urlParams.has(paramName), paramName).to.be.true;
    cy.task("cli_log", message);
  });
});

function maskValue(value) {
  if (value.length > 4) {
    return value.slice(0, 2) + "*".repeat(value.length - 4) + value.slice(-2);
  }
  return "*".repeat(value.length);
}

Cypress.Commands.add(
  "updateBusinessProfileWebhookCustomHeadersTest",
  (
    webhookHeadersBody,
    globalState,
    profilePrefix = "profile",
    previousHeaderKeys = null
  ) => {
    const apiKey = globalState.get("apiKey");
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get(`${profilePrefix}Id`);
    expect(
      profileId,
      "profileId must be set in globalState before calling this command"
    ).to.not.be.undefined;

    return cy
      .request({
        method: "POST",
        url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}`,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": apiKey,
        },
        body: webhookHeadersBody,
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);
        expect(response.status).to.equal(200);
        const responseHeaders =
          response.body.outgoing_webhook_custom_http_headers;
        const requestHeaders =
          webhookHeadersBody.outgoing_webhook_custom_http_headers;

        if (Object.keys(requestHeaders).length === 0) {
          expect(responseHeaders ?? {}).to.deep.equal({});
        } else {
          expect(responseHeaders).to.not.be.undefined;
          for (const [key, value] of Object.entries(requestHeaders)) {
            const masked = maskValue(value);
            expect(responseHeaders).to.have.property(key, masked);
          }
          if (previousHeaderKeys) {
            previousHeaderKeys.forEach((key) => {
              expect(responseHeaders).to.not.have.property(key);
            });
          }
        }
        globalState.set("lastResponseHeaders", responseHeaders);
      });
  }
);

/**
 * Updates a business profile's webhook configuration and asserts the response echoes the requested webhook_details.
 *
 * This command is separate from UpdateBusinessProfileTest because it performs
 * specialized webhook_details assertions (payment_statuses_enabled,
 * refund_statuses_enabled, payout_statuses_enabled, payment_failed_enabled)
 * that would clutter the general-purpose update command which handles wallet
 * connector config fields. Consolidating would require adding conditional
 * assertion branches for unrelated config domains.
 *
 * @param {Object} webhookConfigBody - The webhook config update request body (must contain a webhook_details object)
 * @param {Object} globalState - The global state object
 * @param {string} [profilePrefix="profile"] - Prefix used to resolve the profile ID from globalState (e.g. "webhookConfigProfile" resolves to globalState.get("webhookConfigProfileId")). Defaults to "profile" for backward compatibility.
 */
Cypress.Commands.add(
  "updateBusinessProfileWebhookConfigTest",
  (webhookConfigBody, globalState, profilePrefix = "profile") => {
    const apiKey = globalState.get("apiKey");
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get(`${profilePrefix}Id`);
    expect(
      profileId,
      "profileId must be set in globalState before calling this command"
    ).to.not.be.undefined;

    return cy
      .request({
        method: "POST",
        url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}`,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": apiKey,
        },
        body: webhookConfigBody,
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);
        expect(response.status).to.equal(200);
        const webhookDetails = response.body.webhook_details;
        expect(webhookDetails).to.not.be.undefined;
        expectWebhookStatusMembers(
          webhookDetails,
          webhookConfigBody.webhook_details
        );
        if (
          webhookConfigBody.webhook_details.payment_failed_enabled !== undefined
        ) {
          expect(webhookDetails.payment_failed_enabled).to.equal(
            webhookConfigBody.webhook_details.payment_failed_enabled
          );
        }
      });
  }
);

/**
 * Registers a webhook URL and event configuration for a connector and asserts the configured response.
 * @param {Object} data - Connector config entry containing Request and Response (with optional Configs for DELAY/CONNECTOR_CREDENTIAL/TRIGGER_SKIP)
 * @param {Object} globalState - The global state object
 */
Cypress.Commands.add("registerConnectorWebhookTest", (data, globalState) => {
  const {
    Configs: configs = {},
    Request: reqData,
    Response: resData,
  } = data || {};

  const configInfo = execConfig(validateConfig(configs));
  const apiKey = globalState.get("apiKey");
  const merchantId = globalState.get("merchantId");
  const merchantConnectorId = globalState.get(
    `${configInfo.merchantConnectorPrefix}Id`
  );
  expect(
    merchantConnectorId,
    "merchantConnectorId must be set in globalState before calling this command"
  ).to.not.be.undefined;

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/account/${merchantId}/connectors/webhooks/${merchantConnectorId}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    body: reqData,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(resData.status);
      if (resData.body) {
        for (const key in resData.body) {
          expect(response.body[key], [key]).to.deep.equal(resData.body[key]);
        }
      }
    });
  });
});

/**
 * Retrieves the list of webhooks registered for a connector and asserts the configured response.
 * @param {Object} data - Connector config entry containing Response (with optional Configs for DELAY/CONNECTOR_CREDENTIAL/TRIGGER_SKIP)
 * @param {Object} globalState - The global state object
 */
Cypress.Commands.add("retrieveConnectorWebhooksTest", (data, globalState) => {
  const { Configs: configs = {}, Response: resData } = data || {};

  const configInfo = execConfig(validateConfig(configs));
  const apiKey = globalState.get("apiKey");
  const merchantId = globalState.get("merchantId");
  const merchantConnectorId = globalState.get(
    `${configInfo.merchantConnectorPrefix}Id`
  );
  expect(
    merchantConnectorId,
    "merchantConnectorId must be set in globalState before calling this command"
  ).to.not.be.undefined;

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/account/${merchantId}/connectors/webhooks/${merchantConnectorId}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(resData.status);
      if (resData.body) {
        for (const key in resData.body) {
          expect(response.body[key], [key]).to.deep.equal(resData.body[key]);
        }
      }
    });
  });
});

// API Key API calls
Cypress.Commands.add("apiKeyCreateTest", (apiKeyCreateBody, globalState) => {
  // Define the necessary variables and constant

  const baseUrl = globalState.get("baseUrl");
  // We do not want to keep API Key forever,
  // so we set the expiry to tomorrow as new merchant accounts are created with every run
  const expiry = isoTimeTomorrow();
  const keyIdType = "key_id";
  const keyId = validateEnv(baseUrl, keyIdType);
  const merchantId = globalState.get("merchantId");
  const url = `${baseUrl}/api_keys/${merchantId}`;

  // Update request body
  apiKeyCreateBody.expiration = expiry;

  cy.request({
    method: "POST",
    url: url,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    body: apiKeyCreateBody,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body.merchant_id).to.equal(merchantId);
        expect(response.body.description).to.equal(
          apiKeyCreateBody.description
        );

        // API Key assertions are intentionally excluded to avoid being exposed in the logs
        expect(response.body).to.have.property(keyIdType).and.to.include(keyId)
          .and.to.not.be.empty;

        globalState.set("apiKeyId", response.body.key_id);
        globalState.set("apiKey", response.body.api_key);

        // PM_FLOW=modular: a carried-over customer of another merchant cannot
        // be used by this one, see ensureModularCustomerForMerchant
        if (isModularPmFlow(globalState)) {
          cy.ensureModularCustomerForMerchant(globalState);
        }

        cy.task("setGlobalState", globalState.data);
      } else {
        // to be updated
        throw new Error(
          `API Key create call failed with status ${response.status} and message: "${response.body.error.message}"`
        );
      }
    });
  });
});

Cypress.Commands.add("apiKeyUpdateCall", (apiKeyUpdateBody, globalState) => {
  const merchantId = globalState.get("merchantId");
  const apiKeyId = globalState.get("apiKeyId");
  // We do not want to keep API Key forever,
  // so we set the expiry to tomorrow as new merchant accounts are created with every run
  const expiry = isoTimeTomorrow();

  // Update request body
  apiKeyUpdateBody.expiration = expiry;

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/api_keys/${merchantId}/${apiKeyId}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    body: apiKeyUpdateBody,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body.name).to.equal("Updated API Key");
        expect(response.body.merchant_id).to.equal(merchantId);

        // API Key assertions are intentionally excluded to avoid being exposed in the logs
        expect(response.body.key_id).to.equal(apiKeyId);
      } else {
        // to be updated
        throw new Error(
          `API Key create call failed with status ${response.status} and message: "${response.body.error.message}"`
        );
      }
    });
  });
});

Cypress.Commands.add("apiKeyRetrieveCall", (globalState) => {
  const merchant_id = globalState.get("merchantId");
  const api_key_id = globalState.get("apiKeyId");

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/api_keys/${merchant_id}/${api_key_id}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body.name).to.equal("Updated API Key");
      expect(response.body.key_id).to.equal(api_key_id);
      expect(response.body.merchant_id).to.equal(merchant_id);
    });
  });
});

Cypress.Commands.add("apiKeyListCall", (globalState) => {
  const merchant_id = globalState.get("merchantId");
  const base_url = globalState.get("baseUrl");
  cy.request({
    method: "GET",
    url: `${base_url}/api_keys/${merchant_id}/list`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body).to.be.an("array").and.not.empty;
      for (const key in response.body) {
        expect(response.body[key]).to.have.property("name").and.not.empty;
        if (base_url.includes("sandbox") || base_url.includes("integ")) {
          expect(response.body[key]).to.have.property("key_id").include("snd_")
            .and.not.empty;
        } else if (
          base_url.includes("localhost") ||
          base_url.includes("host.docker.internal")
        ) {
          expect(response.body[key]).to.have.property("key_id").include("dev_")
            .and.not.empty;
        }
        expect(response.body[key].merchant_id).to.equal(merchant_id);
      }
    });
  });
});

Cypress.Commands.add("apiKeyDeleteCall", (globalState) => {
  const merchant_id = globalState.get("merchantId");
  const api_key_id = globalState.get("apiKeyId");

  cy.request({
    method: "DELETE",
    url: `${globalState.get("baseUrl")}/api_keys/${merchant_id}/${api_key_id}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body.merchant_id).to.equal(merchant_id);
      expect(response.body.key_id).to.equal(api_key_id);
      expect(response.body.revoked).to.equal(true);
    });
  });
});

Cypress.Commands.add(
  "createNamedConnectorCallTest",
  (
    connectorType,
    createConnectorBody,
    paymentMethodsEnabled,
    globalState,
    connectorName,
    connectorLabel,
    profilePrefix = "profile",
    mcaPrefix = "merchantConnector",
    frmPaymentMethod = "card"
  ) => {
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get(`${profilePrefix}Id`);

    createConnectorBody.profile_id = profileId;
    createConnectorBody.connector_type = connectorType;
    // Normalize to backend name (e.g. stripeconnect → stripe) for the API request
    createConnectorBody.connector_name =
      getOriginalConnectorName(connectorName);
    createConnectorBody.connector_label = connectorLabel;

    // For payment_vas (FRM) connectors, use frm_configs with payment_methods array inside
    if (connectorType === "payment_vas") {
      createConnectorBody.frm_configs = [
        {
          gateway: getOriginalConnectorName(globalState.get("connectorId")),
          payment_methods: [
            {
              payment_method: frmPaymentMethod,
              flow: "pre",
            },
          ],
        },
      ];
      delete createConnectorBody.payment_methods_enabled;
    } else {
      createConnectorBody.payment_methods_enabled = paymentMethodsEnabled;
    }

    // readFile is used to read the contents of the file and it always returns a promise ([Object Object]) due to its asynchronous nature
    // it is best to use then() to handle the response within the same block of code
    cy.readFile(globalState.get("connectorAuthFilePath")).then(
      (jsonContent) => {
        const { authDetails } = getValueByKey(
          JSON.stringify(jsonContent),
          connectorName
        );
        if (!authDetails) {
          throw new Error(
            `No credentials found for ${connectorName} in creds.json — skipping connector creation`
          );
        }
        createConnectorBody.connector_account_details =
          authDetails.connector_account_details;
        cy.request({
          method: "POST",
          url: `${globalState.get("baseUrl")}/account/${merchantId}/connectors`,
          headers: {
            "Content-Type": "application/json",
            Accept: "application/json",
            "api-key": globalState.get("apiKey"),
          },
          body: createConnectorBody,
          failOnStatusCode: false,
        }).then((response) => {
          logRequestId(response.headers["x-request-id"]);

          cy.wrap(response).then(() => {
            if (response.status === 200) {
              expect(getOriginalConnectorName(connectorName)).to.equal(
                response.body.connector_name
              );
              globalState.set(
                `${mcaPrefix}Id`,
                response.body.merchant_connector_id
              );
            } else {
              cy.task(
                "cli_log",
                "response status -> " + JSON.stringify(response.status)
              );

              throw new Error(
                `Connector Create Call Failed ${response.body.error.message}`
              );
            }
          });
        });
      }
    );
  }
);

Cypress.Commands.add(
  "createConnectorCallTest",
  (
    connectorType,
    createConnectorBody,
    payment_methods_enabled,
    globalState,
    profilePrefix = "profile",
    mcaPrefix = "merchantConnector",
    expectedStatus = 200
  ) => {
    const apiKey = globalState.get("apiKey");
    const base_url = globalState.get("baseUrl");
    const connector_id = globalState.get("connectorId");
    const merchant_id = globalState.get("merchantId");
    const profile_id = globalState.get(`${profilePrefix}Id`);
    const url = `${base_url}/account/${merchant_id}/connectors`;

    // Save the original connector ID before it gets overwritten
    // This is needed to retrieve the correct config (e.g., stripeconnect vs stripe)
    globalState.set("originalConnectorId", connector_id);

    // Use originalConnectorName variable for connector_name field (resolved via stripeconnect -> stripe mapping)
    const originalConnectorName = getOriginalConnectorName(connector_id);

    createConnectorBody.connector_type = connectorType;
    createConnectorBody.profile_id = profile_id;
    createConnectorBody.connector_name = originalConnectorName;
    createConnectorBody.payment_methods_enabled = payment_methods_enabled;

    // readFile is used to read the contents of the file and it always returns a promise ([Object Object]) due to its asynchronous nature
    // it is best to use then() to handle the response within the same block of code
    return cy
      .readFile(globalState.get("connectorAuthFilePath"))
      .then((jsonContent) => {
        const { authDetails, stateUpdate } = getValueByKey(
          JSON.stringify(jsonContent),
          connector_id,
          extractIntegerAtEnd(profilePrefix)
        );

        if (stateUpdate) {
          globalState.set(
            "MULTIPLE_CONNECTORS",
            stateUpdate.MULTIPLE_CONNECTORS
          );
        }

        createConnectorBody.connector_account_details =
          authDetails.connector_account_details;

        if (authDetails && authDetails.metadata) {
          createConnectorBody.metadata = {
            ...createConnectorBody.metadata, // Preserve existing metadata fields
            ...authDetails.metadata, // Merge with authDetails.metadata
          };
        }

        if (authDetails && authDetails.additional_merchant_data) {
          createConnectorBody.additional_merchant_data =
            authDetails.additional_merchant_data;
        }

        if (authDetails && authDetails.connector_webhook_details) {
          createConnectorBody.connector_webhook_details =
            authDetails.connector_webhook_details;
        }

        return cy
          .request({
            method: "POST",
            url: url,
            headers: {
              Accept: "application/json",
              "Content-Type": "application/json",
              "api-key": apiKey,
            },
            body: createConnectorBody,
            failOnStatusCode: false,
          })
          .then((response) => {
            logRequestId(response.headers["x-request-id"]);

            return cy.wrap(response).then(() => {
              // Validate response when success is expected otherwise assert the expected status
              if (expectedStatus === 200) {
                if (response.status === 200) {
                  expect(originalConnectorName).to.equal(
                    response.body.connector_name
                  );
                  globalState.set(
                    `${mcaPrefix}Id`,
                    response.body.merchant_connector_id
                  );
                } else {
                  cy.task(
                    "cli_log",
                    "response status -> " + JSON.stringify(response.status)
                  );
                  throw new Error(
                    `Connector Create Call Failed ${response.body.error.message}`
                  );
                }
              } else {
                expect(response.status).to.equal(expectedStatus);
              }
            });
          });
      });
  }
);

Cypress.Commands.add(
  "externalVaultConnectorCreateCallTest",
  (
    createConnectorBody,
    globalState,
    profilePrefix = "profile",
    mcaPrefix = "vaultConnector",
    expectedStatus = 200
  ) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get(`${profilePrefix}Id`);
    const url = `${baseUrl}/account/${merchantId}/connectors`;

    createConnectorBody.connector_type = "vault_processor";
    createConnectorBody.profile_id = profileId;

    cy.readFile(globalState.get("connectorAuthFilePath")).then(
      (jsonContent) => {
        const { authDetails } = getValueByKey(
          JSON.stringify(jsonContent),
          createConnectorBody.connector_name
        );

        if (authDetails && authDetails.connector_account_details) {
          createConnectorBody.connector_account_details =
            authDetails.connector_account_details;
        }

        if (authDetails && authDetails.metadata) {
          createConnectorBody.metadata = {
            ...createConnectorBody.metadata,
            ...authDetails.metadata,
          };
        }

        cy.request({
          method: "POST",
          url,
          headers: {
            Accept: "application/json",
            "Content-Type": "application/json",
            "api-key": apiKey,
          },
          body: createConnectorBody,
          failOnStatusCode: false,
        }).then((response) => {
          logRequestId(response.headers["x-request-id"]);

          cy.wrap(response).then(() => {
            if (expectedStatus === 200) {
              if (response.status === 200) {
                expect(response.body.connector_name).to.equal(
                  createConnectorBody.connector_name
                );
                expect(response.body.connector_type).to.equal(
                  "vault_processor"
                );
                expect(response.body).to.have.property("merchant_connector_id")
                  .and.to.not.be.empty;
                globalState.set(
                  `${mcaPrefix}Id`,
                  response.body.merchant_connector_id
                );
              } else {
                cy.task(
                  "cli_log",
                  "response status -> " + JSON.stringify(response.status)
                );
                throw new Error(
                  `External Vault Connector Create Call Failed ${response.body.error.message}`
                );
              }
            } else {
              expect(response.status).to.equal(expectedStatus);
            }
          });
        });
      }
    );
  }
);

Cypress.Commands.add(
  "createAuthenticationProcessorConnectorTest",
  (
    createConnectorBody,
    globalState,
    profilePrefix = "profile",
    mcaPrefix = "authProcessorConnector",
    expectedStatus = 200
  ) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get(`${profilePrefix}Id`);
    const url = `${baseUrl}/account/${merchantId}/connectors`;

    if (!profileId) {
      throw new Error(
        `createAuthenticationProcessorConnectorTest: profile_id is not available in globalState (key: ${profilePrefix}Id). Ensure the AccountCreate prereq has completed successfully.`
      );
    }

    createConnectorBody.connector_type = "authentication_processor";
    createConnectorBody.profile_id = profileId;

    cy.readFile(globalState.get("connectorAuthFilePath")).then(
      (jsonContent) => {
        const { authDetails } = getValueByKey(
          JSON.stringify(jsonContent),
          createConnectorBody.connector_name
        );

        if (authDetails && authDetails.connector_account_details) {
          createConnectorBody.connector_account_details =
            authDetails.connector_account_details;
        }

        if (authDetails && authDetails.metadata) {
          createConnectorBody.metadata = {
            ...createConnectorBody.metadata,
            ...authDetails.metadata,
          };
        }

        cy.request({
          method: "POST",
          url,
          headers: {
            Accept: "application/json",
            "Content-Type": "application/json",
            "api-key": apiKey,
          },
          body: createConnectorBody,
          failOnStatusCode: false,
        }).then((response) => {
          logRequestId(response.headers["x-request-id"]);

          cy.wrap(response).then(() => {
            if (expectedStatus === 200) {
              if (response.status === 200) {
                expect(response.body.connector_name).to.equal(
                  createConnectorBody.connector_name
                );
                expect(response.body.connector_type).to.equal(
                  "authentication_processor"
                );
                expect(response.body).to.have.property("merchant_connector_id")
                  .and.to.not.be.empty;
                globalState.set(
                  `${mcaPrefix}Id`,
                  response.body.merchant_connector_id
                );
              } else {
                cy.task(
                  "cli_log",
                  "response status -> " + JSON.stringify(response.status)
                );
                throw new Error(
                  `Authentication Processor Connector Create Call Failed ${response.body.error.message}`
                );
              }
            } else {
              expect(response.status).to.equal(expectedStatus);
            }
          });
        });
      }
    );
  }
);

Cypress.Commands.add(
  "threeDSAuthenticationCallTest",
  (requestBody, data, globalState) => {
    const { Request: reqData, Response: resData } = data || {};
    const paymentId = globalState.get("paymentID");
    const publishableKey = globalState.get("publishableKey");

    const body = { ...requestBody };
    for (const key in reqData) {
      body[key] = reqData[key];
    }
    body.client_secret = globalState.get("clientSecret");

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentId}/3ds/authentication`,
      headers: {
        "Content-Type": "application/json",
        "api-key": publishableKey,
      },
      body: body,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.eq(resData.status);
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          if (response.body.three_ds_data) {
            globalState.set("threeDsData", response.body.three_ds_data);
          }
          for (const key in resData.body) {
            if (
              typeof resData.body[key] === "object" &&
              resData.body[key] !== null
            ) {
              expect(
                response.body[key],
                `Expected ${key} to deep equal`
              ).to.deep.eq(resData.body[key]);
            } else {
              expect(resData.body[key]).to.equal(
                response.body[key],
                `Expected ${resData.body[key]} but got ${response.body[key]}`
              );
            }
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "authorizeViaThreeDsAuthorizeUrlTest",
  (data, globalState) => {
    const { Response: resData } = data || {};
    const threeDsData = globalState.get("threeDsData");
    const authorizeUrl = threeDsData?.three_ds_authorize_url;

    if (!authorizeUrl) {
      throw new Error(
        "three_ds_authorize_url not found in globalState. Ensure the confirm call returned next_action.three_ds_data."
      );
    }

    cy.request({
      method: "POST",
      url: authorizeUrl,
      headers: {
        "Content-Type": "application/x-www-form-urlencoded",
      },
      body: {},
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          if (resData && resData.body && Object.keys(resData.body).length > 0) {
            const paymentId = globalState.get("paymentID");
            cy.request({
              method: "GET",
              url: `${globalState.get("baseUrl")}/payments/${paymentId}?force_sync=true`,
              headers: {
                "Content-Type": "application/json",
                "api-key": globalState.get("apiKey"),
              },
              failOnStatusCode: false,
            }).then((retrieveResponse) => {
              logRequestId(retrieveResponse.headers["x-request-id"]);
              for (const key in resData.body) {
                if (
                  typeof resData.body[key] === "object" &&
                  resData.body[key] !== null
                ) {
                  expect(
                    retrieveResponse.body[key],
                    `Expected ${key} to deep equal`
                  ).to.deep.eq(resData.body[key]);
                } else {
                  expect(resData.body[key]).to.equal(
                    retrieveResponse.body[key],
                    `Expected ${resData.body[key]} but got ${retrieveResponse.body[key]}`
                  );
                }
              }
            });
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "createPayoutConnectorCallTest",
  (connectorType, createConnectorBody, globalState) => {
    const merchantId = globalState.get("merchantId");
    const connectorName = globalState.get("connectorId");
    createConnectorBody.connector_type = connectorType;
    createConnectorBody.connector_name = connectorName;
    createConnectorBody.connector_type = "payout_processor";
    createConnectorBody.profile_id = globalState.get("profileId");

    if (connectorName === "truelayer") {
      createConnectorBody.test_mode = false;
    }

    // readFile is used to read the contents of the file and it always returns a promise ([Object Object]) due to its asynchronous nature
    // it is best to use then() to handle the response within the same block of code
    cy.readFile(globalState.get("connectorAuthFilePath")).then(
      (jsonContent) => {
        const authFileContent = JSON.stringify(jsonContent);
        let { authDetails } = getValueByKey(
          authFileContent,
          `${connectorName}_payout`
        );

        if (
          (connectorName === "truelayer" ||
            connectorName === "trustly" ||
            connectorName === "paypal") &&
          authDetails === null
        ) {
          const { authDetails: paymentAuthDetails } = getValueByKey(
            authFileContent,
            connectorName
          );

          if (paymentAuthDetails !== null) {
            authDetails = paymentAuthDetails;
          }
        }

        // If the connector does not have payout connector creds in creds file, set payoutsExecution to false
        if (authDetails === null) {
          globalState.set("payoutsExecution", false);
          return false;
        } else {
          globalState.set("payoutsExecution", true);
        }

        createConnectorBody.connector_account_details =
          authDetails.connector_account_details;

        if (authDetails.connector_webhook_details) {
          createConnectorBody.connector_webhook_details =
            authDetails.connector_webhook_details;
        }

        // Stash sensitive payout bank transfer details (if any) so payout
        // create/confirm commands can inject them at runtime instead of
        // keeping them in committed connector configs
        if (authDetails.payout_bank_transfer) {
          globalState.set(
            "payoutBankTransferDetails",
            authDetails.payout_bank_transfer
          );
        }

        if (authDetails && authDetails.metadata) {
          createConnectorBody.metadata = {
            ...createConnectorBody.metadata, // Preserve existing metadata fields
            ...authDetails.metadata, // Merge with authDetails.metadata
          };
        }

        cy.request({
          method: "POST",
          url: `${globalState.get("baseUrl")}/account/${merchantId}/connectors`,
          headers: {
            Accept: "application/json",
            "Content-Type": "application/json",
            "api-key": globalState.get("apiKey"),
          },
          body: createConnectorBody,
          failOnStatusCode: false,
        }).then((response) => {
          logRequestId(response.headers["x-request-id"]);

          cy.wrap(response).then(() => {
            if (response.status === 200) {
              expect(globalState.get("connectorId")).to.equal(
                response.body.connector_name
              );
              globalState.set(
                "merchantConnectorId",
                response.body.merchant_connector_id
              );
            } else {
              cy.task(
                "cli_log",
                "response status -> " + JSON.stringify(response.status)
              );

              throw new Error(
                `Connector Create Call Failed ${response.body.error.message}`
              );
            }
          });
        });
      }
    );
  }
);

Cypress.Commands.add("connectorRetrieveCall", (globalState) => {
  const merchant_id = globalState.get("merchantId");
  // Prefer originalConnectorId (set before API overwrites connectorId), fall back to connectorId
  const connector_id = getOriginalConnectorId(globalState);
  // The backend always stores/returns the canonical connector name (e.g. "stripe" for "stripeconnect")
  const expected_connector_name = getOriginalConnectorName(connector_id);
  const merchant_connector_id = globalState.get("merchantConnectorId");

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/account/${merchant_id}/connectors/${merchant_connector_id}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
      "x-merchant-id": merchant_id,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body.connector_name).to.equal(expected_connector_name);
      expect(response.body.merchant_connector_id).to.equal(
        merchant_connector_id
      );
    });
  });
});

Cypress.Commands.add("connectorDeleteCall", (globalState) => {
  const merchant_id = globalState.get("merchantId");
  const merchant_connector_id = globalState.get("merchantConnectorId");

  cy.request({
    method: "DELETE",
    url: `${globalState.get("baseUrl")}/account/${merchant_id}/connectors/${merchant_connector_id}`,
    headers: {
      Accept: "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.body.merchant_id).to.equal(merchant_id);
      expect(response.body.merchant_connector_id).to.equal(
        merchant_connector_id
      );
      expect(response.body.deleted).to.equal(true);
    });
  });
});

Cypress.Commands.add("setFrmRoutingAlgorithm", (body, globalState) => {
  const merchantId = globalState.get("merchantId");
  const baseUrl = globalState.get("baseUrl");

  body.merchant_id = merchantId;

  cy.request({
    method: "POST",
    url: `${baseUrl}/accounts/${merchantId}`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    body: body,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.task(
      "cli_log",
      "Set frm_routing_algorithm status: " +
        response.status +
        " body: " +
        JSON.stringify(response.body)
    );
    expect(
      [200, 400],
      "frm_routing_algorithm update should return 200 (success) or 400 (already set)"
    ).to.include(response.status);
  });
});

Cypress.Commands.add(
  "setProfileFrmRoutingAlgorithm",
  (frmRoutingAlgorithm, globalState) => {
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get("profileId");

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}`,
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "api-key": globalState.get("apiKey"),
      },
      body: { frm_routing_algorithm: frmRoutingAlgorithm },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status, "business profile update status").to.equal(200);
        expect(
          response.body.frm_routing_algorithm,
          "profile frm_routing_algorithm"
        ).to.deep.equal(frmRoutingAlgorithm);
      });
    });
  }
);
// Overwrites the FRM connector's account details with an invalid api_key, to
// force the FRM connector itself to fail (4xx) - used to test
// fail_open/fail_closed behavior when pre-FRM is unreachable.
Cypress.Commands.add("breakFrmConnectorCredentials", (globalState) => {
  const mcaUrl = `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/connectors/${globalState.get("frmConnectorId")}`;

  return cy
    .request({
      method: "POST",
      url: mcaUrl,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      body: {
        connector_type: "payment_vas",
        connector_account_details: {
          auth_type: "HeaderKey",
          api_key: "invalid_key_to_force_frm_failure",
        },
      },
    })
    .then((response) => {
      logRequestId(response.headers["x-request-id"]);
      expect(response.status).to.equal(200);
      return cy.wrap(response);
    });
});

Cypress.Commands.add("deleteFrmConnector", (globalState) => {
  const frmMcaId = globalState.get("frmConnectorId");

  if (!frmMcaId) {
    cy.task("cli_log", "No frmConnectorId found, skipping delete");
    return;
  }

  const merchantId = globalState.get("merchantId");
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "DELETE",
    url: `${baseUrl}/account/${merchantId}/connectors/${frmMcaId}`,
    headers: {
      Accept: "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);
    cy.task(
      "cli_log",
      "FRM Signifyd connector delete status: " + response.status
    );
  });
});

// Points the profile at the surcharge connector. calculate_external_surcharge
// resolves the surcharge connector only from business_profile
// .surcharge_connector_details; if it is unset, surcharge_details silently comes
// back None even with an active surcharge_processor connector.
Cypress.Commands.add("linkSurchargeConnectorToProfile", (globalState) => {
  const merchantId = globalState.get("merchantId");
  const profileId = globalState.get("profileId");
  const surchargeConnectorId = globalState.get("surchargeConnectorId");

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: {
      surcharge_connector_details: {
        surcharge_connector_id: surchargeConnectorId,
      },
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(
          response.body.surcharge_connector_details.surcharge_connector_id,
          "surcharge_details.surcharge_connector_id"
        ).to.equal(surchargeConnectorId);
      } else {
        throw new Error(
          `Link Surcharge Connector To Profile Failed: ${response.body.error?.message || response.status}`
        );
      }
    });
  });
});

// Clears the profile's surcharge connector. A profile that points at one makes
// every off-session (MIT) payment on it calculate a surcharge, so the surcharge
// specs unlink it when they finish.
Cypress.Commands.add("unlinkSurchargeConnectorFromProfile", (globalState) => {
  const merchantId = globalState.get("merchantId");
  const profileId = globalState.get("profileId");

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: {
      surcharge_connector_details: {
        surcharge_connector_id: null,
      },
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(
          response.body.surcharge_connector_details?.surcharge_connector_id ??
            null,
          "surcharge_connector_details.surcharge_connector_id"
        ).to.be.null;
      } else {
        throw new Error(
          `Unlink Surcharge Connector From Profile Failed: ${response.body.error?.message || response.status}`
        );
      }
    });
  });
});

// Yields whether creds.json has an entry for the connector.
Cypress.Commands.add(
  "connectorCredentialsAvailable",
  (connectorName, globalState) => {
    cy.readFile(globalState.get("connectorAuthFilePath")).then(
      (jsonContent) => {
        const { authDetails } = getValueByKey(
          JSON.stringify(jsonContent),
          connectorName
        );
        return Boolean(authDetails);
      }
    );
  }
);

Cypress.Commands.add(
  "connectorUpdateCall",
  (connectorType, updateConnectorBody, globalState) => {
    const api_key = globalState.get("apiKey");
    const base_url = globalState.get("baseUrl");
    // Use originalConnectorId (preserved before API overwrites connectorId) with fallback
    const connector_id = getOriginalConnectorId(globalState);
    // Normalize to backend name (e.g. stripeconnect → stripe) for assertions
    const expected_connector_name = getOriginalConnectorName(connector_id);
    const merchant_id = globalState.get("merchantId");
    const merchant_connector_id = globalState.get("merchantConnectorId");
    const connectorLabel = `updated_${RequestBodyUtils.generateRandomString(connector_id)}`;
    const url = `${base_url}/account/${merchant_id}/connectors/${merchant_connector_id}`;

    updateConnectorBody.connector_type = connectorType;
    updateConnectorBody.connector_label = connectorLabel;

    cy.readFile(globalState.get("connectorAuthFilePath")).then(
      (jsonContent) => {
        const { authDetails } = getValueByKey(
          JSON.stringify(jsonContent),
          connector_id
        );
        if (authDetails && authDetails.metadata) {
          updateConnectorBody.metadata = {
            ...updateConnectorBody.metadata, // Preserve existing metadata
            ...authDetails.metadata,
          };
        }
        cy.request({
          method: "POST",
          url: url,
          headers: {
            Accept: "application/json",
            "Content-Type": "application/json",
            "api-key": api_key,
            "x-merchant-id": merchant_id,
          },
          body: updateConnectorBody,
          failOnStatusCode: false,
        }).then((response) => {
          logRequestId(response.headers["x-request-id"]);
          cy.wrap(response).then(() => {
            expect(response.headers["content-type"]).to.include(
              "application/json"
            );
            expect(response.body.connector_name).to.equal(
              expected_connector_name
            );
            expect(response.body.merchant_connector_id).to.equal(
              merchant_connector_id
            );
            expect(response.body.connector_label).to.equal(connectorLabel);
          });
        });
      }
    );
  }
);

// Generic function to list all connectors
Cypress.Commands.add("connectorListByMid", (globalState) => {
  const merchant_id = globalState.get("merchantId");
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/account/${merchant_id}/connectors`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
      "X-Merchant-Id": merchant_id,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body).to.be.an("array").and.not.empty;
      response.body.forEach((item) => {
        expect(item).to.not.have.property("metadata");
        expect(item).to.not.have.property("additional_merchant_data");
        expect(item).to.not.have.property("connector_wallets_details");
      });
    });
  });
});

Cypress.Commands.add(
  "createCustomerCallTest",
  (customerCreateBody, globalState, data = null) => {
    // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
    if (isModularPmFlow(globalState)) {
      return cy.modularCreateCustomerCallTest(
        customerCreateBody,
        globalState,
        data
      );
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/customers`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      body: customerCreateBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          globalState.set("customerId", response.body.customer_id);

          expect(response.body.customer_id, "customer_id").to.not.be.empty;
          expect(customerCreateBody.email, "email").to.equal(
            response.body.email
          );
          expect(customerCreateBody.name, "name").to.equal(response.body.name);
          expect(customerCreateBody.phone, "phone").to.equal(
            response.body.phone
          );
          expect(customerCreateBody.metadata, "metadata").to.deep.equal(
            response.body.metadata
          );
          expect(customerCreateBody.address, "address").to.deep.equal(
            response.body.address
          );
          expect(
            customerCreateBody.phone_country_code,
            "phone_country_code"
          ).to.equal(response.body.phone_country_code);
        } else if (response.status === 400) {
          if (data?.Response?.body?.error) {
            const resData = data.Response;
            expect(response.status, "response status").to.equal(resData.status);
            expect(response.body.error.type, "error type").to.equal(
              resData.body.error.type
            );
            expect(response.body.error.message, "error message").to.equal(
              resData.body.error.message
            );
            expect(response.body.error.code, "error code").to.equal(
              resData.body.error.code
            );
          } else if (response.body.error.message.includes("already exists")) {
            expect(response.body.error.code).to.equal("IR_12");
            expect(response.body.error.message).to.equal(
              "Customer with the given `customer_id` already exists"
            );
          }
        } else {
          throw new Error(
            `Customer Create Call Failed with status ${response.status}: ${JSON.stringify(response.body)}`
          );
        }
      });
    });
  }
);

// NOTE: The following `customerListCall` command tests the OLD `/customers/list` endpoint.
// A new API `/api/customers/list_with_count` has been introduced to include pagination
// and total count in the response.
//
// Once the new endpoint is stable and fully rolled out in production,
// this old endpoint and related test (`customerListCall`) will be deprecated and removed.

// OLD customer list (to be deprecated later)

Cypress.Commands.add("customerListCall", (globalState) => {
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/customers/list`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      for (const key in response.body) {
        expect(response.body[key]).to.not.be.empty;
      }
    });
  });
});

// NEW customer list (with count and pagination)

Cypress.Commands.add(
  "customerListWithCountCallTest",
  (globalState, limit = 20, offset = 0) => {
    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/customers/list_with_count?limit=${limit}&offset=${offset}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.eq(200);
        expect(response.body).to.have.property("data");
        expect(response.body).to.have.property("total_count");

        const actualDataLength = response.body.data.length;
        const totalCount = response.body.total_count;

        // Validate total_count is a number
        expect(totalCount).to.be.a("number");

        // Data length should never exceed the requested limit
        expect(actualDataLength).to.be.at.most(
          limit,
          `Data length (${actualDataLength}) should not exceed limit (${limit})`
        );

        // If offset is within range, validate data length expectations
        if (offset < totalCount) {
          const remainingRecords = totalCount - offset;
          const expectedDataLength = Math.min(limit, remainingRecords);
          expect(actualDataLength).to.equal(
            expectedDataLength,
            `Expected ${expectedDataLength} records but got ${actualDataLength} (total: ${totalCount}, offset: ${offset}, limit: ${limit})`
          );
        } else {
          // If offset >= total_count, data should be empty
          expect(actualDataLength).to.equal(
            0,
            `When offset (${offset}) >= total_count (${totalCount}), data should be empty`
          );
        }
      });
    });
  }
);

Cypress.Commands.add(
  "customerRetrieveCall",
  (globalState, expectedStatus = 200) => {
    // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
    if (isModularPmFlow(globalState)) {
      return cy.modularCustomerRetrieveCall(globalState, expectedStatus);
    }

    const customer_id = globalState.get("customerId");

    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/customers/${customer_id}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);

        if (expectedStatus === 200) {
          expect(response.body.customer_id).to.equal(customer_id).and.not.be
            .empty;
        }
      });
    });
  }
);

Cypress.Commands.add(
  "customerUpdateCall",
  (customerUpdateBody, globalState) => {
    // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
    if (isModularPmFlow(globalState)) {
      return cy.modularCustomerUpdateCall(customerUpdateBody, globalState);
    }

    const customer_id = globalState.get("customerId");

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/customers/${customer_id}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      body: customerUpdateBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.body.customer_id).to.equal(customer_id);
      });
    });
  }
);

Cypress.Commands.add("customerDeleteCall", (globalState) => {
  // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
  if (isModularPmFlow(globalState)) {
    return cy.modularCustomerDeleteCall(globalState);
  }

  const customer_id = globalState.get("customerId");

  cy.request({
    method: "DELETE",
    url: `${globalState.get("baseUrl")}/customers/${customer_id}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.body.customer_id).to.equal(customer_id).and.not.be.empty;
      expect(response.body.customer_deleted).to.equal(true);
      expect(response.body.address_deleted).to.equal(true);
      expect(response.body.payment_methods_deleted).to.equal(true);
    });
  });
});

Cypress.Commands.add(
  "paymentMethodListTestLessThanEqualToOnePaymentMethod",
  (resData, globalState) => {
    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/account/payment_methods?client_secret=${globalState.get("clientSecret")}`,
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          expect(response.body).to.have.property("currency");
          if (resData["payment_methods"].length == 1) {
            function getPaymentMethodType(obj) {
              return obj["payment_methods"][0]["payment_method_types"][0][
                "payment_method_type"
              ];
            }
            expect(getPaymentMethodType(resData)).to.equal(
              getPaymentMethodType(response.body)
            );
          } else {
            expect(0).to.equal(response.body["payment_methods"].length);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "paymentMethodListTestWithRequiredFields",
  (data, globalState) => {
    const apiKey = globalState.get("publishableKey");
    const baseUrl = globalState.get("baseUrl");
    const clientSecret = globalState.get("clientSecret");
    const url = `${baseUrl}/account/payment_methods?client_secret=${clientSecret}`;

    cy.request({
      method: "GET",
      url: url,
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          const responsePaymentMethods = response.body["payment_methods"];
          const responseRequiredFields =
            responsePaymentMethods[0]["payment_method_types"][0][
              "required_fields"
            ];

          const expectedRequiredFields =
            data["payment_methods"][0]["payment_method_types"][0][
              "required_fields"
            ];

          Object.keys(expectedRequiredFields).forEach((key) => {
            const expectedField = expectedRequiredFields[key];
            const responseField = responseRequiredFields[key];

            expect(responseField).to.exist;
            expect(responseField.required_field).to.equal(
              expectedField.required_field
            );
            expect(responseField.display_name).to.equal(
              expectedField.display_name
            );
            expect(responseField.field_type).to.deep.equal(
              expectedField.field_type
            );
            expect(responseField.value).to.equal(expectedField.value);
          });
        } else {
          throw new Error(
            `List payment methods failed with status code "${response.status}" and error message "${response.body.error.message}"`
          );
        }
      });
    });
  }
);

Cypress.Commands.add(
  "paymentMethodListTestTwoConnectorsForOnePaymentMethodCredit",
  (resData, globalState) => {
    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/account/payment_methods?client_secret=${globalState.get("clientSecret")}`,
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          expect(response.body).to.have.property("currency");
          if (resData["payment_methods"].length > 0) {
            function getPaymentMethodType(obj) {
              return obj["payment_methods"][0]["payment_method_types"][0][
                "card_networks"
              ][0]["eligible_connectors"]
                .slice()
                .sort();
            }
            const config_payment_method_type = getPaymentMethodType(resData);
            const response_payment_method_type = getPaymentMethodType(
              response.body
            );
            for (let i = 0; i < response_payment_method_type.length; i++) {
              expect(config_payment_method_type[i]).to.equal(
                response_payment_method_type[i]
              );
            }
          } else {
            expect(0).to.equal(response.body["payment_methods"].length);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "sessionTokenCall",
  (sessionTokenBody, data, globalState) => {
    const {
      Request: reqData = {},
      Response: resData,
      Configs: configs,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task("cli_log", "TRIGGER_SKIP enabled, skipping sessionTokenCall");
      return;
    }

    sessionTokenBody.wallets = reqData.wallets || [];
    if ("payment_id" in reqData) {
      sessionTokenBody.payment_id = reqData.payment_id;
    } else {
      sessionTokenBody.payment_id = globalState.get("paymentID");
    }
    if ("client_secret" in reqData) {
      sessionTokenBody.client_secret = reqData.client_secret;
    } else {
      sessionTokenBody.client_secret = globalState.get("clientSecret");
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/session_tokens`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
        "x-merchant-domain": "hyperswitch - demo - store.netlify.app",
        "x-client-platform": "web",
      },
      body: sessionTokenBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          const expectedTokens = resData.body.session_token;
          const actualTokens = response.body.session_token;

          // Verifying length of array
          expect(actualTokens.length, "arrayLength").to.equal(
            expectedTokens.length
          );

          // Verify all keys in each session_token object
          expectedTokens.forEach((expectedToken, index) => {
            const actualToken = actualTokens[index];
            for (const key in expectedToken) {
              expect(actualToken[key], key).to.deep.equal(expectedToken[key]);
            }
          });
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("postSessionTokensCallTest", (data, globalState) => {
  const { Request: reqData = {}, Response: resData } = data || {};

  const paymentId = globalState.get("paymentID");
  const clientSecret = globalState.get("clientSecret");

  const body = {
    payment_id: paymentId,
    client_secret: clientSecret,
    payment_method_type: reqData.payment_method_type,
    payment_method: reqData.payment_method,
  };

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payments/${paymentId}/post_session_tokens`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": globalState.get("publishableKey"),
      "x-client-platform": "web",
    },
    body: body,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (resData?.body?.status) {
        expect(response.status).to.equal(resData.status || 200);
        expect(response.body.status).to.equal(resData.body.status);
        expect(response.body.payment_id).to.equal(paymentId);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add(
  "createPaymentIntentTest",
  (
    createPaymentBody,
    data,
    authentication_type,
    capture_method,
    globalState,
    connectedMerchantId,
    integrationTypeHeader
  ) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task(
        "cli_log",
        "TRIGGER_SKIP enabled, skipping createPaymentIntentTest"
      );
      return;
    }

    if (
      !createPaymentBody ||
      typeof createPaymentBody !== "object" ||
      !reqData.currency
    ) {
      throw new Error(
        "Invalid parameters provided to createPaymentIntentTest command"
      );
    }

    const configInfo = execConfig(validatedConfigs);
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    const body = JSON.parse(JSON.stringify(createPaymentBody));
    for (const key in reqData) {
      body[key] = reqData[key];
    }
    body.authentication_type = authentication_type;
    body.capture_method = capture_method;
    body.customer_id = globalState.get("customerId");
    body.profile_id = profile_id;

    const headers = {
      "Content-Type": "application/json",
      Accept: "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    if (integrationTypeHeader !== undefined) {
      headers["X-Integration-Type"] = integrationTypeHeader;
    }

    globalState.set("paymentAmount", body.amount);
    globalState.set("paymentCurrency", body.currency);
    globalState.set("captureMethod", capture_method);
    globalState.set("setupFutureUsage", body.setup_future_usage);
    // Clear stale next_action state from previous tests so that connectors
    // which complete synchronously (e.g. Adyen SEPA) don't pick up a stale
    // redirect URL from a prior test.
    globalState.set("nextActionUrl", null);
    globalState.set("nextActionType", null);
    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers,
      failOnStatusCode: false,
      body: body,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (resData.status === 200) {
          assertPaymentChannel(
            response,
            reqData,
            data?.skipPaymentChannelAssertion
          );
          expect(response.body).to.have.property("client_secret");
          const clientSecret = response.body.client_secret;
          globalState.set("clientSecret", clientSecret);
          globalState.set("paymentID", response.body.payment_id);
          if (response.body.sdk_authorization) {
            globalState.set(
              "sdkAuthorization",
              response.body.sdk_authorization
            );
          }
          globalState.set(
            "actualSetupFutureUsage",
            response.body.setup_future_usage
          );
          cy.log(clientSecret);
          for (const key in resData.body) {
            if (
              typeof resData.body[key] === "object" &&
              resData.body[key] !== null
            ) {
              expect(
                response.body[key],
                `Expected ${key} to deep equal`
              ).to.deep.eq(resData.body[key]);
            } else {
              expect(resData.body[key]).to.equal(
                response.body[key],
                `Expected ${resData.body[key]} but got ${response.body[key]}`
              );
            }
          }
          expect(response.body.payment_id, "payment_id").to.not.be.null;
          expect(response.body.merchant_id, "merchant_id").to.not.be.null;
          expect(body.amount, "amount").to.equal(response.body.amount);
          expect(body.currency, "currency").to.equal(response.body.currency);
          expect(body.capture_method, "capture_method").to.equal(
            response.body.capture_method
          );
          expect(body.authentication_type, "authentication_type").to.equal(
            response.body.authentication_type
          );
          expect(body.description, "description").to.equal(
            response.body.description
          );
          expect(body.email, "email").to.equal(response.body.email);
          expect(body.email, "customer.email").to.equal(
            response.body.customer.email
          );
          if (body.customer_id !== undefined) {
            expect(body.customer_id, "customer.id").to.equal(
              response.body.customer.id
            );
          } else {
            expect(response.body.customer.id, "customer.id").to.be.null;
          }
          expect(body.metadata, "metadata").to.deep.equal(
            response.body.metadata
          );
          expect(
            body.setup_future_usage ?? null,
            "setup_future_usage"
          ).to.equal(response.body.setup_future_usage);
          // If 'shipping_cost' is not included in the request, the 'amount' in 'body' should match the 'amount_capturable' in the response.
          if (typeof body?.shipping_cost === "undefined") {
            expect(body.amount, "amount_capturable").to.equal(
              response.body.amount_capturable
            );
          } else {
            expect(
              body.amount + body.shipping_cost,
              "amount_capturable"
            ).to.equal(response.body.amount_capturable);
          }
          expect(response.body.amount_received, "amount_received").to.be.oneOf([
            0,
            null,
          ]);
          expect(response.body.connector, "connector").to.be.null;
          expect(body.capture_method, "capture_method").to.equal(
            response.body.capture_method
          );
          expect(response.body.payment_method, "payment_method").to.be.null;
          expect(response.body.payment_method_data, "payment_method_data").to.be
            .null;
          expect(response.body.merchant_connector_id, "merchant_connector_id")
            .to.be.null;
          expect(response.body.payment_method_id, "payment_method_id").to.be
            .null;
          expect(response.body.payment_method_id, "payment_method_status").to.be
            .null;
          expect(response.body.profile_id, "profile_id").to.not.be.null;
          if (typeof body.merchant_order_reference_id === "undefined") {
            expect(
              response.body.merchant_order_reference_id,
              "merchant_order_reference_id"
            ).to.be.null;
          } else {
            expect(
              response.body.merchant_order_reference_id,
              "merchant_order_reference_id"
            ).to.equal(body.merchant_order_reference_id);
          }
          expect(response.body.connector_mandate_id, "connector_mandate_id").to
            .be.null;

          validateErrorMessage(response, resData);
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("paymentMethodsCallTest", (globalState, data = null) => {
  const resData = data?.Response || data;
  const clientSecret = globalState.get("clientSecret");
  const paymentIntentID = clientSecret.split("_secret_")[0];

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/account/payment_methods?client_secret=${clientSecret}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("publishableKey"),
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");

      // Verify response against config data if provided (only check fields defined in config)
      if (resData?.body) {
        for (const key in resData.body) {
          expect(response.body[key], [key]).to.deep.equal(resData.body[key]);
        }
      }

      // Verify intent_data if provided in config (for installment tests)
      if (resData?.intent_data) {
        expect(response.body.intent_data, "intent_data").to.exist;
        for (const key in resData.intent_data) {
          expect(
            response.body.intent_data[key],
            `intent_data.${key}`
          ).to.deep.equal(resData.intent_data[key]);
        }
      }

      // Verify customer_acceptance_support for each listed payment method type
      if (resData?.customer_acceptance_support) {
        resData.customer_acceptance_support.forEach(
          ({ paymentMethod, paymentMethodType, expected }) => {
            const pmType = response.body.payment_methods
              .find((pm) => pm.payment_method === paymentMethod)
              ?.payment_method_types.find(
                (type) => type.payment_method_type === paymentMethodType
              );
            expect(pmType, `${paymentMethod}.${paymentMethodType}`).to.exist;
            expect(
              pmType.customer_acceptance_support,
              `${paymentMethod}.${paymentMethodType} customer_acceptance_support`
            ).to.equal(expected);
          }
        );
      }

      expect(response.body).to.have.property("redirect_url");
      expect(response.body).to.have.property("payment_methods");
      if (
        globalState.get("collectBillingDetails") === true ||
        globalState.get("alwaysCollectBillingDetails") === true
      ) {
        expect(
          response.body.collect_billing_details_from_wallets,
          "collectBillingDetailsFromWallets"
        ).to.be.true;
      } else
        expect(
          response.body.collect_billing_details_from_wallets,
          "collectBillingDetailsFromWallets"
        ).to.be.false;

      if (
        globalState.get("collectShippingDetails") === true ||
        globalState.get("alwaysCollectShippingDetails") === true
      ) {
        expect(
          response.body.collect_shipping_details_from_wallets,
          "collectShippingDetailsFromWallets"
        ).to.be.true;
      } else
        expect(
          response.body.collect_shipping_details_from_wallets,
          "collectShippingDetailsFromWallets"
        ).to.be.false;
      globalState.set("paymentID", paymentIntentID);
      cy.log(response);
    });
  });
});

Cypress.Commands.add("createPaymentMethodTest", (globalState, data) => {
  // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
  if (isModularPmFlow(globalState)) {
    return cy.modularCreatePaymentMethodTest(globalState, data);
  }

  const { Request: reqData, Response: resData } = data || {};

  reqData.customer_id = globalState.get("customerId");
  const merchant_id = globalState.get("merchantId");

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payment_methods`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: reqData,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.status === 200) {
        expect(response.body.client_secret, "client_secret").to.include(
          "_secret_"
        ).and.to.not.be.null;
        expect(response.body.payment_method_id, "payment_method_id").to.not.be
          .null;
        expect(response.body.merchant_id, "merchant_id").to.equal(merchant_id);
        expect(reqData.payment_method_type, "payment_method_type").to.equal(
          response.body.payment_method_type
        );
        expect(reqData.payment_method, "payment_method").to.equal(
          response.body.payment_method
        );
        expect(response.body.last_used_at, "last_used_at").to.not.be.null;
        expect(reqData.customer_id ?? null, "customer_id").to.equal(
          response.body.customer_id
        );
        globalState.set("paymentMethodId", response.body.payment_method_id);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add("deletePaymentMethodTest", (globalState) => {
  // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
  if (isModularPmFlow(globalState)) {
    return cy.modularDeletePaymentMethodTest(globalState);
  }

  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");
  const paymentMethodId = globalState.get("paymentMethodId");
  const url = `${baseUrl}/payment_methods/${paymentMethodId}`;

  cy.request({
    method: "DELETE",
    url: url,
    headers: {
      Accept: "application/json",
      "api-key": apiKey,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.status === 200) {
        expect(response.body.payment_method_id).to.equal(paymentMethodId);
        expect(response.body.deleted).to.be.true;
      } else if (response.status === 500 && baseUrl.includes("localhost")) {
        // delete payment method api endpoint requires tartarus (hyperswitch card vault) to be set up since it makes a call to the locker service to delete the payment method
        expect(response.body.error.code).to.include("HE_00");
        expect(response.body.error.message).to.include("Something went wrong");
      } else {
        throw new Error(
          `Payment Method Delete Call Failed with error message: ${response.body.error.message}`
        );
      }
    });
  });
});

Cypress.Commands.add("setDefaultPaymentMethodTest", (globalState) => {
  // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
  if (isModularPmFlow(globalState)) {
    return cy.modularSetDefaultPaymentMethodTest(globalState);
  }

  const payment_method_id = globalState.get("paymentMethodId");
  const customer_id = globalState.get("customerId");

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/customers/${customer_id}/payment_methods/${payment_method_id}/default`,
    headers: {
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.status === 200) {
        expect(response.body).to.have.property(
          "default_payment_method_id",
          payment_method_id
        );
        expect(response.body).to.have.property("customer_id", customer_id);
      } else if (response.status === 400) {
        expect(response.body.error.message).to.equal(
          "Payment Method is already set as default"
        );
      } else {
        defaultErrorHandler(response);
      }
    });
  });
});

Cypress.Commands.add(
  "confirmCallTest",
  (confirmBody, data, confirm, globalState, connectedMerchantId) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
      ExpectSurcharge: expectSurcharge,
    } = data || {};

    const apiKey = globalState.get("publishableKey");
    const baseUrl = globalState.get("baseUrl");
    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task("cli_log", "TRIGGER_SKIP enabled, skipping confirmCallTest");
      return;
    }

    const configInfo = execConfig(validatedConfigs);
    const merchantConnectorId = globalState.get(
      `${configInfo.merchantConnectorPrefix}Id`
    );
    const paymentIntentID = globalState.get("paymentID");
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);
    const url = `${baseUrl}/payments/${paymentIntentID}/confirm`;

    // SAFETY: Remove split_payments if it exists from previous test mutation
    if (confirmBody.split_payments) {
      delete confirmBody.split_payments;
    }

    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profileId;

    for (const key in reqData) {
      // Skip split_payments here - it will be added conditionally below
      if (key !== "split_payments") {
        confirmBody[key] = reqData[key];
      }
    }

    if (!reqData?.setup_future_usage && confirmBody.setup_future_usage) {
      delete confirmBody.setup_future_usage;
    }
    if (!reqData?.offer_details && confirmBody.offer_details) {
      delete confirmBody.offer_details;
    }
    if (
      confirmBody.offer_details?.offer_quote_ids?.includes(
        OFFER_QUOTE_ID_PLACEHOLDER
      )
    ) {
      const offerQuoteId = globalState.get("offerQuoteId");
      expect(offerQuoteId, "offerQuoteId").to.not.be.undefined;

      // Replace rather than mutate: offer_details is shared by reference with
      // the connector config, so mutating it would bake this payment's quote id
      // into the config and later payments would resend a stale id.
      confirmBody.offer_details = {
        ...confirmBody.offer_details,
        offer_quote_ids: [offerQuoteId],
      };
    }

    if (reqData?.split_payments && supportsSplitPayments(globalState)) {
      confirmBody.split_payments = reqData.split_payments;
    }

    injectHelcimTestCard(confirmBody, globalState);

    const headers = {
      "Content-Type": "application/json",
      "api-key": apiKey,
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "POST",
      url: url,
      headers: headers,
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      cy.wrap(response).then(() => {
        if (typeof response.body !== "string") {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
        }

        // Check if this is a blocklist / payment method blocking case
        const expectBlockedPayment = resData?.expectBlockedPayment || false;

        if (expectBlockedPayment && response.status === 200) {
          // Blocklist case: HTTP 200 with an error body instead of a success body
          expect(response.status, "status_code").to.equal(200);
          // Validate response body against expected values from config (Commons.js)
          for (const key in resData.body) {
            expect(resData.body[key], [key]).to.deep.equal(response.body[key]);
          }
        } else if (response.status === 200) {
          assertPaymentChannel(
            response,
            reqData,
            data?.skipPaymentChannelAssertion
          );
          if (expectSurcharge) {
            assertPaymentSurcharge(response.body, globalState, expectSurcharge);
          }
          if (response.body.next_action?.redirect_to_url) {
            globalState.set(
              "nextActionUrl",
              response.body.next_action.redirect_to_url
            );
          }
          globalState.set("paymentID", paymentIntentID);
          updateConnectorState(globalState, response.body.connector);
          globalState.set(
            "connectorTransactionID",
            response.body.connector_transaction_id
          );
          globalState.set(
            "networkTransactionId",
            response.body.network_transaction_id
          );
          const ntid = response.body.network_transaction_id;
          if (ntid !== undefined && ntid !== null) {
            expect(
              ntid,
              "network_transaction_id should not be empty when present"
            ).to.not.be.empty;
          }
          globalState.set("paymentIntentStatus", response.body.status);
          // Lets mitUsingPMId know whether the connector actually supports
          // mandates, or was silently downgraded to on_session. Mirrors the
          // same tracking done in citForMandatesCallTest, so MIT tests that
          // follow a plain confirmCallTest CIT (e.g. zero-auth PMID flows)
          // check the real response from this confirm instead of a stale or
          // unset value.
          globalState.set(
            "mandateSetupFutureUsage",
            response.body.setup_future_usage
          );
          // Compare connector with backend connector name (handles stripeconnect -> stripe mapping)
          const expectedConnector = getOriginalConnectorName(
            globalState.get("connectorId")
          );
          expect(response.body.connector, "connector").to.equal(
            expectedConnector
          );
          expect(paymentIntentID, "payment_id").to.equal(
            response.body.payment_id
          );
          expect(response.body.payment_method_data, "payment_method_data").to
            .not.be.empty;
          expect(merchantConnectorId, "connector_id").to.equal(
            response.body.merchant_connector_id
          );
          expect(response.body.customer, "customer").to.not.be.empty;
          expect(response.body.billing, "billing_address").to.not.be.empty;
          expect(response.body.profile_id, "profile_id").to.equal(profileId).and
            .to.not.be.null;

          validateErrorMessage(response, resData);

          if (response.body.capture_method === "automatic") {
            if (response.body.authentication_type === "three_ds") {
              if (response.body.next_action) {
                if (response.body.next_action.type === "invoke_ddc") {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("invoke_ddc");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.ddc_data.iframe_url
                  );
                } else if (
                  response.body.next_action.type === "redirect_inside_popup"
                ) {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("redirect_inside_popup");
                  expect(response.body.next_action).to.have.property(
                    "popup_url"
                  );
                  globalState.set("nextActionType", "redirect_inside_popup");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.popup_url
                  );
                } else {
                  expect(response.body)
                    .to.have.property("next_action")
                    .to.have.property("redirect_to_url");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                }
              }
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              // Handle pay later methods that require redirect (Affirm, Klarna, etc.)
              const nextAction = response.body.next_action;
              if (nextAction) {
                // Try multiple possible field names
                const redirectUrl =
                  nextAction.redirect_to_url ||
                  nextAction.url ||
                  nextAction.redirect_url;
                if (redirectUrl) {
                  globalState.set("nextActionUrl", redirectUrl);
                  globalState.set("nextActionType", "redirect_to_url");
                }
              }
              if (response.body.next_action) {
                expect(response.body)
                  .to.have.property("next_action")
                  .to.have.property("redirect_to_url");
                globalState.set(
                  "nextActionUrl",
                  response.body.next_action.redirect_to_url
                );
              }
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else if (
                  key === "payment_account_reference" ||
                  key === "network_transaction_link_id"
                ) {
                  // Connector-generated dynamic values (e.g. TLID, PAR) cannot be
                  // deep-compared; configs use a non-null placeholder ("dynamic_tlid",
                  // "dynamic_par") to assert the field is populated, and null to assert it is absent.
                  if (resData.body[key] === null) {
                    expect(response.body[key], [key]).to.be.null;
                  } else {
                    expect(response.body[key], [key]).to.be.a("string").and.not
                      .be.empty;
                  }
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
                if (
                  response.body.setup_future_usage === "off_session" &&
                  response.body.status === "succeeded" &&
                  globalState.get("connectorId") !== "tsys_transit"
                ) {
                  expect(
                    response.body.connector_mandate_id,
                    "connector_mandate_id"
                  ).to.not.be.null;
                }
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else if (
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.authentication_type === "three_ds") {
              if (response.body.next_action) {
                if (response.body.next_action.type === "invoke_ddc") {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("invoke_ddc");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.ddc_data.iframe_url
                  );
                } else if (
                  response.body.next_action.type === "redirect_inside_popup"
                ) {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("redirect_inside_popup");
                  expect(response.body.next_action).to.have.property(
                    "popup_url"
                  );
                  globalState.set("nextActionType", "redirect_inside_popup");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.popup_url
                  );
                } else {
                  expect(response.body.next_action).to.have.property(
                    "redirect_to_url"
                  );
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                }
              }
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              // Handle pay later methods that require redirect (Affirm, Klarna, etc.)
              if (response.body.next_action) {
                expect(response.body)
                  .to.have.property("next_action")
                  .to.have.property("redirect_to_url");
                globalState.set(
                  "nextActionUrl",
                  response.body.next_action.redirect_to_url
                );
                globalState.set("nextActionType", "redirect_to_url");
              }
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else if (
                  key === "payment_account_reference" ||
                  key === "network_transaction_link_id"
                ) {
                  // Connector-generated dynamic values (e.g. TLID, PAR) cannot be
                  // deep-compared; configs use a non-null placeholder ("dynamic_tlid",
                  // "dynamic_par") to assert the field is populated, and null to assert it is absent.
                  if (resData.body[key] === null) {
                    expect(response.body[key], [key]).to.be.null;
                  } else {
                    expect(response.body[key], [key]).to.be.a("string").and.not
                      .be.empty;
                  }
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
                if (
                  response.body.setup_future_usage === "off_session" &&
                  response.body.status === "succeeded" &&
                  globalState.get("connectorId") !== "tsys_transit"
                ) {
                  expect(
                    response.body.connector_mandate_id,
                    "connector_mandate_id"
                  ).to.not.be.null;
                }
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "confirmCallAutoRetryTest",
  (confirmBody, data, confirm, globalState) => {
    const { Request: reqData = {}, Response: resData = {} } = data || {};

    const apiKey = globalState.get("publishableKey");
    const baseUrl = globalState.get("baseUrl");

    const paymentIntentID = globalState.get("paymentID");
    const profileId = globalState.get("profileId");

    const maxRetries = globalState.get("max_auto_retries_enabled");
    const primaryConnector = globalState.get("connectorId");
    const secondaryConnector = globalState.get("secondaryConnector");

    const url = `${baseUrl}/payments/${paymentIntentID}/confirm`;

    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profileId;

    for (const key in reqData) {
      confirmBody[key] = reqData[key];
    }

    cy.request({
      method: "POST",
      url,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      expect(response.headers["content-type"]).to.include("application/json");

      if (response.status === 200) {
        expect(paymentIntentID).to.equal(response.body.payment_id);

        if (maxRetries === 0) {
          // If retries are disabled, it MUST stay on the primary connector and FAIL
          expect(response.body.connector).to.equal(primaryConnector);
          expect(response.body.status).to.be.oneOf(["failed", "processing"]);
        } else {
          // If retries are enabled, it should have fallen back to the secondary connector
          expect(response.body.connector).to.equal(secondaryConnector);
        }

        globalState.set("paymentIntentStatus", response.body.status);
        globalState.set(
          "connectorTransactionID",
          response.body.connector_transaction_id
        );
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  }
);

Cypress.Commands.add(
  "confirmBankRedirectCallTest",
  (confirmBody, data, confirm, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    const configInfo = execConfig(validatedConfigs);
    const connectorId = globalState.get("connectorId");
    const paymentIntentId = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);
    const customer_id = globalState.get("customerId");
    globalState.set("nextActionUrl", null);

    const body = JSON.parse(JSON.stringify(confirmBody));
    for (const key in reqData) {
      body[key] = reqData[key];
    }

    const connectorConfigId = getConnectorIdForRedirect(globalState);
    const ignoreTriggerSkip =
      connectorConfigId === "trustly" &&
      body.payment_method === "bank_redirect" &&
      body.payment_method_type === "trustly";

    if (validatedConfigs?.TRIGGER_SKIP && ignoreTriggerSkip) {
      cy.task(
        "cli_log",
        "Ignoring TRIGGER_SKIP for native Trustly bank redirect flow"
      );
    }

    if (validatedConfigs?.TRIGGER_SKIP && !ignoreTriggerSkip) {
      cy.task(
        "cli_log",
        "TRIGGER_SKIP enabled, skipping confirmBankRedirectCallTest"
      );
      return;
    }

    body.client_secret = globalState.get("clientSecret");
    body.confirm = confirm;
    body.profile_id = profile_id;
    body.customer_id = customer_id;

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentIntentId}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: body,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          globalState.set("paymentID", paymentIntentId);
          updateConnectorState(globalState, response.body.connector);
          globalState.set("paymentMethodType", body.payment_method_type);

          if (response.status === 200) {
            validateErrorMessage(response, resData);

            switch (response.body.authentication_type) {
              case "three_ds":
                if (
                  response.body.capture_method === "automatic" ||
                  response.body.capture_method === "manual" ||
                  response.body.capture_method === "manual_multiple"
                ) {
                  if (response.body.status !== "failed") {
                    // we get many statuses here, hence this verification
                    if (
                      connectorId === "adyen" &&
                      response.body.payment_method_type === "blik"
                    ) {
                      expect(response.body)
                        .to.have.property("next_action")
                        .to.have.property("type")
                        .to.equal("wait_screen_information");
                    } else if (
                      (connectorId === "stripe" ||
                        connectorId === "stripeconnect") &&
                      response.body.payment_method_type === "blik"
                    ) {
                      expect(response.body).to.have.property("next_action").to
                        .be.null;
                    } else {
                      expect(response.body)
                        .to.have.property("next_action")
                        .to.have.property("redirect_to_url");
                      globalState.set(
                        "nextActionUrl",
                        response.body.next_action.redirect_to_url
                      );
                    }
                    if (
                      resData.Response &&
                      resData.Response.body &&
                      resData.Response.body.status
                    ) {
                      expect(
                        response.body.status,
                        "status should match config"
                      ).to.equal(resData.Response.body.status);
                    }
                  } else if (response.body.status === "failed") {
                    expect(response.body.error_code).to.equal(
                      resData.body.error_code
                    );
                  }
                } else {
                  throw new Error(
                    `Invalid capture method ${response.body.capture_method}`
                  );
                }
                break;
              case "no_three_ds":
                if (
                  response.body.capture_method === "automatic" ||
                  response.body.capture_method === "manual" ||
                  response.body.capture_method === "manual_multiple"
                ) {
                  if (response.body.status !== "failed") {
                    expect(response.body).to.have.property("next_action");
                    if (
                      response.body.next_action?.type === "qr_code_information"
                    ) {
                      expect(response.body.next_action)
                        .to.have.property("image_data_url")
                        .to.be.a("string");
                      globalState.set(
                        "nextActionUrl",
                        response.body.next_action.image_data_url
                      );
                    } else if (response.body.next_action?.redirect_to_url) {
                      globalState.set(
                        "nextActionUrl",
                        response.body.next_action.redirect_to_url
                      );
                    }
                    // QR code wallet types (e.g. Stripe Cashapp, WeChatPay) return
                    // next_action.type = "qr_code_information" with no redirect_to_url
                  } else if (response.body.status === "failed") {
                    expect(response.body.error_code).to.equal(
                      resData.body.error_code
                    );
                  }
                } else {
                  throw new Error(
                    `Invalid capture method ${response.body.capture_method}`
                  );
                }
                break;
              default:
                throw new Error(
                  `Invalid authentication type ${response.body.authentication_type}`
                );
            }
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "confirmPayLaterCallTest",
  (confirmBody, data, confirm, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task(
        "cli_log",
        "TRIGGER_SKIP enabled, skipping confirmPayLaterCallTest"
      );
      return;
    }

    const configInfo = execConfig(validatedConfigs);
    const paymentIntentId = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);
    const customer_id = globalState.get("customerId");

    for (const key in reqData) {
      confirmBody[key] = reqData[key];
    }
    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profile_id;
    confirmBody.customer_id = customer_id;

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentIntentId}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("paymentID", paymentIntentId);
          updateConnectorState(globalState, response.body.connector);
          globalState.set("paymentMethodType", confirmBody.payment_method_type);

          validateErrorMessage(response, resData);

          if (
            response.body.capture_method === "automatic" ||
            response.body.capture_method === "manual"
          ) {
            // Pay later methods typically have redirect_to_url in next_action
            if (response.body.next_action?.redirect_to_url) {
              globalState.set(
                "nextActionUrl",
                response.body.next_action.redirect_to_url
              );
              globalState.set("nextActionType", "redirect_to_url");
            } else if (response.body.next_action?.url) {
              globalState.set("nextActionUrl", response.body.next_action.url);
              globalState.set("nextActionType", "redirect_to_url");
            }

            for (const key in resData.body) {
              expect(resData.body[key], [key]).to.deep.equal(
                response.body[key]
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "confirmBankTransferCallTest",
  (confirmBody, data, confirm, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task(
        "cli_log",
        "TRIGGER_SKIP enabled, skipping createConfirmPaymentTest"
      );
      return;
    }

    const configInfo = execConfig(validatedConfigs);
    const paymentIntentID = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);
    const customer_id = globalState.get("customerId");

    for (const key in reqData) {
      confirmBody[key] = reqData[key];
    }
    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profile_id;
    confirmBody.customer_id = customer_id;

    globalState.set("paymentMethodType", confirmBody.payment_method_type);

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentIntentID}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("paymentID", paymentIntentID);

          validateErrorMessage(response, resData);

          if (
            response.body.capture_method === "automatic" ||
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            switch (response.body.payment_method_type) {
              case "pix":
                // Skip qr_code_url validation for facilitapay connector
                if (globalState.get("connectorId") !== "facilitapay") {
                  expect(response.body)
                    .to.have.property("next_action")
                    .to.have.property("qr_code_url");
                  if (response.body.next_action.qr_code_url !== null) {
                    globalState.set(
                      "nextActionUrl", // This is intentionally kept as nextActionUrl to avoid issues during handleRedirection call,
                      response.body.next_action.qr_code_url
                    );
                    globalState.set("nextActionType", "qr_code_url");
                  } else {
                    globalState.set(
                      "nextActionUrl", // This is intentionally kept as nextActionUrl to avoid issues during handleRedirection call,
                      response.body.next_action.image_data_url
                    );
                    globalState.set("nextActionType", "image_data_url");
                  }
                }
                break;
              case "ach":
                if (
                  response.body.next_action
                    ?.bank_transfer_steps_and_charges_details != null
                ) {
                  globalState.set(
                    "nextActionType",
                    "bank_transfer_steps_and_charges_details"
                  );
                }

                break;
              case "affirm":
              case "klarna":
              case "afterpay":
              case "pay_later":
                // Pay later methods typically have redirect_to_url in next_action
                if (response.body.next_action?.redirect_to_url) {
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                  globalState.set("nextActionType", "redirect_to_url");
                } else if (response.body.next_action?.url) {
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.url
                  );
                  globalState.set("nextActionType", "redirect_to_url");
                }
                break;
              default:
                if (response.body.status === "requires_customer_action") {
                  expect(response.body)
                    .to.have.property("next_action")
                    .to.have.property("redirect_to_url");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                  globalState.set("nextActionType", "redirect_to_url");
                } else if (
                  response.body.status === "failed" &&
                  configs?.TRIGGER_SKIP
                ) {
                  // Known, connector-side failure explicitly opted into via
                  // Configs.TRIGGER_SKIP (e.g. a payment method not enabled
                  // on the connector's sandbox project) - nothing to assert.
                } else {
                  throw new Error(
                    `Unexpected payment status "${response.body.status}" in bank transfer confirm response`
                  );
                }
                break;
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "confirmUpiCall",
  (confirmBody, data, confirm, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const paymentId = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    for (const key in reqData) {
      confirmBody[key] = reqData[key];
    }
    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profile_id;

    globalState.set("paymentMethodType", confirmBody.payment_method_type);

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentId}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          validateErrorMessage(response, resData);

          if (
            response.body.capture_method === "automatic" ||
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.payment_method_type === "upi_collect") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              globalState.set(
                "nextActionUrl",
                response.body.next_action.redirect_to_url
              );
            } else if (response.body.payment_method_type === "upi_intent") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("qr_code_fetch_url");
              globalState.set(
                "nextActionUrl",
                response.body.next_action.qr_code_fetch_url
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "createConfirmPaymentTest",
  (
    createConfirmPaymentBody,
    data,
    authentication_type,
    capture_method,
    globalState,
    connectedMerchantId
  ) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task(
        "cli_log",
        "TRIGGER_SKIP enabled, skipping createConfirmPaymentTest"
      );
      return;
    }

    const configInfo = execConfig(validatedConfigs);
    const merchant_connector_id = globalState.get(
      `${configInfo.merchantConnectorPrefix}Id`
    );
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);
    const customer_id = globalState.get("customerId");

    createConfirmPaymentBody.authentication_type = authentication_type;
    createConfirmPaymentBody.capture_method = capture_method;
    createConfirmPaymentBody.profile_id = profile_id;
    createConfirmPaymentBody.customer_id = customer_id;

    globalState.set("captureMethod", capture_method);
    globalState.set(
      "paymentAmount",
      createConfirmPaymentBody.amount || (reqData && reqData.amount)
    );
    globalState.set(
      "paymentCurrency",
      createConfirmPaymentBody.currency || (reqData && reqData.currency)
    );

    for (const key in reqData) {
      // Skip split_payments here - it will be added conditionally below
      if (key !== "split_payments") {
        createConfirmPaymentBody[key] = reqData[key];
      }
    }

    if (reqData?.split_payments && supportsSplitPayments(globalState)) {
      createConfirmPaymentBody.split_payments = reqData.split_payments;
    }

    injectHelcimTestCard(createConfirmPaymentBody, globalState);

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers: headers,
      failOnStatusCode: false,
      body: createConfirmPaymentBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      cy.wrap(response).then(() => {
        globalState.set("clientSecret", response.body.client_secret);
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          assertPaymentChannel(
            response,
            reqData,
            data?.skipPaymentChannelAssertion
          );
          globalState.set("paymentAmount", createConfirmPaymentBody.amount);
          globalState.set("paymentID", response.body.payment_id);
          if (response.body.mandate_id) {
            globalState.set("mandateId", response.body.mandate_id);
          }
          if (response.body.payment_method_id) {
            globalState.set("paymentMethodId", response.body.payment_method_id);
          }
          // Store the actual setup_future_usage value from the response
          globalState.set(
            "actualSetupFutureUsage",
            response.body.setup_future_usage
          );
          // Compare connector with backend connector name (handles stripeconnect -> stripe mapping)
          const expectedConnector = getOriginalConnectorName(
            globalState.get("connectorId")
          );
          expect(response.body.connector, "connector").to.equal(
            expectedConnector
          );
          expect(response.body.payment_id, "payment_id").to.equal(
            globalState.get("paymentID")
          );
          expect(response.body.payment_method_data, "payment_method_data").to
            .not.be.empty;
          expect(response.body.merchant_connector_id, "connector_id").to.equal(
            merchant_connector_id
          );
          expect(response.body.customer, "customer").to.not.be.empty;
          expect(response.body.billing, "billing_address").to.not.be.empty;
          expect(response.body.profile_id, "profile_id").to.not.be.null;
          expect(response.body).to.have.property("status");

          validateErrorMessage(response, resData);

          if (response.body.capture_method === "automatic") {
            if (response.body.authentication_type === "three_ds") {
              if (response.body.next_action) {
                if (response.body.next_action.type === "invoke_ddc") {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("invoke_ddc");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.ddc_data.iframe_url
                  );
                } else if (response.body.next_action.three_ds_data) {
                  globalState.set(
                    "threeDsData",
                    response.body.next_action.three_ds_data
                  );
                } else {
                  expect(response.body.next_action).to.have.property(
                    "redirect_to_url"
                  );
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                }
              }
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else if (
                  key === "payment_account_reference" ||
                  key === "network_transaction_link_id"
                ) {
                  // Connector-generated dynamic values (e.g. TLID, PAR) cannot be
                  // deep-compared; configs use a non-null placeholder ("dynamic_tlid",
                  // "dynamic_par") to assert the field is populated, and null to assert it is absent.
                  if (resData.body[key] === null) {
                    expect(response.body[key], [key]).to.be.null;
                  } else {
                    expect(response.body[key], [key]).to.be.a("string").and.not
                      .be.empty;
                  }
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else {
              throw new Error(
                `Invalid authentication type: ${response.body.authentication_type}`
              );
            }
          } else if (
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.authentication_type === "three_ds") {
              if (response.body.next_action) {
                if (response.body.next_action.type === "invoke_ddc") {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("invoke_ddc");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.ddc_data.iframe_url
                  );
                } else if (response.body.next_action.three_ds_data) {
                  globalState.set(
                    "threeDsData",
                    response.body.next_action.three_ds_data
                  );
                } else {
                  expect(response.body.next_action).to.have.property(
                    "redirect_to_url"
                  );
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                }
              }
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else if (
                  key === "payment_account_reference" ||
                  key === "network_transaction_link_id"
                ) {
                  // Connector-generated dynamic values (e.g. TLID, PAR) cannot be
                  // deep-compared; configs use a non-null placeholder ("dynamic_tlid",
                  // "dynamic_par") to assert the field is populated, and null to assert it is absent.
                  if (resData.body[key] === null) {
                    expect(response.body[key], [key]).to.be.null;
                  } else {
                    expect(response.body[key], [key]).to.be.a("string").and.not
                      .be.empty;
                  }
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else {
              throw new Error(
                `Invalid authentication type: ${response.body.authentication_type}`
              );
            }
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

// This is consequent saved card payment confirm call test(Using payment token)
Cypress.Commands.add(
  "saveCardConfirmCallTest",
  (saveCardConfirmBody, data, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const merchant_connector_id = globalState.get(
      `${configInfo.merchantConnectorPrefix}Id`
    );
    const paymentIntentID = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    // Add card_cvc if actual setup_future_usage is "on_session"
    // This covers both explicit on_session and fallback cases
    if (
      globalState.get("actualSetupFutureUsage") === "on_session" &&
      reqData.payment_method_data?.card?.card_cvc
    ) {
      saveCardConfirmBody.card_cvc = reqData.payment_method_data.card.card_cvc;
    }
    saveCardConfirmBody.client_secret = globalState.get("clientSecret");
    saveCardConfirmBody.payment_token = globalState.get("paymentToken");
    saveCardConfirmBody.profile_id = profile_id;

    // Include request data from config but exclude payment_method_data
    if (reqData) {
      const requestDataWithoutPMD = Object.fromEntries(
        Object.entries(reqData).filter(
          ([key]) =>
            key !== "payment_method_data" && key !== "customer_acceptance"
        )
      );
      Object.assign(saveCardConfirmBody, requestDataWithoutPMD);
    }

    if (
      saveCardConfirmBody.offer_details?.offer_quote_ids?.includes(
        OFFER_QUOTE_ID_PLACEHOLDER
      )
    ) {
      const offerQuoteId = globalState.get("offerQuoteId");
      expect(offerQuoteId, "offerQuoteId").to.not.be.undefined;

      // Replace rather than mutate: offer_details is shared by reference with
      // the connector config, so mutating it would bake this payment's quote id
      // into the config and later payments would resend a stale id.
      saveCardConfirmBody.offer_details = {
        ...saveCardConfirmBody.offer_details,
        offer_quote_ids: [offerQuoteId],
      };
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentIntentID}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: saveCardConfirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);
      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("paymentID", paymentIntentID);

          globalState.set("paymentID", paymentIntentID);
          updateConnectorState(globalState, response.body.connector);
          const expectedConnector = getOriginalConnectorName(
            globalState.get("connectorId")
          );
          expect(response.body.connector, "connector").to.equal(
            expectedConnector
          );
          expect(paymentIntentID, "payment_id").to.equal(
            response.body.payment_id
          );
          expect(response.body.payment_method_data, "payment_method_data").to
            .not.be.empty;
          expect(merchant_connector_id, "connector_id").to.equal(
            response.body.merchant_connector_id
          );
          expect(response.body.customer, "customer").to.not.be.empty;
          if (reqData.billing !== null) {
            expect(response.body.billing, "billing_address").to.not.be.empty;
          }
          expect(response.body.profile_id, "profile_id").to.not.be.null;
          expect(response.body.payment_token, "payment_token").to.not.be.null;

          validateErrorMessage(response, resData);

          if (response.body.capture_method === "automatic") {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              globalState.set(
                "nextActionUrl",
                response.body.next_action.redirect_to_url
              );

              if (
                response.body?.payment_method_id &&
                response.body.payment_method_id !== null
              ) {
                expect(
                  response.body.payment_method_status,
                  "payment_method_status"
                ).to.equal("active");
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
              expect(response.body.customer_id).to.equal(
                globalState.get("customerId") ?? null
              );
              if (
                [
                  "partially_captured",
                  "requires_capture",
                  "succeeded",
                ].includes(response.body.status)
              ) {
                expect(
                  response.body.payment_method_id,
                  "payment_method_id should exist for succeeded/requires_capture status"
                ).to.exist.and.to.be.a("string");

                expect(
                  response.body.payment_method_id,
                  "payment_method_id"
                ).to.include("pm_");

                expect(
                  response.body.payment_method_status,
                  "payment_method_status"
                ).to.equal("active");
              }
            } else {
              // Handle other authentication types as needed
              throw new Error(
                `Invalid authentication type: ${response.body.authentication_type}`
              );
            }
          } else if (
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              globalState.set(
                "nextActionUrl",
                response.body.next_action.redirect_to_url
              );
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
              expect(response.body.customer_id).to.equal(
                globalState.get("customerId") ?? null
              );
            } else {
              // Handle other authentication types as needed
              throw new Error(
                `Invalid authentication type: ${response.body.authentication_type}`
              );
            }
          } else {
            // Handle other capture methods as needed
            throw new Error(
              `Invalid capture method: ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "captureCallTest",
  (requestBody, data, globalState, connectedMerchantId) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    // Configs.PAYMENT_ID targets another payment; Configs.NO_AUTH drops the key.
    const paymentId = configs.PAYMENT_ID || globalState.get("paymentID");
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);

    requestBody.profile_id = profileId;

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }

    const headers = { "Content-Type": "application/json" };
    if (!configs.NO_AUTH) {
      headers["api-key"] = globalState.get("apiKey");
    }

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentId}/capture`,
      headers,
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);
      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.body.capture_method !== undefined) {
          expect(response.body.payment_id).to.equal(paymentId);
          for (const key in resData.body) {
            if (
              key === "payment_method_data" &&
              shouldAssertAuthCode(globalState)
            ) {
              expect(response.body[key], [key]).to.not.be.empty;
              expect(
                response.body[key]?.card?.auth_code,
                "payment_method_data.card.auth_code"
              ).to.be.a("string").and.not.be.empty;
            } else if (
              key === "payment_account_reference" ||
              key === "network_transaction_link_id"
            ) {
              // Connector-generated dynamic values (e.g. TLID, PAR) cannot be
              // deep-compared; configs use a non-null placeholder ("dynamic_tlid",
              // "dynamic_par") to assert the field is populated, and null to assert it is absent.
              if (resData.body[key] === null) {
                expect(response.body[key], [key]).to.be.null;
              } else {
                expect(response.body[key], [key]).to.be.a("string").and.not.be
                  .empty;
              }
            } else {
              expect(resData.body[key], [key]).to.equal(response.body[key]);
            }
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("postCaptureVoidCallTest", (data, globalState) => {
  const paymentId = globalState.get("paymentID");
  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payments/${paymentId}/cancel_post_capture`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: data.Request,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);
    storeRequestId(response.headers["x-request-id"], globalState);
    expect(response.status).to.equal(data.Response.status);
    for (const [path, value] of Object.entries(data.Response.body)) {
      expect(Cypress._.get(response.body, path), path).to.deep.equal(value);
    }
    if (data.Response.status === 200) {
      expect(response.body.payment_id).to.equal(paymentId);
    }
    if (data.Response.connectorReferenceIdRequired) {
      expect(
        response.body.state_metadata.post_capture_void.connector_reference_id
      ).to.be.a("string").and.not.be.empty;
    }
  });
});

Cypress.Commands.add(
  "voidCallTest",
  (requestBody, data, globalState, connectedMerchantId) => {
    const {
      Configs: configs = {},
      Response: resData,
      Request: reqData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const payment_id = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    requestBody.profile_id = profile_id;

    // Apply connector-specific request data (including cancellation_reason)
    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${payment_id}/cancel`,
      headers,
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

/**
 * Repeatedly psyncs (GET .../payments/{id}?force_sync=true) a payment every
 * `intervalMs` until its status is in `terminalStatuses` or `maxAttempts` is
 * reached, whichever comes first. Does not assert on the final value itself
 * — stores it in globalState under "polledPaymentStatus" so the caller can
 * run its own explicit assertion afterward (e.g. require "succeeded" and
 * fail with a clear message if it actually settled to "failed", vs. never
 * reaching a terminal state at all within maxAttempts).
 */
Cypress.Commands.add(
  "pollPaymentStatusCallTest",
  (
    globalState,
    terminalStatuses = ["succeeded", "failed"],
    maxAttempts = 12,
    intervalMs = 10000
  ) => {
    const payment_id = globalState.get("paymentID");
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    const poll = (attempt) => {
      cy.request({
        method: "GET",
        url: `${globalState.get("baseUrl")}/payments/${payment_id}?force_sync=true&expand_attempts=true`,
        headers,
        failOnStatusCode: false,
      }).then((response) => {
        const status = response.body?.status;
        cy.task(
          "cli_log",
          `pollPaymentStatusCallTest: attempt ${attempt}/${maxAttempts}, status=${status}`
        );
        globalState.set("polledPaymentStatus", status);

        if (terminalStatuses.includes(status) || attempt >= maxAttempts) {
          return;
        }

        cy.wait(intervalMs);
        poll(attempt + 1);
      });
    };

    poll(1);
  }
);

Cypress.Commands.add(
  "retrievePaymentCallTest",
  ({
    globalState,
    data = null,
    autoretries = false,
    attempt = 1,
    expectedIntentStatus,
    connectedMerchantId,
    unconfirmedPayment = false,
    allKeysRequired = false,
  }) => {
    const {
      Configs: configs = {},
      Request: reqData = {},
      Response: resData = {},
      ExpectAmountReceived: expectAmountReceived,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const payment_id = globalState.get("paymentID");

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    // force_sync alone is served from the DB once the attempt is already in a
    // terminal state, so it won't re-query the connector. all_keys_required=true
    // forces a genuine connector round-trip regardless of terminal status.
    const queryParams = unconfirmedPayment
      ? "expand_attempts=true"
      : `force_sync=true&expand_attempts=true${
          allKeysRequired ? "&all_keys_required=true" : ""
        }`;

    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/payments/${payment_id}?${queryParams}`,
      headers: headers,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          assertPaymentChannel(
            response,
            reqData,
            data?.skipPaymentChannelAssertion
          );
          expect(response.body.payment_id).to.equal(payment_id);
          expect(response.body.amount).to.equal(
            globalState.get("paymentAmount")
          );
          expect(response.body.profile_id, "profile_id").to.not.be.null;
          if (!configs.skipBillingAssertion) {
            expect(response.body.billing, "billing_address").to.not.be.null;
          }
          expect(response.body.customer, "customer").to.not.be.empty;

          if (resData.connectorReferenceIdRequired) {
            for (const [path, value] of Object.entries(resData.body)) {
              expect(Cypress._.get(response.body, path), path).to.deep.equal(
                value
              );
            }
            expect(
              response.body.state_metadata.post_capture_void
                .connector_reference_id
            ).to.be.a("string").and.not.be.empty;
          }

          if (resData.body && resData.body.surcharge_details) {
            assertPaymentSurcharge(
              response.body,
              globalState,
              resData.body.surcharge_details
            );
          }

          // The amount received after a capture: a number, or "net_amount" when
          // everything that was charged (the surcharge included) must be received.
          if (expectAmountReceived !== undefined) {
            expect(response.body.amount_received, "amount_received").to.equal(
              expectAmountReceived === "net_amount"
                ? response.body.net_amount
                : expectAmountReceived
            );
          }

          if (
            resData.body &&
            Object.prototype.hasOwnProperty.call(
              resData.body,
              "payment_account_reference"
            )
          ) {
            if (resData.body.payment_account_reference === null) {
              expect(
                response.body.payment_account_reference,
                "payment_account_reference"
              ).to.be.null;
            } else {
              expect(
                response.body.payment_account_reference,
                "payment_account_reference"
              ).to.be.a("string").and.to.not.be.empty;
            }
          }

          if (
            resData.body &&
            Object.prototype.hasOwnProperty.call(resData.body, "frm_message")
          ) {
            if (resData.body.frm_message === null) {
              expect(response.body.frm_message, "frm_message").to.not.exist;
            } else {
              expect(response.body.frm_message?.frm_name, "frm_name").to.equal(
                resData.body.frm_message.frm_name
              );
            }
          }

          if (
            resData.body &&
            Object.prototype.hasOwnProperty.call(
              resData.body,
              "network_transaction_link_id"
            )
          ) {
            if (resData.body.network_transaction_link_id === null) {
              expect(
                response.body.network_transaction_link_id,
                "network_transaction_link_id"
              ).to.be.null;
            } else {
              expect(
                response.body.network_transaction_link_id,
                "network_transaction_link_id"
              ).to.be.a("string").and.to.not.be.empty;
            }
          }

          if (
            resData.body &&
            Object.prototype.hasOwnProperty.call(
              resData.body,
              "payment_method_data"
            ) &&
            shouldAssertAuthCode(globalState)
          ) {
            expect(response.body.payment_method_data, "payment_method_data").to
              .not.be.empty;
            // auth_code is populated only in the authorize/confirm response from
            // the connector response; it is not returned in subsequent
            // retrieve (GET /payments) responses, so skip asserting it here.
          }

          if (expectedIntentStatus) {
            expect(
              response.body.status,
              "payment status should match stored intent_status"
            ).to.equal(expectedIntentStatus);
          }

          if (allKeysRequired) {
            // Proves a real connector round-trip happened (not a cached DB
            // read) — the field is only populated from a fresh connector call.
            expect(
              response.body.whole_connector_response,
              "whole_connector_response"
            ).to.be.a("string").and.to.not.be.empty;
          }

          if (resData?.body && "applied_offer" in resData.body) {
            // Scoped to offer-engine fixtures only (identified by the
            // presence of applied_offer, unique to that flow): retrieve
            // responses across the rest of the suite were never checked
            // against net_amount/amount_received before, and some existing
            // fixtures elsewhere (e.g. fiuu's OnlineBankingFpx) reuse a
            // confirm-step expectation for retrieve that doesn't actually
            // hold once the mock resolves further — not something this
            // command should start enforcing suite-wide.
            for (const key of ["net_amount", "amount_received"]) {
              if (resData?.body?.[key] !== undefined) {
                expect(response.body[key], key).to.equal(resData.body[key]);
              }
            }

            const expectedAppliedOffer = resData.body.applied_offer;

            if (expectedAppliedOffer === null) {
              expect(response.body.applied_offer, "applied_offer").to.be.null;
            } else {
              const appliedOffer = response.body.applied_offer;
              expect(appliedOffer, "applied_offer").to.not.be.null;
              expect(appliedOffer.offer_id, "applied_offer.offer_id").to.be.a(
                "string"
              ).and.not.be.empty;
              expect(
                appliedOffer.offer_engine_merchant_id,
                "applied_offer.offer_engine_merchant_id"
              ).to.be.a("string").and.not.be.empty;
              expect(
                appliedOffer.offer_engine_txn_id,
                "applied_offer.offer_engine_txn_id"
              ).to.be.a("string").and.not.be.empty;

              for (const key of ["offer_amount", "currency"]) {
                if (expectedAppliedOffer[key] !== undefined) {
                  expect(appliedOffer[key], `applied_offer.${key}`).to.equal(
                    expectedAppliedOffer[key]
                  );
                }
              }
            }
          }

          if (
            !unconfirmedPayment &&
            ["succeeded", "processing", "requires_customer_action"].includes(
              response.body.status
            )
          ) {
            const expectedConnector = getOriginalConnectorName(
              globalState.get("connectorId")
            );
            expect(response.body.connector, "connector").to.equal(
              expectedConnector
            );
            expect(response.body.payment_method_data, "payment_method_data").to
              .not.be.empty;
            expect(response.body.payment_method, "payment_method").to.not.be
              .null;
            if (!configs.skipConnectorIdAssertion) {
              expect(
                response.body.merchant_connector_id,
                "connector_id"
              ).to.equal(
                getExpectedMerchantConnectorId(
                  globalState,
                  configInfo.merchantConnectorPrefix,
                  response.body
                )
              );
            }
          }

          if (
            response.body.payment_method_id &&
            typeof response.body.payment_method_id === "string"
          ) {
            // Validate the payment_method_id format
            expect(
              response.body.payment_method_id,
              "payment_method_id"
            ).to.include("pm_").and.to.not.be.null;

            // Whenever, CIT Confirmations gets a payment status of `processing`, it does not yield the `payment_method_id` and hence the `paymentMethodId` in the `globalState` gets the value of `null`. And hence while confirming MIT, it yields an `error.message` of `"Json deserialize error: invalid type: null, expected a string at line 1 column 182"` which is basically because of the `null` value in `recurring_details.data` with `recurring_details.type` as `payment_method_id`. However, we get the `payment_method_id` while PSync, so we can assign it to the `globalState` here.
            globalState.set("paymentMethodId", response.body.payment_method_id);

            globalState.set(
              "networkTransactionId",
              response.body.network_transaction_id
            );

            const allowedActiveStatuses = [
              "succeeded",
              "requires_capture",
              "partially_captured",
            ];

            // If capture method is manual, 'processing' status also means 'active'
            // for the payment method's usability.
            if (
              response.body.capture_method === "manual" ||
              response.body.capture_method === "manual_multiple"
            ) {
              allowedActiveStatuses.push("processing");
            }

            const expectedStatus = allowedActiveStatuses.includes(
              response.body.status
            )
              ? "active"
              : "inactive";

            // Validate the status
            if (!configs.skipPaymentMethodStatusAssertion) {
              expect(
                response.body.payment_method_status,
                "payment_method_status"
              ).to.equal(expectedStatus);
            }
          }

          if (autoretries) {
            expect(response.body).to.have.property("attempts");
            expect(response.body.attempts).to.be.an("array").and.not.empty;
            expect(response.body.attempts.length).to.equal(attempt);
            expect(response.body.attempts[0].attempt_id).to.include(
              `${payment_id}_`
            );
            for (const key in response.body.attempts) {
              if (
                response.body.attempts[key].attempt_id ===
                  `${payment_id}_${attempt}` &&
                response.body.status === "succeeded"
              ) {
                expect(response.body.attempts[key].status).to.equal("charged");
              } else if (
                response.body.attempts[key].attempt_id ===
                  `${payment_id}_${attempt}` &&
                response.body.status === "requires_customer_action"
              ) {
                expect(response.body.attempts[key].status).to.equal(
                  "authentication_pending"
                );
              } else {
                expect(response.body.attempts[key].status).to.equal("failure");
              }
            }
          }
        } else {
          throw new Error(
            `Retrieve Payment Call Failed with error code "${response.body.error.code}" error message "${response.body.error.message}"`
          );
        }
      });
    });
  }
);

Cypress.Commands.add(
  "retrievePaymentCallAutoRetryTest",
  ({ globalState, attempt = null, expectedIntentStatus }) => {
    const paymentId = globalState.get("paymentID");
    const baseUrl = globalState.get("baseUrl");
    const apiKey = globalState.get("apiKey");
    const maxRetries = globalState.get("max_auto_retries_enabled");

    // Check if Step-Up retry is enabled from globalState flag
    const isStepUpRetryEnabled =
      globalState.get("isStepUpRetryEnabled") || false;

    const url = `${baseUrl}/payments/${paymentId}?force_sync=true&expand_attempts=true`;

    cy.request({
      method: "GET",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      expect(response.status).to.equal(200);
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body.payment_id).to.equal(paymentId);
      expect(response.body.amount).to.equal(globalState.get("paymentAmount"));
      expect(response.body.profile_id).to.not.be.null;
      expect(response.body.billing).to.not.be.null;
      expect(response.body.customer).to.not.be.empty;

      if (expectedIntentStatus) {
        expect(response.body.status).to.equal(expectedIntentStatus);
      }

      if (response.body.attempts && response.body.attempts.length > 0) {
        // Expected attempts = initial attempt (1) + max_auto_retries
        const expectedAttempts = (maxRetries || 0) + 1;

        expect(response.body.attempts.length).to.equal(expectedAttempts);
        expect(response.body.attempt_count).to.equal(
          attempt || expectedAttempts
        );

        response.body.attempts.forEach((attemptObj) => {
          expect(attemptObj.attempt_id).to.include(paymentId);
          expect(attemptObj.connector).to.not.be.null;
        });

        // Step-Up Retry specific assertions
        if (isStepUpRetryEnabled) {
          // Should have 2 attempts for Step-Up retry
          expect(
            response.body.attempts.length,
            "Step-Up retry should have 2 attempts"
          ).to.equal(2);

          // Find the three_ds attempt (Step-Up retry)
          const threeDsAttempt = response.body.attempts.find(
            (a) => a.authentication_type === "three_ds"
          );
          expect(
            threeDsAttempt,
            "At least one attempt should be three_ds for Step-Up retry"
          ).to.not.be.undefined;

          expect(
            response.body.status,
            "Payment status should be requires_customer_action, processing, or failed after Step-Up retry"
          ).to.satisfy((status) =>
            ["requires_customer_action", "processing", "failed"].includes(
              status
            )
          );
        } else if (!isStepUpRetryEnabled && maxRetries === 0) {
          // No retries and no Step-Up - only 1 attempt expected
          expect(
            response.body.attempts.length,
            "No retry should have only 1 attempt"
          ).to.equal(1);
        }
      }
    });
  }
);

Cypress.Commands.add(
  "retrievePaymentCallClearPanRetryTest",
  ({ globalState, isClearPanRetryEnabled, skipRetryAssertion = false }) => {
    const paymentId = globalState.get("paymentID");
    const baseUrl = globalState.get("baseUrl");
    const apiKey = globalState.get("apiKey");

    const url = `${baseUrl}/payments/${paymentId}?force_sync=true&expand_attempts=true`;

    cy.request({
      method: "GET",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      expect(response.status).to.equal(200);
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body.payment_id).to.equal(paymentId);
      expect(response.body.profile_id).to.not.be.null;

      if (response.body.attempts && response.body.attempts.length > 0) {
        response.body.attempts.forEach((attemptObj) => {
          expect(attemptObj.attempt_id).to.include(paymentId);
          expect(attemptObj.connector).to.not.be.null;
        });

        if (isClearPanRetryEnabled) {
          if (skipRetryAssertion) {
            cy.task(
              "cli_log",
              "Sandbox limitation: attempts.length > 1 assertion skipped — no sandbox connector supports PaymentMethodData::NetworkToken required for clear PAN retry"
            );
          } else {
            expect(
              response.body.attempts.length,
              "Clear PAN retry enabled should have more than 1 attempt"
            ).to.be.greaterThan(1);
          }
        } else {
          expect(
            response.body.attempts.length,
            "Clear PAN retry disabled should have exactly 1 attempt"
          ).to.equal(1);
        }
      }
    });
  }
);

Cypress.Commands.add(
  "refundCallTest",
  (requestBody, data, globalState, connectedMerchantId) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task("cli_log", "TRIGGER_SKIP enabled, skipping refundCallTest");
      return;
    }

    if (validatedConfigs?.POLL_BEFORE) {
      const refundableStatuses = ["succeeded", "partially_captured"];
      cy.pollPaymentStatusCallTest(globalState, [
        ...refundableStatuses,
        "failed",
        "cancelled",
      ]).then(() => {
        expect(
          globalState.get("polledPaymentStatus"),
          "payment status before refund"
        ).to.be.oneOf(refundableStatuses);
      });
    }

    const payment_id = globalState.get("paymentID");

    // we only need this to set the delay. We don't need the return value
    execConfig(validatedConfigs);

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }
    requestBody.payment_id = payment_id;

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/refunds`,
      headers,
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("refundId", response.body.refund_id);
          globalState.set(
            "connectorRefundId",
            response.body.connector_refund_id
          );
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
          expect(response.body.payment_id).to.equal(payment_id);
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "syncRefundCallTest",
  (data, globalState, connectedMerchantId) => {
    const { Response: resData } = data || {};

    const refundId = globalState.get("refundId");

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/refunds/${refundId}`,
      headers,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set(
            "connectorRefundId",
            response.body.connector_refund_id
          );
        }
        for (const key in resData.body) {
          expect(resData.body[key]).to.equal(response.body[key]);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "citForMandatesCallTest",
  (requestBody, data, confirm, capture_method, payment_type, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.task(
        "cli_log",
        "TRIGGER_SKIP enabled, skipping citForMandatesCallTest"
      );
      return;
    }

    const configInfo = execConfig(validatedConfigs);
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);
    const merchant_connector_id = globalState.get(
      `${configInfo.merchantConnectorPrefix}Id`
    );

    // Copy request data from config
    for (const key in reqData) {
      // Skip split_payments here - it will be added conditionally below
      if (key !== "split_payments") {
        requestBody[key] = reqData[key];
      }
    }
    requestBody.capture_method = capture_method;
    requestBody.confirm = confirm;
    requestBody.customer_id = globalState.get("customerId");
    requestBody.payment_type = payment_type;
    requestBody.profile_id = profile_id;

    // Include split_payments only for stripeconnect connector
    // This handles Stripe Connect flows where split_payments is defined in the connector config
    if (reqData?.split_payments && supportsSplitPayments(globalState)) {
      requestBody.split_payments = reqData.split_payments;
    }

    injectHelcimTestCard(requestBody, globalState);

    globalState.set("paymentAmount", requestBody.amount);

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          assertPaymentChannel(
            response,
            reqData,
            data?.skipPaymentChannelAssertion
          );
          globalState.set("paymentID", response.body.payment_id);
          expect(response.body.payment_method_data, "payment_method_data").to
            .not.be.empty;
          const expectedConnector = getOriginalConnectorName(
            globalState.get("connectorId")
          );
          expect(response.body.connector, "connector").to.equal(
            expectedConnector
          );
          expect(merchant_connector_id, "connector_id").to.equal(
            response.body.merchant_connector_id
          );
          expect(response.body.customer, "customer").to.not.be.empty;
          expect(response.body.profile_id, "profile_id").to.not.be.null;
          const isWalletRequiresAction =
            response.body.status === "requires_customer_action" &&
            response.body.payment_method === "wallet";
          const isBankRedirect =
            response.body.payment_method === "bank_redirect";
          const isTerminalSuccessForDeferredPm = [
            "succeeded",
            "requires_capture",
            "partially_captured",
          ].includes(response.body.status);
          if (
            response.body.status !== "failed" &&
            !isWalletRequiresAction &&
            response.body.setup_future_usage === "off_session" &&
            (!isBankRedirect || isTerminalSuccessForDeferredPm)
          ) {
            expect(response.body.payment_method_id, "payment_method_id").to.not
              .be.null;
          }

          // Lets mitUsingPMId know whether the connector actually supports
          // mandates, or was silently downgraded to on_session.
          globalState.set(
            "mandateSetupFutureUsage",
            response.body.setup_future_usage
          );

          if (requestBody.mandate_data === null) {
            // For wallet mandates that return requires_customer_action, payment_method_id may be null initially.
            // It will be populated after handleWalletRedirection and retrieved in subsequent retrievePaymentCallTest.
            if (response.body.payment_method_id) {
              globalState.set(
                "paymentMethodId",
                response.body.payment_method_id
              );
            }
          } else {
            expect(response.body).to.have.property("mandate_id");
            globalState.set("mandateId", response.body.mandate_id);
          }

          if (response.body.connector_transaction_id) {
            globalState.set(
              "connectorTransactionId",
              response.body.connector_transaction_id
            );
          }

          if (response.body.capture_method === "automatic") {
            expect(response.body).to.have.property("mandate_id");
            if (response.body.authentication_type === "three_ds") {
              if (response.body.status !== "succeeded") {
                let nextActionUrl = null;
                if (
                  response.body.status === "failed" ||
                  !response.body.next_action
                ) {
                  cy.log(
                    `No next_action to handle for payment status: ${response.body.status} — verifying expected error against resData.body below`
                  );
                } else if (response.body.next_action.type === "invoke_ddc") {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("invoke_ddc");
                  nextActionUrl = response.body.next_action.ddc_data.iframe_url;
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.ddc_data.iframe_url
                  );
                } else {
                  expect(response.body)
                    .to.have.property("next_action")
                    .to.have.property("redirect_to_url");
                  nextActionUrl = response.body.next_action.redirect_to_url;
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                }
                cy.log(nextActionUrl);
              }
              // Response body key comparison runs for all three_ds paths, including succeeded status
              // — the redirect URL is extracted above when status !== succeeded, but all response keys are verified here
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              if (
                response.body.status !== "succeeded" &&
                response.body.next_action &&
                response.body.next_action.redirect_to_url
              ) {
                globalState.set(
                  "nextActionUrl",
                  response.body.next_action.redirect_to_url
                );
              }
              globalState.set(
                "paymentMethodType",
                requestBody.payment_method_type
              );
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.deep.equal(
                  response.body[key]
                );
                if (
                  response.body.setup_future_usage === "off_session" &&
                  response.body.mandate_id === null &&
                  response.body.status === "succeeded" &&
                  globalState.get("connectorId") !== "peachpayments" &&
                  globalState.get("connectorId") !== "tsys_transit" &&
                  requestBody.mandate_data !== null
                ) {
                  expect(
                    response.body.connector_mandate_id,
                    "connector_mandate_id"
                  ).to.not.be.null;
                }
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else if (
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.authentication_type === "three_ds") {
              if (response.body.status !== "succeeded") {
                let nextActionUrl = null;
                if (
                  response.body.status === "failed" ||
                  !response.body.next_action
                ) {
                  cy.log(
                    `No next_action to handle for payment status: ${response.body.status} — verifying expected error against resData.body below`
                  );
                } else if (response.body.next_action.type === "invoke_ddc") {
                  expect(response.body.next_action)
                    .to.have.property("type")
                    .to.equal("invoke_ddc");
                  nextActionUrl = response.body.next_action.ddc_data.iframe_url;
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.ddc_data.iframe_url
                  );
                } else {
                  expect(response.body)
                    .to.have.property("next_action")
                    .to.have.property("redirect_to_url");
                  nextActionUrl = response.body.next_action.redirect_to_url;
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                }
                cy.log(nextActionUrl);
              }
              // Response body key comparison runs for all three_ds paths, including succeeded status
              // — the redirect URL is extracted above when status !== succeeded, but all response keys are verified here
              for (const key in resData.body) {
                if (
                  key === "payment_method_data" &&
                  shouldAssertAuthCode(globalState)
                ) {
                  expect(response.body[key], [key]).to.not.be.empty;
                  expect(
                    response.body[key]?.card?.auth_code,
                    "payment_method_data.card.auth_code"
                  ).to.be.a("string").and.not.be.empty;
                } else {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              if (
                response.body.status !== "succeeded" &&
                response.body.next_action &&
                response.body.next_action.redirect_to_url
              ) {
                globalState.set(
                  "nextActionUrl",
                  response.body.next_action.redirect_to_url
                );
              }
              globalState.set(
                "paymentMethodType",
                requestBody.payment_method_type
              );
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.deep.equal(
                  response.body[key]
                );
                if (
                  response.body.setup_future_usage === "off_session" &&
                  response.body.mandate_id === null &&
                  response.body.status === "succeeded" &&
                  globalState.get("connectorId") !== "peachpayments" &&
                  globalState.get("connectorId") !== "tsys_transit" &&
                  requestBody.mandate_data !== null
                ) {
                  expect(
                    response.body.connector_mandate_id,
                    "connector_mandate_id"
                  ).to.not.be.null;
                }
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });

      if (validatedConfigs?.POLL_AFTER && response.status === 200) {
        cy.pollPaymentStatusCallTest(globalState).then(() => {
          expect(
            globalState.get("polledPaymentStatus"),
            "CIT payment status after polling"
          ).to.equal("succeeded");
        });
      }
    });
  }
);

Cypress.Commands.add(
  "mitForMandatesCallTest",
  (requestBody, data, confirm, capture_method, globalState) => {
    // Skip if no mandate_id was created — the router only sets one when
    // the connector genuinely supports mandates (payment_response.rs).
    if (!globalState.get("mandateId")) {
      cy.log(
        `Skipping mitForMandatesCallTest: no mandate_id was created for connector ${globalState.get("connectorId")} (likely downgraded to on_session)`
      );
      return;
    }

    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};
    const configInfo = execConfig(validateConfig(configs));
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    // Copy request data from config
    for (const key in reqData) {
      // Skip split_payments here - it will be added conditionally below
      if (key !== "split_payments") {
        requestBody[key] = reqData[key];
      }
    }

    const merchant_connector_id = globalState.get(
      `${configInfo.merchantConnectorPrefix}Id`
    );

    requestBody.confirm = confirm;
    requestBody.capture_method = capture_method;
    requestBody.customer_id = globalState.get("customerId");
    requestBody.mandate_id = globalState.get("mandateId");
    requestBody.profile_id = profile_id;

    // Include split_payments only for stripeconnect connector
    // This handles Stripe Connect flows where split_payments is defined in the connector config
    if (reqData?.split_payments && supportsSplitPayments(globalState)) {
      requestBody.split_payments = reqData.split_payments;
    }

    globalState.set("paymentAmount", requestBody.amount);
    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          assertPaymentChannel(
            response,
            reqData,
            data?.skipPaymentChannelAssertion
          );
          globalState.set("paymentID", response.body.payment_id);
          if (response.body.payment_method_data) {
            expect(response.body.payment_method_data, "payment_method_data").to
              .not.be.empty;
          }
          const expectedConnector = getOriginalConnectorName(
            globalState.get("connectorId")
          );
          expect(response.body.connector, "connector").to.equal(
            expectedConnector
          );
          expect(merchant_connector_id, "connector_id").to.equal(
            response.body.merchant_connector_id
          );
          expect(response.body.customer, "customer").to.not.be.empty;
          expect(response.body.profile_id, "profile_id").to.not.be.null;
          expect(response.body.payment_method_id, "payment_method_id").to.not.be
            .null;

          if (response.body.capture_method === "automatic") {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              const nextActionUrl = response.body.next_action.redirect_to_url;
              cy.log(nextActionUrl);
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else if (
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              const nextActionUrl = response.body.next_action.redirect_to_url;
              cy.log(nextActionUrl);
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else if (response.status === 400) {
          if (response.body.error.message === "Mandate Validation Failed") {
            expect(response.body.error.code).to.equal("HE_03");
            expect(response.body.error.message).to.equal(
              "Mandate Validation Failed"
            );
            expect(response.body.error.reason).to.equal(
              "request amount is greater than mandate amount"
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

// Generic microdeposit verification for bank debit mandates
Cypress.Commands.add("verifyAchMicrodepositCallTest", (globalState) => {
  const connectorTransactionId = globalState.get("connectorTransactionId");
  const connectorId = globalState.get("connectorId");
  const connectorAuthFilePath = globalState.get("connectorAuthFilePath");

  if (!connectorTransactionId) {
    cy.task(
      "cli_log",
      "No connector_transaction_id found, skipping microdeposit verification"
    );
    return;
  }

  // Read auth file to get provider credentials using the shared getValueByKey helper
  cy.readFile(connectorAuthFilePath).then((jsonContent) => {
    const { authDetails } = getValueByKey(
      JSON.stringify(jsonContent),
      connectorId
    );
    const microdepositConfig = MICRODEPOSIT_CONFIG[connectorId];

    if (!microdepositConfig) {
      cy.task(
        "cli_log",
        `No microdeposit config for connector: ${connectorId}, skipping verification`
      );
      return;
    }

    if (!authDetails?.connector_account_details?.api_key) {
      cy.task(
        "cli_log",
        "Provider credentials not found, skipping verification"
      );
      return;
    }

    const apiKey = authDetails.connector_account_details.api_key;

    const providerBaseUrl = microdepositConfig.providerBaseUrl.startsWith(
      "http"
    )
      ? microdepositConfig.providerBaseUrl
      : `https://${microdepositConfig.providerBaseUrl}`;

    cy.task("cli_log", `Fetching payment intent for microdeposit verification`);

    cy.request({
      method: "GET",
      url: `${providerBaseUrl}/v1/payment_intents/${connectorTransactionId}`,
      headers: {
        Authorization: `Bearer ${apiKey}`,
      },
      failOnStatusCode: false,
    }).then((result) => {
      if (result.status !== 200) {
        cy.task("cli_log", `Failed to fetch payment intent: ${result.status}`);
        return;
      }

      const hostedVerificationUrl =
        result.body.next_action?.verify_with_microdeposits
          ?.hosted_verification_url;

      if (!hostedVerificationUrl) {
        cy.task("cli_log", "No verification required or already verified");
        return;
      }

      cy.task("cli_log", `Verifying microdeposit at: ${hostedVerificationUrl}`);
      cy.handleMicrodepositVerification({
        hostedUrl: hostedVerificationUrl,
        origin: microdepositConfig.origin,
        inputSelector: microdepositConfig.inputSelector,
        verificationCode: microdepositConfig.verificationCode,
      });
    });
  });
});

Cypress.Commands.add(
  "mitUsingPMId",
  (
    requestBody,
    data,
    confirm,
    capture_method,
    globalState,
    connector_agnostic_mit
  ) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
      ResponseCustom: resDataCustom,
    } = data || {};

    const validatedConfigs = validateConfig(configs);
    if (validatedConfigs?.TRIGGER_SKIP) {
      cy.log(
        `Skipping mitUsingPMId for connector: ${globalState.get("connectorId")}`
      );
      return;
    }

    if (validatedConfigs?.POLL_BEFORE) {
      cy.pollPaymentStatusCallTest(globalState).then(() => {
        expect(
          globalState.get("polledPaymentStatus"),
          "CIT payment status before MIT"
        ).to.equal("succeeded");
      });
    }

    // Skip if the connector was downgraded to on_session (set by
    // citForMandatesCallTest) — no real recurring capability to test.
    if (globalState.get("mandateSetupFutureUsage") !== "off_session") {
      cy.log(
        `Skipping mitUsingPMId: CIT's setup_future_usage was not "off_session" for connector ${globalState.get("connectorId")} (likely downgraded)`
      );
      return;
    }

    const configInfo = execConfig(validatedConfigs);
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);

    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const customerId = globalState.get("customerId");
    const paymentMethodId = globalState.get("paymentMethodId");
    const url = `${baseUrl}/payments`;

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }

    globalState.set("paymentAmount", requestBody.amount);
    requestBody.capture_method = capture_method;
    requestBody.confirm = confirm;
    requestBody.customer_id = customerId;
    requestBody.profile_id = profileId;
    requestBody.recurring_details.data = paymentMethodId;
    cy.request({
      method: "POST",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          assertPaymentChannel(
            response,
            reqData,
            data?.skipPaymentChannelAssertion
          );
          globalState.set("paymentID", response.body.payment_id);

          if (response.body.status === "failed") {
            expect(
              response.body.connector_transaction_id,
              "connector_transaction_id"
            ).to.be.null;
          } else {
            expect(
              response.body.connector_transaction_id,
              "connector_transaction_id"
            ).to.not.be.null;
          }

          if (
            response.body.payment_method_id &&
            typeof response.body.payment_method_id === "string"
          ) {
            expect(
              response.body.payment_method_id,
              "payment_method_id"
            ).to.include("pm_").and.to.not.be.null;

            const allowedActiveStatuses = [
              "succeeded",
              "requires_capture",
              "partially_captured",
            ];

            if (allowedActiveStatuses.includes(response.body.status)) {
              expect(response.body.status, "response status").to.be.oneOf(
                allowedActiveStatuses
              );

              if (!configs.skipPaymentMethodStatusAssertion) {
                expect(
                  response.body.payment_method_status,
                  "payment_method_status for active status"
                ).to.equal("active");
              }

              if (connector_agnostic_mit) {
                expect(
                  response.body.connector_mandate_id,
                  "connector_mandate_id for active status"
                ).to.be.null;
              } else {
                expect(
                  response.body.connector_mandate_id,
                  "connector_mandate_id for active status"
                ).to.exist.and.not.be.null;
              }
            } else {
              expect(response.body.status, "response status").to.not.be.oneOf(
                allowedActiveStatuses
              );

              if (!configs.skipPaymentMethodStatusAssertion) {
                expect(
                  response.body.payment_method_status,
                  "payment_method_status for inactive status"
                ).to.equal("inactive");

                // connector_mandate_id is a persistent reference to the
                // mandate/token at the connector, not a per-attempt field —
                // one failed/non-terminal charge on an otherwise-valid
                // mandate does not null it out. Only asserted alongside
                // payment_method_status, since both rest on the same
                // (connector-specific) assumption that a non-active payment
                // status implies the mandate itself was invalidated.
                expect(
                  response.body.connector_mandate_id,
                  "connector_mandate_id for inactive status"
                ).to.be.null;
              }
            }
          }

          // Some connectors' sandboxes decline a recurring MIT
          // non-deterministically (observed on Airwallex: the exact same
          // request sometimes succeeds, sometimes comes back "failed", with
          // nothing in the request explaining the difference). Rather than
          // assert the configured success Response strictly regardless of
          // what actually came back, compare against ResponseCustom (when
          // the config defines one) whenever the payment failed — the same
          // Response/ResponseCustom split already used elsewhere (e.g. the
          // Void call in 23-Variations.cy.js), just picked here by the
          // actual outcome instead of upfront by the spec.
          const expectedBody =
            response.body.status === "failed" && resDataCustom
              ? resDataCustom.body
              : resData.body;

          if (response.body.capture_method === "automatic") {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              const nextActionUrl = response.body.next_action.redirect_to_url;
              cy.log(nextActionUrl);
              for (const key in expectedBody) {
                expect(expectedBody[key], [key]).to.equal(response.body[key]);
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in expectedBody) {
                expect(expectedBody[key], [key]).to.equal(response.body[key]);
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else if (
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              const nextActionUrl = response.body.next_action.redirect_to_url;
              cy.log(nextActionUrl);
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "mitUsingNTID",
  (requestBody, data, confirm, capture_method, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};
    const configInfo = execConfig(validateConfig(configs));
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }

    const ntidFromCit = globalState.get("networkTransactionId");
    if (
      ntidFromCit &&
      requestBody.recurring_details?.type ===
        "network_transaction_id_and_card_details" &&
      typeof requestBody.recurring_details?.data === "object" &&
      requestBody.recurring_details.data !== null
    ) {
      requestBody.recurring_details.data.network_transaction_id = ntidFromCit;
    }

    requestBody.confirm = confirm;
    requestBody.capture_method = capture_method;
    requestBody.profile_id = profileId;

    // Keep paymentAmount in sync so retrievePaymentCallTest's amount assertion
    // matches the MIT payment (mirrors mitUsingPMId).
    globalState.set("paymentAmount", requestBody.amount);

    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const url = `${baseUrl}/payments`;

    cy.request({
      method: "POST",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );

          globalState.set("paymentID", response.body.payment_id);

          if (response.body.capture_method === "automatic") {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              const nextActionUrl = response.body.next_action.redirect_to_url;
              cy.log(nextActionUrl);
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else if (
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            if (response.body.authentication_type === "three_ds") {
              expect(response.body)
                .to.have.property("next_action")
                .to.have.property("redirect_to_url");
              const nextActionUrl = response.body.next_action.redirect_to_url;
              cy.log(nextActionUrl);
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else if (response.body.authentication_type === "no_three_ds") {
              for (const key in resData.body) {
                expect(resData.body[key], [key]).to.equal(response.body[key]);
              }
            } else {
              throw new Error(
                `Invalid authentication type ${response.body.authentication_type}`
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("listMandateCallTest", (globalState) => {
  // Same signal as mitForMandatesCallTest — nothing to list without a
  // real mandate_id.
  if (!globalState.get("mandateId")) {
    cy.log(
      `Skipping listMandateCallTest: no mandate_id was created for connector ${globalState.get("connectorId")} (likely downgraded to on_session)`
    );
    return;
  }

  const customerId = globalState.get("customerId");
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/customers/${customerId}/mandates`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      let i = 0;
      for (i in response.body) {
        if (response.body[i].mandate_id === globalState.get("mandateId")) {
          expect(response.body[i].status).to.equal("active");
        }
      }
    });
  });
});

Cypress.Commands.add("revokeMandateCallTest", (globalState) => {
  const mandateId = globalState.get("mandateId");
  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/mandates/revoke/${mandateId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.body.status === 200) {
        expect(response.body.status).to.equal("revoked");
      } else if (response.body.status === 400) {
        expect(response.body.reason).to.equal(
          "Mandate has already been revoked"
        );
      }
    });
  });
});

Cypress.Commands.add("mandateGETCallTest", (globalState) => {
  const mandateId = globalState.get("mandateId");
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/mandates/${mandateId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.status, "status_code").to.equal(200);
      expect(response.body).to.have.property("mandate_id", mandateId);
      expect(response.body).to.have.property("status", "active");
      expect(response.body).to.have.property("payment_method", "bank_debit");
    });
  });
});

Cypress.Commands.add(
  "handleRedirection",
  (globalState, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    let nextActionUrl = globalState.get("nextActionUrl");

    if (isRecordMode() || isReplayMode()) {
      // Cassettes recorded from a non-3DS scenario won't carry a next_action
      // URL; fall back to example.com so replay can still burn the
      // step-counter slot and reach later assertions.
      if (!nextActionUrl) {
        cy.task(
          "cli_log",
          "handleRedirection: nextActionUrl missing — falling back to https://example.com"
        );
        nextActionUrl = "https://example.com";
      }

      if (isRecordMode()) {
        mockRecord3ds(
          globalState,
          nextActionUrl,
          expectedRedirection,
          handleRedirection
        );
        return;
      }

      mockReplay3ds(globalState, connectorId, nextActionUrl);
      return;
    }

    if (!nextActionUrl) {
      cy.task(
        "cli_log",
        "handleRedirection: nextActionUrl missing — skipping (frictionless 3DS)"
      );
      return;
    }

    handleRedirection(
      "three_ds",
      {
        redirectionUrl: new URL(nextActionUrl),
        expectedUrl: new URL(expectedRedirection),
      },
      connectorId,
      globalState.get("paymentMethodType")
    );
  }
);

Cypress.Commands.add(
  "handleCardRedirectRedirection",
  (globalState, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");
    if (!nextActionUrl) {
      cy.task(
        "cli_log",
        "handleCardRedirectRedirection: nextActionUrl missing — skipping"
      );
      return;
    }

    if (isRecordMode()) {
      mockRecord3ds(
        globalState,
        nextActionUrl,
        expectedRedirection,
        handleRedirection
      );
      return;
    }

    if (isReplayMode()) {
      mockReplay3ds(globalState, connectorId, nextActionUrl);
      return;
    }

    handleRedirection(
      "card_redirect",
      {
        redirectionUrl: new URL(nextActionUrl),
        expectedUrl: new URL(expectedRedirection),
      },
      connectorId,
      globalState.get("paymentMethodType")
    );
  }
);

Cypress.Commands.add(
  "handleBankRedirectRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = getConnectorIdForRedirect(globalState);
    const nextActionUrl = globalState.get("nextActionUrl");

    // explicitly restricting `sofort` payment method by adyen from running as it stops other tests from running
    // trying to handle that specific case results in stripe 3ds tests to fail
    if (connectorId === "adyen" && paymentMethodType === "sofort") {
      return;
    }

    if (isRecordMode()) {
      if (!nextActionUrl) return;
      mockRecordBankRedirect(
        globalState,
        nextActionUrl,
        expectedRedirection,
        paymentMethodType,
        handleRedirection
      );
      return;
    }

    if (isReplayMode()) {
      mockReplayBankRedirect(globalState, connectorId);
      return;
    }

    if (skipRedirectionInMockServer("handleBankRedirectRedirection")) {
      return;
    }

    cy.task(
      "cli_log",
      `handleBankRedirectRedirection: connector=${connectorId}, paymentMethodType=${paymentMethodType}, nextActionUrl=${nextActionUrl}`
    );

    // Some connectors (e.g. adyen sepa_bank_debit) complete the payment
    // synchronously without a next_action redirect URL.
    if (!nextActionUrl) {
      cy.task(
        "cli_log",
        `Skipping redirect: no nextActionUrl for ${connectorId} ${paymentMethodType} — payment already completed`
      );
      return;
    }

    // Some connectors return a data: URI (QR code) instead of a navigable URL.
    // Detect this generically from the URL scheme rather than hardcoding connector IDs.
    if (nextActionUrl.startsWith("data:")) {
      handleQRCodeRedirection(nextActionUrl);
      return;
    }

    const expectedUrl = new URL(expectedRedirection);
    const redirectionUrl = new URL(nextActionUrl);

    // Wrap in cy.then() so that commands enqueued by handleRedirection
    // (especially cy.origin() calls for PayJustNow) are chained inline
    // and complete before subsequent test steps (Retrieve Payment, Refund).
    cy.then(() => {
      handleRedirection(
        "bank_redirect",
        { redirectionUrl, expectedUrl },
        connectorId,
        paymentMethodType
      );
    });
  }
);

Cypress.Commands.add(
  "handleBankTransferRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");
    const nextActionType = globalState.get("nextActionType");

    if (skipRedirectionInMockServer("handleBankTransferRedirection")) {
      return;
    }

    const expectedUrl = new URL(expectedRedirection);
    let redirectionUrl = null;
    try {
      redirectionUrl = new URL(nextActionUrl);
    } catch {
      /* banktransfer may not have redirection url */
    }

    handleRedirection(
      "bank_transfer",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType,
      {
        nextActionType,
      }
    );
  }
);

Cypress.Commands.add(
  "handleRewardRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");

    if (skipRedirectionInMockServer("handleRewardRedirection")) {
      return;
    }

    const expectedUrl = new URL(expectedRedirection);
    const redirectionUrl = new URL(nextActionUrl);

    handleRedirection(
      "reward",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType
    );
  }
);

Cypress.Commands.add(
  "handleCryptoRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");

    if (skipRedirectionInMockServer("handleCryptoRedirection")) {
      return;
    }

    const expectedUrl = new URL(expectedRedirection);
    const redirectionUrl = new URL(nextActionUrl);

    handleRedirection(
      "crypto",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType
    );
  }
);

Cypress.Commands.add(
  "handleWalletRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");

    if (skipRedirectionInMockServer("handleWalletRedirection")) {
      return;
    }

    if (!nextActionUrl) {
      cy.task(
        "cli_log",
        `Skipping wallet redirection: no redirect URL for ${paymentMethodType}`
      );
      return;
    }

    // Some connectors return a data: URI (QR code) instead of a navigable URL.
    // Detect this generically from the URL scheme rather than hardcoding connector IDs.
    if (nextActionUrl.startsWith("data:")) {
      handleQRCodeRedirection(nextActionUrl);
      return;
    }

    let redirectionUrl;
    try {
      redirectionUrl = new URL(nextActionUrl);
    } catch {
      cy.task(
        "cli_log",
        `Skipping wallet redirection: invalid redirect URL for ${paymentMethodType} (nextActionUrl=${nextActionUrl})`
      );
      return;
    }

    if (redirectionUrl.hostname === "null") {
      cy.task(
        "cli_log",
        `Skipping wallet redirection: null hostname in redirect URL for ${paymentMethodType} (nextActionUrl=${nextActionUrl})`
      );
      return;
    }

    const expectedUrl = new URL(expectedRedirection);

    handleRedirection(
      "bank_redirect",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType
    );
  }
);

Cypress.Commands.add(
  "handlePayLaterRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");

    // Support calling with just globalState (defaults used when spec omits extra args)
    const resolvedPaymentMethodType =
      paymentMethodType || globalState.get("paymentMethodType");
    const resolvedExpectedRedirection =
      expectedRedirection || "https://example.com";

    const expectedUrl = new URL(resolvedExpectedRedirection);
    const redirectionUrl = new URL(nextActionUrl);

    handleRedirection(
      "pay_later",
      { redirectionUrl, expectedUrl },
      connectorId,
      resolvedPaymentMethodType,
      { globalState }
    );
  }
);

Cypress.Commands.add(
  "handleAffirmRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");

    const expectedUrl = new URL(expectedRedirection);
    const redirectionUrl = new URL(nextActionUrl);

    handleRedirection(
      "affirm_pay_later",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType,
      { globalState }
    );
  }
);

Cypress.Commands.add(
  "handlePaymentLinkCardRedirection",
  (globalState, cardData, expectedOutcome = "success") => {
    const paymentLinkUrl = globalState.get("paymentLinkUrl");

    if (!paymentLinkUrl) {
      cy.task("cli_log", "Skipping: No payment link URL available");
      return;
    }

    if (RequestBodyUtils.isCI()) {
      cy.task(
        "cli_log",
        "Skipping card UI interaction in CI - payment link SDK iframe automation not supported in headless mode"
      );
      return;
    }

    const connectorId = globalState.get("connectorId") || "stripe";
    const redirectionUrl = new URL(paymentLinkUrl);
    const expectedUrl = new URL("https://example.com/return");

    handleRedirection(
      "payment_link_card",
      { redirectionUrl, expectedUrl },
      connectorId,
      null,
      { cardData, expectedOutcome }
    );
  }
);

Cypress.Commands.add(
  "confirmRealTimePaymentCallTest",
  (confirmBody, data, confirm, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const paymentIntentID = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    for (const key in reqData) {
      confirmBody[key] = reqData[key];
    }
    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profile_id;

    globalState.set("paymentMethodType", confirmBody.payment_method_type);

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentIntentID}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("paymentID", paymentIntentID);

          validateErrorMessage(response, resData);

          if (
            response.body.capture_method === "automatic" ||
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            switch (response.body.payment_method_type) {
              case "duit_now":
                if (response.body.connector === "fiuu")
                  expect(response.body)
                    .to.have.property("next_action")
                    .and.have.nested.property("image_data_url").and.not.be.null;
                for (const key in resData.body) {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
                if (response.body.connector === "iatapay") {
                  expect(response.body)
                    .to.have.property("next_action")
                    .to.have.property("redirect_to_url");
                  globalState.set(
                    "nextActionUrl",
                    response.body.next_action.redirect_to_url
                  );
                }
                break;

              case "qris":
                for (const key in resData.body) {
                  expect(resData.body[key], [key]).to.deep.equal(
                    response.body[key]
                  );
                }
                if (response.body.status === "requires_customer_action") {
                  expect(response.body)
                    .to.have.property("next_action")
                    .and.have.nested.property("image_data_url").and.not.be.null;
                  globalState.set(
                    "image_data_url",
                    response.body.next_action.image_data_url
                  );
                  globalState.set("nextActionType", "image_data_url");
                }
                break;

              default:
                expect(response.body)
                  .to.have.property("next_action")
                  .to.have.property("image_data_url");
                globalState.set(
                  "image_data_url",
                  response.body.next_action.redirect_to_url
                );
                globalState.set("nextActionType", "image_data_url");
                break;
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "confirmRewardCallTest",
  (confirmBody, data, confirm, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const paymentIntentID = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    for (const key in reqData) {
      confirmBody[key] = reqData[key];
    }
    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profile_id;

    globalState.set("paymentMethodType", confirmBody.payment_method_type);

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentIntentID}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("paymentID", paymentIntentID);

          validateErrorMessage(response, resData);

          if (
            response.body.capture_method === "automatic" ||
            response.body.capture_method === "manual" ||
            response.body.capture_method === "manual_multiple"
          ) {
            expect(response.body)
              .to.have.property("next_action")
              .to.have.property("redirect_to_url");
            globalState.set(
              "nextActionUrl",
              response.body.next_action.redirect_to_url
            );
            globalState.set("nextActionType", "redirect_to_url");

            for (const key in resData.body) {
              expect(resData.body[key], [key]).to.deep.equal(
                response.body[key]
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "confirmVoucherCallTest",
  (confirmBody, data, confirm, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const paymentIntentID = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    for (const key in reqData) {
      confirmBody[key] = reqData[key];
    }
    confirmBody.client_secret = globalState.get("clientSecret");
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profile_id;

    globalState.set("paymentMethodType", confirmBody.payment_method_type);

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${paymentIntentID}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("publishableKey"),
      },
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("paymentID", paymentIntentID);

          validateErrorMessage(response, resData);

          if (
            response.body.capture_method === "automatic" ||
            response.body.capture_method === "manual"
          ) {
            if (response.body.next_action) {
              if (response.body.next_action.display_voucher_information) {
                globalState.set(
                  "nextActionType",
                  "display_voucher_information"
                );
              } else if (response.body.next_action.redirect_to_url) {
                globalState.set(
                  "nextActionUrl",
                  response.body.next_action.redirect_to_url
                );
                globalState.set("nextActionType", "redirect_to_url");
              }
            }

            for (const key in resData.body) {
              expect(resData.body[key], [key]).to.deep.equal(
                response.body[key]
              );
            }
          } else {
            throw new Error(
              `Invalid capture method ${response.body.capture_method}`
            );
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "handleVoucherRedirection",
  (globalState, paymentMethodType, expectedRedirection) => {
    const connectorId = globalState.get("connectorId");
    const DISPLAY_ONLY_VOUCHERS = {
      adyen: ["boleto", "oxxo", "alfamart", "indomaret"],
      dlocal: ["boleto", "alfamart", "indomaret"],
    };
    const connectorDisplayOnly = DISPLAY_ONLY_VOUCHERS[connectorId] || [];
    if (connectorDisplayOnly.includes(paymentMethodType)) {
      cy.log(
        `Skipping cy.visit() for display-only voucher: ${paymentMethodType} (connector: ${connectorId})`
      );
      return;
    }

    const nextActionType = globalState.get("nextActionType");
    const nextActionUrl = globalState.get("nextActionUrl");

    if (nextActionType === "display_voucher_information" || !nextActionUrl) {
      cy.log(
        `Skipping voucher redirect for ${paymentMethodType} (nextActionType: ${nextActionType}). ` +
          `Voucher information is displayed in the API response.`
      );
      return;
    }

    if (RequestBodyUtils.isCI()) {
      cy.task(
        "cli_log",
        `Skipping voucher redirect for ${paymentMethodType} in CI environment. ` +
          `Voucher payment is validated via Retrieve Payment.`
      );
      return;
    }

    const expectedUrl = new URL(expectedRedirection);
    const redirectionUrl = new URL(nextActionUrl);

    handleRedirection(
      "voucher",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType
    );
  }
);

Cypress.Commands.add(
  "handleUpiRedirection",
  (globalState, paymentMethodType, expected_redirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");

    if (skipRedirectionInMockServer("handleUpiRedirection")) {
      return;
    }

    const expectedUrl = new URL(expected_redirection);
    const redirectionUrl = new URL(nextActionUrl);

    handleRedirection(
      "upi",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType
    );
  }
);

Cypress.Commands.add(
  "handlePayLaterRedirection",
  (globalState, paymentMethodType, expected_redirection) => {
    const connectorId = globalState.get("connectorId");
    const nextActionUrl = globalState.get("nextActionUrl");

    if (skipRedirectionInMockServer("handlePayLaterRedirection")) {
      return;
    }

    const expectedUrl = new URL(expected_redirection);
    const redirectionUrl = new URL(nextActionUrl);

    handleRedirection(
      "pay_later",
      { redirectionUrl, expectedUrl },
      connectorId,
      paymentMethodType
    );
  }
);

Cypress.Commands.add("listCustomerPMCallTest", (globalState, order = 0) => {
  // PM_FLOW=modular + PM_CARD_MODE=raw_card: served by the modular service
  if (isModularPmFlow(globalState)) {
    return cy.modularListCustomerPMCallTest(globalState, order);
  }

  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");
  const customerId = globalState.get("customerId");
  const url = `${baseUrl}/customers/${customerId}/payment_methods`;

  cy.request({
    method: "GET",
    url: url,
    headers: {
      "api-key": apiKey,
      "Content-Type": "application/json",
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");

      // Validate response has payment methods
      if (response.body.customer_payment_methods[order]?.payment_token) {
        const paymentToken =
          response.body.customer_payment_methods[order].payment_token;
        const cardInfo = response.body.customer_payment_methods[order].card;
        const paymentMethodId =
          response.body.customer_payment_methods[order].payment_method_id;
        const lastUsedAt =
          response.body.customer_payment_methods[order].last_used_at;

        globalState.set("paymentMethodId", paymentMethodId);
        globalState.set("paymentToken", paymentToken);

        if (cardInfo) {
          expect(cardInfo.expiry_year, "expiry_year").to.not.be.null;
          expect(cardInfo.card_holder_name, "card_holder_name").to.not.be.null;
        }

        // allow a small buffer for clock skew between the server and the
        // test runner — last_used_at can otherwise land at or after the
        // local Date.now() even though it was genuinely set in the past
        expect(new Date(lastUsedAt).getTime(), "last_used_at").to.be.lessThan(
          Date.now() + 5000
        ).and.to.not.be.null;

        // For order > 0, validate payment methods are ordered by last_used_at
        if (order > 0) {
          const prevLastUsedAt =
            response.body.customer_payment_methods[0].last_used_at;
          expect(
            new Date(prevLastUsedAt).getTime(),
            "last_used_at ordering"
          ).to.be.greaterThan(new Date(lastUsedAt).getTime());
        }
      } else {
        expect(response.body)
          .to.have.property("customer_payment_methods")
          .to.be.an("array").and.empty;
      }

      // Validate other payment method properties
      for (const arrayCount in response.body.customer_payment_methods) {
        const paymentMethod =
          response.body.customer_payment_methods[arrayCount];

        expect(
          globalState.get("customerId"),
          `${arrayCount} customer_id`
        ).to.equal(paymentMethod.customer_id);

        expect(
          paymentMethod.payment_token,
          `${arrayCount} payment_token`
        ).to.include("token_").and.not.be.null;

        expect(
          paymentMethod.payment_method_id,
          `${arrayCount} payment_method_id`
        ).to.include("pm_").and.not.be.null;

        expect(paymentMethod.payment_method, `${arrayCount} payment_method`).to
          .not.be.null;

        expect(
          paymentMethod.payment_method_type,
          `${arrayCount} payment_method_type`
        ).to.not.be.null;

        expect(paymentMethod.last_used_at, `${arrayCount} last_used_at`).to.not
          .be.null;
      }
    });
  });
});

Cypress.Commands.add("listCustomerPMByClientSecret", (globalState, data) => {
  const clientSecret = globalState.get("clientSecret");
  const setupFutureUsage = globalState.get("setupFutureUsage");

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/customers/payment_methods?client_secret=${clientSecret}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("publishableKey"),
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.body.customer_payment_methods[0]?.payment_token) {
        const paymentToken =
          response.body.customer_payment_methods[0].payment_token;
        const paymentMethodId =
          response.body.customer_payment_methods[0].payment_method_id;
        globalState.set("paymentToken", paymentToken);
        globalState.set("paymentMethodId", paymentMethodId);
        expect(
          response.body.customer_payment_methods[0].payment_method_id,
          "payment_method_id"
        ).to.not.be.null;

        // Use config data if provided, otherwise fall back to setupFutureUsage logic
        if (data?.Response?.body?.requires_cvv !== undefined) {
          expect(
            response.body.customer_payment_methods[0].requires_cvv,
            "requires_cvv"
          ).to.equal(data.Response.body.requires_cvv);
        } else if (setupFutureUsage === "off_session") {
          expect(
            response.body.customer_payment_methods[0].requires_cvv,
            "requires_cvv"
          ).to.be.false;
        } else if (setupFutureUsage === "on_session") {
          expect(
            response.body.customer_payment_methods[0].requires_cvv,
            "requires_cvv"
          ).to.be.true;
        }
      } else {
        // We only get an empty array if something's wrong. One exception is a 4xx when no customer exist but it is handled in the test
        expect(response.body)
          .to.have.property("customer_payment_methods")
          .to.be.an("array").and.empty;
      }
    });
  });
});

Cypress.Commands.add(
  "listRefundCallTest",
  (requestBody, globalState, connectedMerchantId) => {
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/refunds/list`,
      headers,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        expect(response.body.data).to.be.an("array").and.not.empty;
      });
    });
  }
);

// Platform-level refund list — GET /refunds/platform/list
// queryParams: query parameters for the list call (e.g. { refund_id, limit })
// expected: {
//   status: expected HTTP status (default 200),
//   error: { type, code, message } — JSON error body assertions (IR_49 / IR_01),
//   rawError: exact message for plain-text query-deserialize 400s,
//   count / totalCount: exact count / total_count assertions,
//   empty: expect count=0, total_count=0 and data=[],
//   nonEmpty: expect at least one refund in data,
//   match: { field: value } — every returned refund must match,
//   contains: { field: value } — at least one returned refund must match,
//   notContains: { field: value } — no returned refund may match,
//   minRefundAmount / maxRefundAmount: refund_amount range assertions,
//   omitApiKey: send the request without the api-key header,
// }
Cypress.Commands.add(
  "platformRefundListCallTest",
  (queryParams, expected, globalState, connectedMerchantId) => {
    const {
      status: expectedStatus = 200,
      error: expectedError,
      rawError: expectedRawError,
      count: expectedCount,
      totalCount: expectedTotalCount,
      empty: expectEmpty = false,
      nonEmpty: expectNonEmpty = false,
      match: expectedMatch,
      contains: expectedContains,
      notContains: expectedNotContains,
      minRefundAmount,
      maxRefundAmount,
      omitApiKey = false,
    } = expected || {};

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (omitApiKey) {
      delete headers["api-key"];
    }

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/refunds/platform/list`,
      headers,
      qs: queryParams,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);

        if (expectedRawError) {
          // Pagination validation failures fail query deserialization
          // before auth and return a plain-text body
          expect(response.body).to.be.a("string");
          expect(response.body).to.equal(expectedRawError);
          return;
        }

        if (expectedStatus !== 200) {
          expect(response.body.error.type).to.equal(expectedError.type);
          expect(response.body.error.code).to.equal(expectedError.code);
          expect(response.body.error.message).to.equal(expectedError.message);
          return;
        }

        expect(response.headers["content-type"]).to.include("application/json");
        expect(response.body.count).to.be.a("number");
        expect(response.body.total_count).to.be.a("number");
        expect(response.body.data).to.be.an("array");
        expect(response.body.data).to.have.lengthOf(response.body.count);

        if (expectEmpty) {
          expect(response.body.count).to.equal(0);
          expect(response.body.total_count).to.equal(0);
          expect(response.body.data).to.be.empty;
          return;
        }

        if (expectNonEmpty) {
          expect(response.body.count).to.be.at.least(1);
          expect(response.body.data).to.not.be.empty;
        }

        // Platform attribution: every refund in the platform list is
        // attributed to the platform merchant, including refunds initiated
        // by connected merchants with their own api keys
        const platformMerchantId = globalState.get("platformMerchantId");
        response.body.data.forEach((refund, index) => {
          expect(refund.merchant_id, `merchant_id at index ${index}`).to.equal(
            platformMerchantId
          );
        });

        if (expectedMatch) {
          for (const key in expectedMatch) {
            response.body.data.forEach((refund, index) => {
              expect(refund[key], `${key} at index ${index}`).to.equal(
                expectedMatch[key]
              );
            });
          }
        }

        if (expectedContains) {
          for (const key in expectedContains) {
            const isPresent = response.body.data.some(
              (refund) => refund[key] === expectedContains[key]
            );
            expect(
              isPresent,
              `at least one refund with ${key} = ${expectedContains[key]}`
            ).to.be.true;
          }
        }

        if (expectedNotContains) {
          for (const key in expectedNotContains) {
            const isPresent = response.body.data.some(
              (refund) => refund[key] === expectedNotContains[key]
            );
            expect(
              isPresent,
              `no refund with ${key} = ${expectedNotContains[key]}`
            ).to.be.false;
          }
        }

        if (minRefundAmount !== undefined) {
          response.body.data.forEach((refund, index) => {
            expect(
              refund.refund_amount,
              `refund_amount at index ${index}`
            ).to.be.at.least(minRefundAmount);
          });
        }

        if (maxRefundAmount !== undefined) {
          response.body.data.forEach((refund, index) => {
            expect(
              refund.refund_amount,
              `refund_amount at index ${index}`
            ).to.be.at.most(maxRefundAmount);
          });
        }

        if (expectedCount !== undefined) {
          expect(response.body.count).to.equal(expectedCount);
        }

        if (expectedTotalCount !== undefined) {
          expect(response.body.total_count).to.equal(expectedTotalCount);
        }

        // Results are ordered by modified_at descending
        for (let i = 1; i < response.body.data.length; i++) {
          expect(
            new Date(response.body.data[i - 1].modified_at).getTime(),
            "modified_at ordering (descending)"
          ).to.be.at.least(
            new Date(response.body.data[i].modified_at).getTime()
          );
        }
      });
    });
  }
);

// Platform-level refund filters — GET /refunds/platform/filter
// expected: {
//   status: expected HTTP status (default 200),
//   error: { type, code, message } — JSON error body assertions (IR_49 / IR_01),
// }
Cypress.Commands.add(
  "platformRefundFilterCallTest",
  (expected, globalState, connectedMerchantId) => {
    const { status: expectedStatus = 200, error: expectedError } =
      expected || {};

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    if (connectedMerchantId) {
      headers["x-connected-merchant-id"] = connectedMerchantId;
    }

    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/refunds/platform/filter`,
      headers,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);

        if (expectedStatus !== 200) {
          expect(response.body.error.type).to.equal(expectedError.type);
          expect(response.body.error.code).to.equal(expectedError.code);
          expect(response.body.error.message).to.equal(expectedError.message);
          return;
        }

        expect(response.headers["content-type"]).to.include("application/json");

        // The connector map is keyed by connector name and lists the
        // labeled connector accounts configured under the platform's
        // connected merchants
        const connectorName = globalState.get("connectorId");
        expect(response.body.connector).to.be.an("object");
        expect(response.body.connector).to.have.property(connectorName);

        const connectorAccounts = response.body.connector[connectorName];
        expect(connectorAccounts).to.be.an("array").and.not.empty;

        const merchantConnectorIds = connectorAccounts.map(
          (connectorAccount) => connectorAccount.merchant_connector_id
        );
        expect(merchantConnectorIds).to.include(
          globalState.get("connectorIdCm1")
        );
        expect(merchantConnectorIds).to.include(
          globalState.get("connectorIdCm2")
        );
        // The standard merchant's connector is out of platform scope
        expect(merchantConnectorIds).to.not.include(
          globalState.get("connectorIdSm")
        );

        connectorAccounts.forEach((connectorAccount, index) => {
          expect(
            connectorAccount.connector_type,
            `connector_type at index ${index}`
          ).to.equal("payment_processor");
        });

        // Currency and refund_status filter enums
        expect(response.body.currency).to.be.an("array").and.not.empty;
        expect(response.body.currency).to.include("USD");
        expect(response.body.refund_status).to.deep.equal([
          "failure",
          "manual_review",
          "pending",
          "success",
          "transaction_failure",
        ]);
      });
    });
  }
);

Cypress.Commands.add(
  "createConfirmPayoutTest",
  (createConfirmPayoutBody, data, confirm, auto_fulfill, globalState) => {
    const { Request: reqData, Response: resData } = data || {};

    for (const key in reqData) {
      createConfirmPayoutBody[key] = reqData[key];
    }
    injectGotymePayoutBankTransfer(createConfirmPayoutBody, globalState);
    createConfirmPayoutBody.auto_fulfill = auto_fulfill;
    createConfirmPayoutBody.confirm = confirm;
    createConfirmPayoutBody.customer_id = globalState.get("customerId");
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    return cy
      .request({
        method: "POST",
        url: `${globalState.get("baseUrl")}/payouts/create`,
        headers,
        failOnStatusCode: false,
        body: createConfirmPayoutBody,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        cy.wrap(response).then(() => {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          if (response.status === 200) {
            globalState.set("payoutAmount", createConfirmPayoutBody.amount);
            globalState.set("payoutID", response.body.payout_id);
            if (response.body.client_secret) {
              globalState.set(
                "payoutClientSecret",
                response.body.client_secret
              );
            }
            if (response.body.payout_method_id) {
              globalState.set("payoutMethodId", response.body.payout_method_id);
            }
            for (const key in resData.body) {
              expect(resData.body[key]).to.deep.equal(response.body[key]);
            }
          } else {
            defaultErrorHandler(response, resData);
          }
          return response;
        });
      });
  }
);

Cypress.Commands.add(
  "createConfirmWithTokenPayoutTest",
  (createConfirmPayoutBody, data, confirm, auto_fulfill, globalState) => {
    const { Request: reqData, Response: resData } = data || {};

    for (const key in reqData) {
      createConfirmPayoutBody[key] = reqData[key];
    }
    createConfirmPayoutBody.customer_id = globalState.get("customerId");
    createConfirmPayoutBody.payout_token = globalState.get("paymentToken");
    createConfirmPayoutBody.auto_fulfill = auto_fulfill;
    createConfirmPayoutBody.confirm = confirm;
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payouts/create`,
      headers,
      failOnStatusCode: false,
      body: createConfirmPayoutBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          globalState.set("payoutAmount", createConfirmPayoutBody.amount);
          globalState.set("payoutID", response.body.payout_id);
          for (const key in resData.body) {
            expect(resData.body[key]).to.deep.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "createConfirmWithPayoutMethodIdTest",
  (createConfirmPayoutBody, data, confirm, auto_fulfill, globalState) => {
    const { Request: reqData, Response: resData } = data || {};

    for (const key in reqData) {
      createConfirmPayoutBody[key] = reqData[key];
    }
    createConfirmPayoutBody.customer_id = globalState.get("customerId");
    createConfirmPayoutBody.auto_fulfill = auto_fulfill;
    createConfirmPayoutBody.confirm = confirm;
    createConfirmPayoutBody.payout_method_id = globalState.data.paymentMethodId;
    delete createConfirmPayoutBody.payout_token;
    delete createConfirmPayoutBody.payout_method_data;
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payouts/create`,
      headers,
      failOnStatusCode: false,
      body: createConfirmPayoutBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          globalState.set("payoutAmount", createConfirmPayoutBody.amount);
          globalState.set("payoutID", response.body.payout_id);
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "fulfillPayoutCallTest",
  (payoutFulfillBody, data, globalState) => {
    const { Response: resData } = data || {};

    payoutFulfillBody.payout_id = globalState.get("payoutID");
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payouts/${globalState.get("payoutID")}/fulfill`,
      headers,
      failOnStatusCode: false,
      body: payoutFulfillBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

/**
 * Confirms an existing payout. Set clientAuth=true to verify that publishable
 * keys and client secrets are rejected; merchant API keys remain supported.
 * Config Request fields are merged onto the body, including an explicit null
 * client_secret when testing a request without a client secret.
 */
Cypress.Commands.add(
  "confirmPayoutCallTest",
  (payoutConfirmBody, data, clientAuth, globalState) => {
    const { Request: reqData, Response: resData } = data || {};
    const payout_id = globalState.get("payoutID");

    for (const key in reqData) {
      payoutConfirmBody[key] = reqData[key];
    }

    if (clientAuth) {
      if (!("client_secret" in reqData)) {
        payoutConfirmBody.client_secret = globalState.get("payoutClientSecret");
      }
    } else {
      delete payoutConfirmBody.client_secret;
    }

    const headers = {
      "Content-Type": "application/json",
      "api-key": clientAuth
        ? globalState.get("publishableKey")
        : globalState.get("apiKey"),
    };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payouts/${payout_id}/confirm`,
      headers,
      failOnStatusCode: false,
      body: payoutConfirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        expect(response.status).to.equal(resData.status);

        if (response.status === 200) {
          if (resData.body) {
            for (const key in resData.body) {
              expect(resData.body[key], [key]).to.deep.equal(
                response.body[key]
              );
            }
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "pollPayoutStatusCallTest",
  (
    globalState,
    terminalStatuses = ["success", "failed", "cancelled"],
    maxAttempts = 2,
    intervalMs = 30000
  ) => {
    const payout_id = globalState.get("payoutID");
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    const poll = (attempt) => {
      cy.request({
        method: "GET",
        url: `${globalState.get("baseUrl")}/payouts/${payout_id}`,
        headers,
        failOnStatusCode: false,
      }).then((response) => {
        const status = response.body?.status;
        cy.task(
          "cli_log",
          `pollPayoutStatusCallTest: attempt ${attempt}/${maxAttempts}, status=${status}`
        );
        globalState.set("polledPayoutStatus", status);

        if (terminalStatuses.includes(status) || attempt >= maxAttempts) {
          if (!terminalStatuses.includes(status)) {
            cy.task(
              "cli_log",
              `pollPayoutStatusCallTest: gave up after ${maxAttempts} attempts - payout ${payout_id} still '${status}' (expected one of: ${terminalStatuses.join(", ")})`
            );
          }
          return;
        }

        cy.wait(intervalMs);
        poll(attempt + 1);
      });
    };

    poll(1);
  }
);

Cypress.Commands.add(
  "updatePayoutCallTest",
  (payoutConfirmBody, data, auto_fulfill, globalState) => {
    const { Response: resData } = data || {};

    payoutConfirmBody.confirm = true;
    payoutConfirmBody.auto_fulfill = auto_fulfill;

    cy.request({
      method: "PUT",
      url: `${globalState.get("baseUrl")}/payouts/${globalState.get("payoutID")}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: payoutConfirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

// Fetches the current payout and asserts against an `expected` shape:
// - top-level or one-level-nested (e.g. `frm_message.frm_status`) keys are
//   compared with `.to.equal`
// - `expected.greaterThan` / `expected.notEqual` take dotted paths for the
//   handful of non-deterministic/negative checks (e.g. `frm_message.frm_score`)
//   that a plain equality can't express.
// Centralizes the pre-FRM payout assertions used across
// `Payout/00009-PayoutFrm.cy.js` so scenario-specific expectations live in
// connector configs (e.g. `GotymeSanlam.js`) instead of the spec file.
Cypress.Commands.add("verifyPayoutFrmDetails", (globalState, expected = {}) => {
  const getByPath = (obj, path) =>
    path.split(".").reduce((value, key) => value?.[key], obj);

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/payouts/${globalState.get("payoutID")}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);
    Object.entries(expected).forEach(([key, value]) => {
      if (key === "greaterThan") {
        Object.entries(value).forEach(([path, threshold]) => {
          expect(getByPath(response.body, path)).to.be.greaterThan(threshold);
        });
        return;
      }

      if (key === "notEqual") {
        Object.entries(value).forEach(([path, notExpected]) => {
          expect(getByPath(response.body, path)).to.not.equal(notExpected);
        });
        return;
      }

      if (value !== null && typeof value === "object") {
        Object.entries(value).forEach(([nestedKey, nestedValue]) => {
          expect(response.body[key]?.[nestedKey]).to.equal(nestedValue);
        });
      } else {
        expect(response.body[key]).to.equal(value);
      }
    });
  });
});

Cypress.Commands.add("retrievePayoutCallTest", (globalState, data) => {
  const payout_id = globalState.get("payoutID");
  const resBody = data?.Response?.body || {};
  if (!payout_id) {
    throw new Error(
      "retrieve-payout-call-test: payout_id is not set in global state; the preceding create/confirm payout step must have failed"
    );
  }
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/payouts/${payout_id}?force_sync=true`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body.payout_id).to.equal(payout_id);
      expect(response.body.amount).to.equal(globalState.get("payoutAmount"));
      for (const key in resBody) {
        expect(response.body[key]).to.deep.equal(resBody[key]);
      }
    });
  });
});

// User API calls
Cypress.Commands.add("signupUserWithMerchant", (namePrefix, globalState) => {
  const baseUrl = globalState.get("baseUrl");
  // crypto.randomInt is Node-only; use rejection sampling over getRandomValues
  // (available in the browser) to avoid modulo bias.
  const randomBuf = new Uint32Array(1);
  const maxUnbiased = Math.floor(0xffffffff / 10000) * 10000;
  let randomWord;
  do {
    crypto.getRandomValues(randomBuf);
    randomWord = randomBuf[0];
  } while (randomWord >= maxUnbiased);
  const randomPart = randomWord % 10000;
  const uniqueSuffix = `${Date.now()}${randomPart}`;
  const email = `cypress_${namePrefix.toLowerCase()}_${uniqueSuffix}@cypresstest.in`;
  const password = `Cypress@${uniqueSuffix}`;

  cy.request({
    method: "POST",
    url: `${baseUrl}/user/signup_with_merchant_id`,
    headers: {
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    body: {
      email,
      password,
      company_name: `${namePrefix}${uniqueSuffix}`,
      name: namePrefix,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status !== 200) {
        throw new Error(
          `signup_with_merchant_id failed with status: "${response.status}" and message: "${JSON.stringify(response.body)}"`
        );
      }
      globalState.set("email", email);
      globalState.set("password", password);
    });
  });
});
// Below 3 commands should be called in sequence to login a user
Cypress.Commands.add("userLogin", (globalState) => {
  const baseUrl = globalState.get("baseUrl");
  const queryParams = `token_only=true`;
  const signinBody = {
    email: globalState.get("email"),
    password: globalState.get("password"),
  };
  const url = `${baseUrl}/user/v2/signin?${queryParams}`;

  cy.request({
    method: "POST",
    url: url,
    headers: {
      "Content-Type": "application/json",
    },
    body: signinBody,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        if (response.body.token_type === "totp") {
          expect(response.body, "totp_token").to.have.property("token").and.to
            .not.be.empty;

          const totpToken = response.body.token;
          if (!totpToken) {
            throw new Error("No token received from login");
          }
          globalState.set("totpToken", totpToken);
        }
      } else {
        throw new Error(
          `User login call failed to get totp token with status: "${response.status}" and message: "${response.body.error.message}"`
        );
      }
    });
  });
});
Cypress.Commands.add("terminate2Fa", (globalState) => {
  // Define the necessary variables and constant
  const baseUrl = globalState.get("baseUrl");
  const queryParams = `skip_two_factor_auth=true`;
  const apiKey = globalState.get("totpToken");
  const url = `${baseUrl}/user/2fa/terminate?${queryParams}`;

  cy.request({
    method: "GET",
    url: url,
    headers: {
      Authorization: `Bearer ${apiKey}`,
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        if (response.body.token_type === "user_info") {
          expect(response.body, "user_info_token").to.have.property("token").and
            .to.not.be.empty;

          const userInfoToken = response.body.token;
          if (!userInfoToken) {
            throw new Error("No user info token received");
          }
          globalState.set("userInfoToken", userInfoToken);
        }
      } else {
        throw new Error(
          `2FA terminate call failed with status: "${response.status}" and message: "${response.body.error.message}"`
        );
      }
    });
  });
});
Cypress.Commands.add("userInfo", (globalState) => {
  // Define the necessary variables and constant
  const baseUrl = globalState.get("baseUrl");
  const userInfoToken = globalState.get("userInfoToken");
  const url = `${baseUrl}/user`;

  if (!userInfoToken) {
    throw new Error("No user info token available");
  }

  cy.request({
    method: "GET",
    url: url,
    headers: {
      Authorization: `Bearer ${userInfoToken}`,
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body, "merchant_id").to.have.property("merchant_id").and
          .to.not.be.empty;
        expect(response.body, "organization_id").to.have.property("org_id").and
          .to.not.be.empty;
        expect(response.body, "profile_id").to.have.property("profile_id").and
          .to.not.be.empty;

        globalState.set("merchantId", response.body.merchant_id);
        globalState.set("organizationId", response.body.org_id);
        globalState.set("profileId", response.body.profile_id);

        globalState.set("userInfoToken", userInfoToken);
      } else {
        throw new Error(
          `User login call failed to fetch user info with status: "${response.status}" and message: "${response.body.error.message}"`
        );
      }
    });
  });
});

// Specific to routing tests
Cypress.Commands.add("ListMcaByMid", (globalState) => {
  const merchantId = globalState.get("merchantId");
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/account/${merchantId}/connectors`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
      "X-Merchant-Id": merchantId,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    expect(response.headers["content-type"]).to.include("application/json");

    if (Array.isArray(response.body) && response.body.length > 0) {
      let payoutMcaId = null;
      let payoutProfileId = null;

      response.body.forEach((connector) => {
        const connectorName = connector.connector_name;
        if (connectorName) {
          globalState.set(
            `${connectorName}McaId`,
            connector.merchant_connector_id
          );
        }
        if (connector.connector_type === "payout_processor" && !payoutMcaId) {
          payoutMcaId = connector.merchant_connector_id;
          payoutProfileId = connector.profile_id;
        }
      });

      globalState.set(
        "currentConnectorMcaId",
        payoutMcaId || response.body[0].merchant_connector_id
      );
      // profileId always tracks the first connector's profile (payment profile),
      // so payment routing tests are unaffected when a payout connector is present.
      // payoutProfileId is stored separately and used only for payout routing configs.
      globalState.set("profileId", response.body[0].profile_id);
      if (payoutProfileId) {
        globalState.set("payoutProfileId", payoutProfileId);
      }
    }
  });
});

// Verifies that a payout was routed to the expected connector and MCA
Cypress.Commands.add("verifyPayoutRoutingConnector", (globalState) => {
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/payouts/${globalState.get("payoutID")}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    expect(response.body.connector).to.equal(globalState.get("connectorId"));
    expect(response.body.merchant_connector_id).to.equal(
      globalState.get("currentConnectorMcaId")
    );
  });
});

Cypress.Commands.add(
  "addRoutingConfig",
  (routingBody, data, type, routing_data, globalState) => {
    const { Request: reqData, Response: resData } = data || {};

    // clone to avoid mutating the shared fixture object across tests
    const body = JSON.parse(JSON.stringify(routingBody));

    for (const key in reqData) {
      body[key] = reqData[key];
    }
    // use payout profile for payout routing configs, otherwise use payment profile
    if (
      reqData &&
      reqData.transaction_type === "payout" &&
      globalState.get("payoutProfileId")
    ) {
      body.profile_id = globalState.get("payoutProfileId");
    } else {
      body.profile_id = globalState.get("profileId");
    }
    body.algorithm.type = type;
    body.algorithm.data = routing_data;

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/routing`,
      headers: {
        "api-key": globalState.get("apiKey"),
        "Content-Type": "application/json",
      },
      failOnStatusCode: false,
      body: body,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          expect(response.body).to.have.property("id");
          globalState.set("routingConfigId", response.body.id);
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("activateRoutingConfig", (data, globalState) => {
  const { Request: reqData, Response: resData } = data || {};
  const routing_config_id = globalState.get("routingConfigId");
  const body = {};
  if (reqData && reqData.transaction_type) {
    body.transaction_type = reqData.transaction_type;
  }

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/routing/${routing_config_id}/activate`,
    headers: {
      "api-key": globalState.get("apiKey"),
      "Content-Type": "application/json",
    },
    body: body,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");

      if (response.status === 200) {
        expect(response.body.id).to.equal(routing_config_id);
        for (const key in resData.body) {
          expect(resData.body[key]).to.equal(response.body[key]);
        }
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add("retrieveRoutingConfig", (data, globalState) => {
  const { Response: resData } = data || {};
  const routing_config_id = globalState.get("routingConfigId");

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/routing/${routing_config_id}`,
    headers: {
      "api-key": globalState.get("apiKey"),
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");

      if (response.status === 200) {
        expect(response.body.id).to.equal(routing_config_id);
        for (const key in resData.body) {
          expect(resData.body[key]).to.equal(response.body[key]);
        }
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add(
  "addDynamicRoutingConfig",
  (dynamicRoutingBody, data, routingType, routing_data, globalState) => {
    const { Request: reqData, Response: resData } = data || {};
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get("profileId");

    // Success-based dynamic routing uses decision_engine_configs
    // Volume-based routing uses algorithm_for and connectors
    const body = { ...dynamicRoutingBody, ...reqData };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}/dynamic_routing/${routingType}/create?enable=dynamic_connector_selection`,
      headers: {
        "api-key": globalState.get("apiKey"),
        "Content-Type": "application/json",
      },
      failOnStatusCode: false,
      body: body,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          expect(response.body).to.have.property("id");
          globalState.set("routingConfigId", response.body.id);
          for (const key in resData.body) {
            expect(resData.body[key]).to.deep.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "deactivateDynamicRoutingConfig",
  (routingType, data, globalState) => {
    const { Response: resData } = data || {};
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get("profileId");

    const dynamicRoutingUrl = `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}/dynamic_routing/${routingType}/create?enable=none`;

    cy.request({
      method: "POST",
      url: dynamicRoutingUrl,
      headers: {
        "api-key": globalState.get("apiKey"),
        "Content-Type": "application/json",
      },
      failOnStatusCode: false,
      body: {},
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          for (const key in resData.body) {
            expect(resData.body[key]).to.deep.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "createSurchargeDSLConfig",
  (surchargeBody, data, globalState) => {
    const { Response: resData } = data || {};
    const profileId = globalState.get("profileId");

    if (surchargeBody && surchargeBody.program) {
      surchargeBody.program.profile_id = profileId;
    }

    cy.request({
      method: "PUT",
      url: `${globalState.get("baseUrl")}/routing/decision/surcharge`,
      headers: {
        ...(globalState.get("userInfoToken")
          ? { Authorization: `Bearer ${globalState.get("userInfoToken")}` }
          : {
              "api-key": globalState.get("apiKey"),
            }),
        "Content-Type": "application/json",
      },
      body: surchargeBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          globalState.set("surchargeDSLConfig", response.body);
          for (const key in resData.body) {
            expect(resData.body[key]).to.deep.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "evaluateRoutingRule",
  (data, evaluate_params, globalState) => {
    const { Response: resData } = data || {};
    const profileId = globalState.get("profileId");
    const expectedConnector = evaluate_params.expectedConnector;

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/routing/rule/evaluate`,
      headers: {
        "api-key": globalState.get("apiKey"),
        "Content-Type": "application/json",
      },
      body: {
        created_by: profileId,
        parameters: evaluate_params.parameters,
        fallback_output: evaluate_params.fallback_output || [],
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          expect(response.body).to.have.property("status", "success");
          expect(response.body).to.have.property("evaluated_output");
          expect(response.body).to.have.property("eligible_connectors");
          expect(response.body.evaluated_output).to.be.an("array");

          if (expectedConnector) {
            const connectors = response.body.evaluated_output.map(
              (c) => c.connector
            );
            expect(connectors).to.include(expectedConnector);
          }

          globalState.set("routingEvaluateResult", response.body);
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("deactivateRoutingConfig", (data, globalState) => {
  const { Request: reqData, Response: resData } = data || {};

  const body = { ...reqData };
  body.profile_id = globalState.get("profileId");

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/routing/deactivate`,
    headers: {
      "api-key": globalState.get("apiKey"),
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
    body: body,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");

      if (response.status === 200) {
        for (const key in resData.body) {
          expect(resData.body[key]).to.deep.equal(response.body[key]);
        }
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add("retrieveSurchargeDSLConfig", (data, globalState) => {
  const { Response: resData } = data || {};

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/routing/decision/surcharge`,
    headers: {
      ...(globalState.get("userInfoToken")
        ? { Authorization: `Bearer ${globalState.get("userInfoToken")}` }
        : {
            "api-key": globalState.get("apiKey"),
          }),
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");

      if (response.status === 200) {
        for (const key in resData.body) {
          expect(resData.body[key]).to.deep.equal(response.body[key]);
        }
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add("deleteSurchargeDSLConfig", (data, globalState) => {
  const { Response: resData } = data || {};

  cy.request({
    method: "DELETE",
    url: `${globalState.get("baseUrl")}/routing/decision/surcharge`,
    headers: {
      ...(globalState.get("userInfoToken")
        ? { Authorization: `Bearer ${globalState.get("userInfoToken")}` }
        : {
            "api-key": globalState.get("apiKey"),
          }),
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        for (const key in resData.body) {
          expect(resData.body[key]).to.deep.equal(response.body[key]);
        }
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add(
  "updateGsmConfig",
  (gsmBody, globalState, step_up_possible) => {
    gsmBody.step_up_possible = step_up_possible;
    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/gsm/update`,
      headers: {
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
      },
      body: gsmBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.body)
            .to.have.property("message")
            .to.equal("card_declined");
          expect(response.body)
            .to.have.property("connector")
            .to.equal("stripe");
          expect(response.body)
            .to.have.property("step_up_possible")
            .to.equal(step_up_possible);
        }
      });
    });
  }
);

Cypress.Commands.add("incrementalAuth", (globalState, data) => {
  const { Request: reqData, Response: resData } = data || {};

  const baseUrl = globalState.get("baseUrl");
  const paymentId = globalState.get("paymentID");
  const apiKey = globalState.get("apiKey");
  const url = `${baseUrl}/payments/${paymentId}/incremental_authorization`;

  cy.request({
    method: "POST",
    url: url,
    headers: {
      "api-key": apiKey,
      "Content-Type": "application/json",
    },
    body: reqData,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body.amount_capturable, "amount_capturable").to.equal(
          resData.body.amount_capturable
        );
        expect(
          response.body.authorization_count,
          "authorization_count"
        ).to.be.a("number").and.not.be.null;
        expect(
          response.body.incremental_authorization_allowed,
          "incremental_authorization_allowed"
        ).to.be.true;
        expect(
          response.body.incremental_authorizations,
          "incremental_authorizations"
        ).to.be.an("array").and.not.be.empty;
        expect(response.body.payment_id, "payment_id").to.equal(paymentId);
        expect(response.body.status, "status").to.equal(resData.body.status);

        for (const key in response.body.incremental_authorizations) {
          expect(response.body.incremental_authorizations[key], "amount")
            .to.have.property("amount")
            .to.be.a("number")
            .to.equal(resData.body.amount).and.not.be.null;
          if (
            response.body.incremental_authorizations[key].status === "failure"
          ) {
            expect(response.body.incremental_authorizations[key], "error_code")
              .to.have.property("error_code")
              .to.be.equal(
                resData.body.incremental_authorizations[key].error_code
              );
            expect(
              response.body.incremental_authorizations[key],
              "error_message"
            )
              .to.have.property("error_message")
              .to.be.equal(
                resData.body.incremental_authorizations[key].error_message
              );
            expect(response.body.incremental_authorizations[key], "status")
              .to.have.property("status")
              .to.equal("failure");
          } else {
            expect(
              response.body.incremental_authorizations[key],
              "error_code"
            ).to.have.property("error_code").to.be.null;
            expect(
              response.body.incremental_authorizations[key],
              "error_message"
            ).to.have.property("error_message").to.be.null;
            expect(response.body.incremental_authorizations[key], "status")
              .to.have.property("status")
              .to.equal("success");
          }
          expect(
            response.body.incremental_authorizations[key],
            "previously_authorized_amount"
          )
            .to.have.property("previously_authorized_amount")
            .to.be.a("number")
            .to.equal(
              response.body.incremental_authorizations[key]
                .previously_authorized_amount
            ).and.not.be.null;
        }
      }
    });
  });
});

Cypress.Commands.add(
  "extendAuthorizationCallTest",
  (requestBody, data, globalState) => {
    const {
      Configs: configs = {},
      Response: resData,
      Request: reqData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const payment_id = globalState.get("paymentID");
    const profile_id = globalState.get(`${configInfo.profilePrefix}Id`);

    requestBody.profile_id = profile_id;

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }

    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments/${payment_id}/extend_authorization`,
      headers,
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          for (const key in resData.body) {
            if (key !== "extended_authorization_expires_at") {
              expect(resData.body[key]).to.equal(response.body[key]);
            }
          }

          expect(response.body.request_extended_authorization).to.equal(true);
          expect(response.body).to.have.property("expires_on");
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "extendAuthorizationPostCallTest",
  (fixtures, globalState) => {
    const connector = globalState.get("connectorId");
    if (connector === "adyen") {
      const data =
        getConnectorDetails(connector)["card_pm"][
          "ExtendAuthorizationNo3DSManual"
        ];
      cy.retrievePaymentCallTest({ globalState, data });
    } else if (connector === "paypal") {
      const data = getConnectorDetails(connector)["card_pm"]["Capture"];
      cy.captureCallTest(fixtures.captureBody, data, globalState);
    }
  }
);

Cypress.Commands.add("setConfigs", (globalState, key, value, requestType) => {
  if (!key || !requestType) {
    throw new Error("Key and requestType are required parameters");
  }

  const REQUEST_CONFIG = {
    CREATE: { method: "POST", useKey: false },
    UPDATE: { method: "POST", useKey: true },
    FETCH: { method: "GET", useKey: true },
    DELETE: { method: "DELETE", useKey: true },
  };

  const config = REQUEST_CONFIG[requestType];
  if (!config) {
    throw new Error(`Invalid requestType: ${requestType}`);
  }

  const baseUrl = globalState.get("baseUrl");
  const url = `${baseUrl}/configs/${config.useKey ? key : ""}`;

  const getRequestBody = {
    CREATE: () => ({ key, value }),
    UPDATE: () => ({ value }),
  };
  const body = getRequestBody[requestType]?.() || undefined;

  cy.request({
    method: config.method,
    url,
    headers: {
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    ...(body && { body }),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body).to.have.property("key").to.equal(key);
        expect(response.body).to.have.property("value").to.equal(value);
      } else {
        Cypress.log({
          name: "setConfigs",
          message: `Failed for key: ${key} → status ${response.status}, message: ${response.body?.error?.message}`,
        });
      }
    });
  });
});

Cypress.Commands.add("setupConfigs", (globalState, key, value) => {
  cy.setConfigs(globalState, key, value, "DELETE");
  cy.setConfigs(globalState, key, value, "CREATE");
});

// Creates a payment intent with an optional X-Integration-Type header and
// asserts the expected status/body for it, via
// connectorDetails.card_pm.IntegrationTypeValidation (Payment/Commons.js) —
// success shape, or the full IR_06 mismatch error (code + message) built
// from the header/merchantConfig actually in effect for this call.
Cypress.Commands.add(
  "integrationTypeChecker",
  (
    createPaymentBody,
    globalState,
    { expectedStatus, header, merchantConfig } = {}
  ) => {
    cy.createPaymentIntentTest(
      createPaymentBody,
      commonConnectorDetails.card_pm.IntegrationTypeValidation(
        expectedStatus,
        header,
        merchantConfig
      ),
      "no_three_ds",
      "automatic",
      globalState,
      undefined,
      header
    );
  }
);

Cypress.Commands.add(
  "paymentUpdate",
  (
    paymentId,
    requestBody,
    globalState,
    { headerValue, expectedStatus, merchantConfig } = {}
  ) => {
    const headers = {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    };
    if (headerValue !== undefined) {
      headers["X-Integration-Type"] = headerValue;
    }

    return cy
      .request({
        method: "POST",
        url: `${globalState.get("baseUrl")}/payments/${paymentId}`,
        headers,
        body: requestBody,
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        expect(response.status).to.equal(expectedStatus);
        if (expectedStatus === 200) {
          expect(response.body.amount).to.equal(requestBody.amount);
        } else {
          expect(response.body).to.have.property("error");
          expect(response.body.error.code).to.equal("IR_06");
          expect(response.body.error.message).to.equal(
            integrationTypeMismatchMessage(headerValue, merchantConfig)
          );
        }
        return cy.wrap(response);
      });
  }
);

// UCS Configuration Commands
Cypress.Commands.add("setupUCSConfigs", (globalState) => {
  cy.setupConfigs(globalState, "ucs_enabled", "true");

  cy.createRolloutConfig(
    globalState,
    "card_Authorize,card_SetupMandate,card_PSync"
  );
});

Cypress.Commands.add("cleanupUCSConfigs", (globalState, connector) => {
  const merchantId = globalState.get("merchantId");
  const rolloutConfigs = [
    `ucs_rollout_config_${merchantId}_${connector}_card_Authorize`,
    `ucs_rollout_config_${merchantId}_${connector}_card_SetupMandate`,
    `ucs_rollout_config_${merchantId}_${connector}_card_PSync`,
  ];

  rolloutConfigs.forEach((key) => {
    cy.setConfigs(globalState, key, "1.0", "DELETE");
  });

  cy.setConfigs(globalState, "ucs_enabled", "true", "DELETE");
});

Cypress.Commands.add(
  "createRolloutConfig",
  (globalState, flow = null, configValueOverride = null) => {
    return createUcsConfigs(globalState, flow, "rollout", configValueOverride);
  }
);

Cypress.Commands.add(
  "createShadowRolloutConfig",
  (globalState, flow = null) => {
    return createUcsConfigs(globalState, flow, "shadow");
  }
);
// Blocklist and Eligibility API Commands
Cypress.Commands.add(
  "blocklistCreateRule",
  (requestBody, cardBin, globalState) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const profileId = globalState.get("profileId");
    const url = `${baseUrl}/blocklist`;

    const body = {
      ...requestBody,
      type: "card_bin",
      data: cardBin,
    };

    cy.request({
      method: "POST",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
        "X-Profile-Id": profileId,
      },
      body: body,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.body)
            .to.have.property("fingerprint_id")
            .to.equal(cardBin);
          expect(response.body)
            .to.have.property("data_kind")
            .to.equal("card_bin");
          expect(response.body).to.have.property("created_at").to.not.be.null;
          globalState.set("blocklistRuleId", response.body.fingerprint_id);
        } else {
          throw new Error(
            `Blocklist create rule failed with status: ${response.status} and message: ${response.body?.error?.message}`
          );
        }
      });
    });
  }
);

Cypress.Commands.add("blocklistDeleteRule", (type, data, globalState) => {
  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");
  const profileId = globalState.get("profileId");
  const url = `${baseUrl}/blocklist`;

  const body = {
    type: type,
    data: data,
  };

  cy.request({
    method: "DELETE",
    url: url,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
      "X-Profile-Id": profileId,
    },
    body: body,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        cy.log(`Blocklist rule deleted for ${type}: ${data}`);
      } else {
        throw new Error(
          `Blocklist delete failed with status: ${response.status} and message: ${response.body?.error?.message}`
        );
      }
    });
  });
});

// Yields true when the eligibility call returns a surcharge calculated by the
// surcharge connector. A connector error (for example no UCS behind the router)
// comes back as a 200 with error_details and a null surcharge_percentage.
Cypress.Commands.add(
  "surchargeServiceAvailabilityCheck",
  (requestBody, data, globalState) => {
    const body = {
      ...requestBody,
      client_secret: globalState.get("clientSecret"),
      ...data?.Request,
    };

    return cy
      .request({
        method: "POST",
        url: `${globalState.get("baseUrl")}/payments/${globalState.get("paymentID")}/eligibility`,
        headers: {
          "Content-Type": "application/json",
          "api-key": globalState.get("publishableKey"),
        },
        body,
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        const surchargeDetails = response.body?.surcharge_details;
        const errorDetails = surchargeDetails?.error_details;
        if (errorDetails) {
          cy.task(
            "cli_log",
            `Surcharge connector error: ${JSON.stringify(errorDetails)}`
          );
        }

        return cy.wrap(
          response.status === 200 &&
            !errorDetails &&
            typeof surchargeDetails?.surcharge_percentage === "number"
        );
      });
  }
);

Cypress.Commands.add(
  "paymentsEligibilityCheck",
  (requestBody, data, globalState) => {
    const { Request: reqData, Response: resData } = data || {};

    const publishableKey = globalState.get("publishableKey");
    const baseUrl = globalState.get("baseUrl");
    const paymentId = globalState.get("paymentID");
    const clientSecret = globalState.get("clientSecret");
    const url = `${baseUrl}/payments/${paymentId}/eligibility`;

    const body = {
      ...requestBody,
      client_secret: clientSecret,
      ...reqData,
    };

    cy.request({
      method: "POST",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": publishableKey,
      },
      body: body,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          expect(response.body)
            .to.have.property("payment_id")
            .to.equal(paymentId);

          // Check for expected response structure based on test case
          if (resData.body.sdk_next_action?.next_action?.deny) {
            expect(response.body).to.have.property("sdk_next_action");
            expect(response.body.sdk_next_action).to.have.property(
              "next_action"
            );
            expect(response.body.sdk_next_action.next_action).to.have.property(
              "deny"
            );
            expect(response.body.sdk_next_action.next_action.deny)
              .to.have.property("message")
              .to.equal(resData.body.sdk_next_action.next_action.deny.message);
          } else {
            // For non-blocklisted cards, we expect no deny action
            if (response.body.sdk_next_action?.next_action?.deny) {
              throw new Error(
                "Expected no deny action for non-blocklisted card"
              );
            }
          }

          // For external surcharge processors (e.g. InterPayments), the eligibility
          // response carries the computed surcharge. The percentage is pinned by
          // the config and the fee must be that percentage of the payment amount.
          if (resData.body.surcharge_details) {
            expect(response.body, "surcharge_details").to.have.property(
              "surcharge_details"
            );
            const surchargeDetails = response.body.surcharge_details;
            expect(surchargeDetails, "surcharge_details.surcharge_percentage")
              .to.have.property("surcharge_percentage")
              .to.be.a("number");

            // build_surcharge_response always returns a fixed surcharge with no
            // tax on it. The display amounts are in major units (USD: minor / 100).
            expect(
              surchargeDetails.surcharge,
              "surcharge_details.surcharge.type"
            ).to.have.property("type", "fixed");
            expect(
              surchargeDetails.surcharge.value,
              "surcharge_details.surcharge.value"
            ).to.be.a("number");
            expect(
              surchargeDetails.display_surcharge_amount,
              "display_surcharge_amount"
            ).to.be.closeTo(surchargeDetails.surcharge.value / 100, 0.001);
            expect(
              surchargeDetails.display_tax_on_surcharge_amount,
              "display_tax_on_surcharge_amount"
            ).to.equal(0);
            expect(
              surchargeDetails.display_total_surcharge_amount,
              "display_total_surcharge_amount"
            ).to.be.closeTo(
              surchargeDetails.display_surcharge_amount +
                surchargeDetails.display_tax_on_surcharge_amount,
              0.001
            );

            const expectedPercentage =
              resData.body.surcharge_details.surcharge_percentage;
            if (expectedPercentage !== undefined) {
              expect(
                surchargeDetails.surcharge_percentage,
                "surcharge_details.surcharge_percentage"
              ).to.equal(expectedPercentage);
            }
            // The fee is the percentage of the payment amount, to the minor unit.
            expect(
              surchargeDetails.surcharge.value,
              "surcharge value is the percentage of the amount"
            ).to.be.closeTo(
              (globalState.get("paymentAmount") *
                surchargeDetails.surcharge_percentage) /
                100,
              1
            );
          }
        } else {
          throw new Error(
            `Eligibility check failed with status: ${response.status} and message: ${response.body?.error?.message}`
          );
        }
      });
    });
  }
);

Cypress.Commands.add(
  "paymentsOfferEligibilityCheck",
  (requestBody, data, globalState) => {
    const { Request: reqData, Response: resData } = data || {};

    const publishableKey = globalState.get("publishableKey");
    const baseUrl = globalState.get("baseUrl");
    const paymentId = globalState.get("paymentID");
    const clientSecret = globalState.get("clientSecret");
    const url = `${baseUrl}/payments/${paymentId}/eligibility`;

    const body = {
      ...requestBody,
      client_secret: clientSecret,
      ...reqData,
    };

    cy.request({
      method: "POST",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": publishableKey,
      },
      body: body,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          expect(response.body)
            .to.have.property("payment_id")
            .to.equal(paymentId);

          if (resData?.body?.amount_details) {
            expect(response.body).to.have.property("amount_details");
            for (const key in resData.body.amount_details) {
              expect(response.body.amount_details[key], [
                `amount_details.${key}`,
              ]).to.equal(resData.body.amount_details[key]);
            }
          }

          if (resData?.body?.offer_details) {
            expect(response.body).to.have.property("offer_details");
            const expectedOfferDetails = resData.body.offer_details;
            const offerDetails = response.body.offer_details;

            if (expectedOfferDetails.uplifted_offer_quote_ids) {
              expect(
                offerDetails.uplifted_offer_quote_ids,
                "offer_details.uplifted_offer_quote_ids"
              )
                .to.be.an("array")
                .with.length(
                  expectedOfferDetails.uplifted_offer_quote_ids.length
                );
              offerDetails.uplifted_offer_quote_ids.forEach((id) => {
                expect(
                  id,
                  "offer_details.uplifted_offer_quote_ids[].id"
                ).to.be.a("string").and.not.be.empty;
              });
            }

            if (expectedOfferDetails.eligible_offers) {
              expect(
                offerDetails.eligible_offers,
                "offer_details.eligible_offers"
              )
                .to.be.an("array")
                .with.length(expectedOfferDetails.eligible_offers.length);

              offerDetails.eligible_offers.forEach((offer, index) => {
                const expectedOffer =
                  expectedOfferDetails.eligible_offers[index];

                expect(
                  offer.offer_quote_id,
                  "eligible_offers[].offer_quote_id"
                ).to.be.a("string").and.not.be.empty;
                expect(offer.title, "eligible_offers[].title").to.be.a("string")
                  .and.not.be.empty;
                expect(
                  offer.description,
                  "eligible_offers[].description"
                ).to.be.a("string").and.not.be.empty;

                for (const key of ["offer_amount", "currency", "code"]) {
                  if (expectedOffer[key] !== undefined) {
                    expect(offer[key], `eligible_offers[].${key}`).to.equal(
                      expectedOffer[key]
                    );
                  }
                }
              });
            }
          }

          const eligibleOffers =
            response.body.offer_details?.eligible_offers || [];
          if (eligibleOffers.length > 0) {
            globalState.set("offerQuoteId", eligibleOffers[0].offer_quote_id);
          }
        } else {
          throw new Error(
            `Offer eligibility check failed with status: ${response.status} and message: ${response.body?.error?.message}`
          );
        }
      });
    });
  }
);

// With offer_engine.credential_source set to "merchant" (a Superposition
// override), the router only reads Offer Engine credentials from this
// merchant account's own offer_engine_config field, not from any static
// application config.
Cypress.Commands.add("setMerchantOfferEngineConfig", (globalState) => {
  const baseUrl = globalState.get("baseUrl");
  const merchantId = globalState.get("merchantId");
  const offerEngineApiKey = Cypress.env("OFFER_ENGINE_API_KEY");

  if (!offerEngineApiKey) {
    cy.task(
      "cli_log",
      "OFFER_ENGINE_API_KEY is not set; skipping merchant-level Offer Engine config"
    );
    return cy.wrap(null);
  }

  return cy
    .request({
      method: "POST",
      url: `${baseUrl}/accounts/${merchantId}`,
      headers: {
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
      },
      body: {
        merchant_id: merchantId,
        offer_engine_config: {
          api_key: offerEngineApiKey,
          // Offer Engine's own merchant id (distinct from the Hyperswitch
          // merchant id above) — a pre-provisioned Offer Engine account, not
          // something a fresh Cypress-created merchant has a counterpart for.
          merchant_id: "qaoffers",
        },
      },
      failOnStatusCode: false,
    })
    .then((response) => {
      logRequestId(response.headers["x-request-id"]);
      expect(response.status).to.equal(200);
      // offer_engine_config is a write-only Secret field: GET /account/{id}
      // never echoes it back, so there is no way to re-derive "is this
      // merchant configured" from a later read. Record success here instead.
      globalState.set("offerEngineMerchantConfigured", true);
    });
});

Cypress.Commands.add("offerEngineConnectivityCheck", (globalState) => {
  const baseUrl = globalState.get("baseUrl");

  return cy
    .request({
      method: "POST",
      url: `${baseUrl}/offer_engine/connectivity`,
      headers: {
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
      },
      failOnStatusCode: false,
    })
    .then((response) => {
      logRequestId(response.headers["x-request-id"]);

      return cy.wrap(
        response.status === 200 && Boolean(response.body?.reachable)
      );
    });
});

// /offer_engine/connectivity has no merchant context, so when
// offer_engine.credential_source is "merchant" it always resolves to
// enabled: false/reachable: null regardless of whether any merchant has
// valid Offer Engine credentials configured. offer_engine_config is also a
// write-only Secret field (GET /account/{id} never echoes it back), so
// there's no way to re-derive "is this merchant configured" from a read.
// Fall back to whatever setMerchantOfferEngineConfig recorded in
// globalState when it ran during account setup.
Cypress.Commands.add("offerEngineMerchantConfiguredCheck", (globalState) => {
  return cy.wrap(Boolean(globalState.get("offerEngineMerchantConfigured")));
});

// PR #13999: POST /offer_engine/offers/list — the merchant-dashboard browse
// endpoint. Uses the secret api-key (ApiKeyAuth), not the publishable key
// used by the payment-flow eligibility endpoint.
Cypress.Commands.add("browseOffersCall", (requestBody, data, globalState) => {
  const { Request: reqData, Response: resData } = data || {};

  const baseUrl = globalState.get("baseUrl");
  // This route uses ApiKeyAuth (the merchant's own secret key from
  // apiKeyCreateTest), not adminApiKey (platform-level, admin-only routes).
  const apiKey = globalState.get("apiKey");

  const body = {
    ...requestBody,
    ...reqData,
  };

  return cy
    .request({
      method: "POST",
      url: `${baseUrl}/offer_engine/offers/list`,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body,
      failOnStatusCode: false,
    })
    .then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        expect(response.status).to.equal(resData?.status ?? 200);

        if (response.status === 200) {
          expect(response.body).to.have.property("offers");
          expect(response.body.offers).to.be.an("array");

          if (resData?.body?.offers) {
            for (const key in resData.body.offers) {
              const expectedOffer = resData.body.offers[key];
              const actualOffer = response.body.offers[key];
              expect(actualOffer, `offers[${key}]`).to.exist;
              for (const field in expectedOffer) {
                expect(actualOffer[field], `offers[${key}].${field}`).to.equal(
                  expectedOffer[field]
                );
              }
            }
          }
        }
      });
    });
});

// PR #13766 secondary change: when offers are enabled for the merchant/
// profile (and payments.should_perform_eligibility is on), the PML response
// should signal the SDK to run eligibility and block confirm until it
// resolves, via sdk_next_action.
Cypress.Commands.add(
  "paymentMethodListSdkNextActionCheck",
  (globalState, expectedNextAction) => {
    const baseUrl = globalState.get("baseUrl");
    const publishableKey = globalState.get("publishableKey");
    const clientSecret = globalState.get("clientSecret");

    return cy
      .request({
        method: "GET",
        url: `${baseUrl}/account/payment_methods?client_secret=${clientSecret}`,
        headers: {
          "Content-Type": "application/json",
          "api-key": publishableKey,
        },
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        cy.wrap(response).then(() => {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          expect(response.status).to.equal(200);
          expect(response.body).to.have.property("sdk_next_action");
          expect(
            response.body.sdk_next_action.next_action,
            "sdk_next_action.next_action"
          ).to.equal(expectedNextAction.next_action);
          expect(
            response.body.sdk_next_action.should_block_confirm,
            "sdk_next_action.should_block_confirm"
          ).to.equal(expectedNextAction.should_block_confirm);
        });
      });
  }
);

// DDC Race Condition Test Commands
Cypress.Commands.add(
  "ddcServerSideRaceConditionTest",
  (confirmData, globalState) => {
    const ddcConfig = confirmData.DDCConfig;
    const nextActionUrl = globalState.get("nextActionUrl");
    expect(nextActionUrl, "router-issued DDC page URL").to.be.a("string").and
      .not.be.empty;

    cy.request({
      url: nextActionUrl,
      followRedirect: false,
      retryOnNetworkFailure: false,
      log: false,
    }).then((page) => {
      const document = new DOMParser().parseFromString(page.body, "text/html");
      const completeUrl = document.body.getAttribute("data-callback-url");
      expect(completeUrl, "router-issued DDC callback URL").to.be.a("string")
        .and.not.be.empty;

      cy.request({
        method: "GET",
        url: completeUrl,
        qs: {
          [ddcConfig.collectionReferenceParam]: ddcConfig.firstSubmissionValue,
        },
        failOnStatusCode: false,
        followRedirect: false,
        retryOnNetworkFailure: false,
        log: false,
      }).then((firstResponse) => {
        if (
          firstResponse.status === 400 &&
          firstResponse.body?.error?.message?.includes("No eligible connector")
        ) {
          throw new Error(
            `Connector configuration issue detected. Response: ${JSON.stringify(firstResponse.body)}`
          );
        }

        expect(firstResponse.status).to.be.oneOf([200, 302]);
        cy.log(`First request status: ${firstResponse.status}`);

        cy.request({
          method: "GET",
          url: completeUrl,
          qs: {
            [ddcConfig.collectionReferenceParam]:
              ddcConfig.secondSubmissionValue,
          },
          failOnStatusCode: false,
          followRedirect: false,
          retryOnNetworkFailure: false,
          log: false,
        }).then((secondResponse) => {
          cy.log(`Second request status: ${secondResponse.status}`);

          expect(secondResponse.status, "DDC token cannot be reused").to.eq(
            401
          );

          cy.log(
            "✅ Server-side race condition protection verified - second submission properly rejected"
          );
        });
      });
    });
  }
);

Cypress.Commands.add(
  "ddcClientSideRaceConditionTest",
  (confirmData, globalState) => {
    const ddcConfig = confirmData.DDCConfig;
    const nextActionUrl = globalState.get("nextActionUrl");
    expect(nextActionUrl, "router-issued DDC page URL").to.be.a("string").and
      .not.be.empty;

    cy.intercept("GET", nextActionUrl, (req) => {
      req.reply((res) => {
        let modifiedHtml = res.body.toString();
        modifiedHtml = modifiedHtml.replace(
          "</body>",
          ddcConfig.raceConditionScript + "</body>"
        );
        res.send(modifiedHtml);
      });
    }).as("ddcPageWithRaceCondition");

    cy.intercept("GET", /\/redirect\/(?:token\/[^/]+\/)?complete\//).as(
      "ddcSubmission"
    );
    const delayBeforeSubmission = ddcConfig.delayBeforeSubmission || 2000;

    cy.visit(nextActionUrl);
    cy.wait("@ddcPageWithRaceCondition");
    cy.wait("@ddcSubmission");
    cy.wait(delayBeforeSubmission);

    cy.get("@ddcSubmission.all").should("have.length", 1);

    cy.get("@ddcSubmission").then((interception) => {
      const collectionRef =
        interception.request.query[ddcConfig.collectionReferenceParam] || "";
      cy.log(
        `Single submission detected with ${ddcConfig.collectionReferenceParam}: "${collectionRef}"`
      );
    });

    cy.log(
      "✅ Client-side race condition protection verified - only one submission occurred"
    );
  }
);

Cypress.Commands.add("diffCheckResult", (globalState) => {
  // Phase 1: Input Validation
  const validation = validateDiffCheckInput(globalState);
  if (!validation.isValid) {
    return;
  }

  const storedRequestIds = validation.requestIds;
  cy.task(
    "cli_log",
    `Diff check validation started for ${storedRequestIds.length} request ID(s)`
  );

  // Phase 2: Fetch Validation Results
  const validationServiceUrl = validation.validationServiceUrl;

  if (!validationServiceUrl) {
    cy.task(
      "cli_log",
      "VALIDATION_SERVICE_URL is not set. Skipping diff check validation."
    );
    return;
  }

  cy.request({
    method: "GET",
    url: validationServiceUrl,
    headers: {
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    // Handle service unavailability
    if (response.status !== 200) {
      cy.task(
        "cli_log",
        `Validation service unavailable (Status: ${response.status}). Skipping diff check validation.`
      );
      return;
    }

    // Validate response structure
    if (
      !response.body ||
      !response.body.data ||
      !Array.isArray(response.body.data)
    ) {
      cy.task("cli_log", "Invalid response structure from validation service");
      return;
    }

    // Phase 3: Filter and Process Results
    const allResults = response.body.data;
    const matchingResults = filterMatchingResults(allResults, storedRequestIds);

    if (matchingResults.length === 0) {
      cy.task("cli_log", "No matching results found for stored request IDs");
      return;
    }

    // Phase 4: Sequential Processing with Summary
    cy.then(() => {
      function processResultsSequentially(
        results,
        index,
        successCount,
        errorCount
      ) {
        if (index >= results.length) {
          // Final summary
          const message =
            errorCount === 0
              ? `Diff check validation completed: ${successCount} passed, ${errorCount} failed`
              : `Diff check validation completed with failures: ${successCount} passed, ${errorCount} failed`;
          cy.task("cli_log", message);

          // Cleanup processed request IDs
          cleanupProcessedRequestIds(
            globalState,
            matchingResults,
            storedRequestIds
          );
          return;
        }

        const currentResult = results[index];
        return processValidationResult(
          currentResult,
          validationServiceUrl
        ).then((result) => {
          const newSuccessCount = result.success
            ? successCount + 1
            : successCount;
          const newErrorCount = result.success ? errorCount : errorCount + 1;

          return processResultsSequentially(
            results,
            index + 1,
            newSuccessCount,
            newErrorCount
          );
        });
      }

      return processResultsSequentially(matchingResults, 0, 0, 0);
    });
  });
});

Cypress.Commands.add("manualPaymentStatusUpdateTest", (globalState, data) => {
  const requestData = data.Request || data;
  const responseData = data.Response || { status: 200, body: {} };

  const merchantId = globalState.get("merchantId");
  const paymentId = globalState.get("paymentID");
  const completeUrl = `${globalState.get("baseUrl")}/payments/${paymentId}/manual-update`;

  const manualUpdateBody = {
    merchant_id: merchantId,
    attempt_id: `${paymentId}_1`,
    attempt_status: requestData.attempt_status,
  };

  if (requestData.error_code) {
    manualUpdateBody.error_code = requestData.error_code;
  }

  if (requestData.error_message) {
    manualUpdateBody.error_message = requestData.error_message;
  }

  if (typeof requestData.amount_captured !== "undefined") {
    manualUpdateBody.amount_captured = requestData.amount_captured;
  }

  cy.request({
    method: "PUT",
    url: completeUrl,
    headers: {
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
      "api-key": globalState.get("apiKey"),
      "X-Merchant-Id": merchantId,
    },
    body: manualUpdateBody,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");

      const expectedStatus = responseData.status || 200;
      expect(response.status).to.eq(expectedStatus);

      if (response.status === 200) {
        expect(response.body.payment_id).to.equal(paymentId);
        expect(response.body.merchant_id).to.equal(merchantId);

        if (responseData.body && responseData.body.attempt_status) {
          expect(response.body.attempt_status).to.equal(
            responseData.body.attempt_status
          );
        }

        if (responseData.body && responseData.body.error_code) {
          expect(response.body.error_code).to.equal(
            responseData.body.error_code
          );
        }

        if (responseData.body && responseData.body.error_message) {
          expect(response.body.error_message).to.equal(
            responseData.body.error_message
          );
        }

        if (
          responseData.body &&
          typeof responseData.body.amount_captured !== "undefined"
        ) {
          expect(response.body.amount_captured, "amount_captured").to.equal(
            responseData.body.amount_captured
          );
        }

        if (
          responseData.body &&
          typeof responseData.body.amount_capturable !== "undefined"
        ) {
          expect(response.body.amount_capturable, "amount_capturable").to.equal(
            responseData.body.amount_capturable
          );
        }
      } else if (responseData.body && responseData.body.error) {
        // Expected error response (e.g. 400/422 IR_06 validation failures).
        // defaultErrorHandler asserts the keys configured in
        // Response.body.error, so it covers both error body shapes: 422
        // validation errors use "type" while 400 deserialize errors use
        // "error_type", and deserialize messages are matched by substring.
        defaultErrorHandler(response, responseData);
      } else {
        throw new Error(
          `Payment Update Call Failed with error code "${response.body.error.code}" error message "${response.body.error.message}"`
        );
      }
    });
  });
});

Cypress.Commands.add(
  "manualPaymentUpdateNegativeTest",
  (globalState, invalidAttemptId) => {
    const merchantId = globalState.get("merchantId");
    const paymentId = globalState.get("paymentID");
    const completeUrl = `${globalState.get("baseUrl")}/payments/${paymentId}/manual-update`;

    const manualUpdateBody = {
      merchant_id: merchantId,
      attempt_id: invalidAttemptId,
      attempt_status: "pending",
    };

    cy.request({
      method: "PUT",
      url: completeUrl,
      headers: {
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
        "api-key": globalState.get("apiKey"),
        "X-Merchant-Id": merchantId,
      },
      body: manualUpdateBody,
      failOnStatusCode: false,
    }).then((response) => {
      expect(response.status).to.be.oneOf([400, 404]);
    });
  }
);

Cypress.Commands.add(
  "manualRefundStatusUpdateTest",
  (globalState, refundManualUpdateRequestBody) => {
    const merchantId = globalState.get("merchantId");
    const refundId = globalState.get("refundId");
    const completeUrl = `${globalState.get("baseUrl")}/refunds/${refundId}/manual-update`;

    cy.request({
      method: "PUT",
      url: completeUrl,
      headers: {
        "Content-Type": "application/json",
        ...getManagementAuthHeaders(globalState),
        "api-key": globalState.get("apiKey"),
        "X-Merchant-Id": merchantId,
      },
      body: {
        merchant_id: merchantId,
        ...refundManualUpdateRequestBody.Request,
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.status).to.eq(200);
        } else {
          throw new Error(
            `Refund Manual Update Call Failed with error code "${response.body?.error?.code}" error message "${response.body?.error?.message}"`
          );
        }
      });
    });
  }
);

Cypress.Commands.add(
  "IncomingWebhookTest",
  (
    globalState,
    webhookBody,
    webhookConfig,
    webhookUrl,
    webhookType = "payment"
  ) => {
    expect(
      typeof webhookUrl === "string" &&
        /\/webhooks\/token\/[^/]+\/[^/]+\/[^/]+\/[^/]+$/.test(webhookUrl),
      "a tokenized webhook URL must be passed in (MCA create returns one as `secure_webhook_url`)"
    ).to.be.true;

    // Resolve the reference ID based on webhook type
    const webhookTypeMap = {
      payment: {
        configKey: "TransactionIdConfig",
        resolveId: (config) =>
          config.source === "paymentAttemptID"
            ? `${globalState.get("paymentID")}_1`
            : globalState.get("connectorTransactionID"),
      },
      refund: {
        configKey: "RefundIdConfig",
        resolveId: (config) =>
          config.source === "refundId"
            ? globalState.get("refundId")
            : globalState.get("connectorRefundId"),
      },
    };

    const { configKey, resolveId } = webhookTypeMap[webhookType];
    const config = webhookConfig[configKey];
    const id = resolveId(config);

    cy.task(
      "cli_log",
      `${webhookType} webhook ID: ${id}, config: ${configKey}`
    );

    if (!id) {
      cy.task(
        "cli_log",
        `Skipping ${webhookType} webhook: ID is not available`
      );

      return;
    }

    setNormalizedValue(webhookBody, config, id);

    const contentType = webhookConfig.contentType || "application/json";

    let body =
      contentType === "application/x-www-form-urlencoded"
        ? Object.entries(webhookBody)
            .map(
              ([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`
            )
            .join("&")
        : stringifyWithBigInt(webhookBody);

    const headers = {
      "Content-Type": contentType,
    };

    const sendRequest = () =>
      cy
        .request({
          method: "POST",
          url: webhookUrl,
          headers,
          body,
          failOnStatusCode: false,
          // Keep the webhook token (a URL path segment) out of the test logs
          log: false,
        })
        .then((response) => {
          logRequestId(response.headers["x-request-id"]);

          if (response.status !== 200) {
            throw new Error(
              `Webhook failed with error code "${response.body?.error?.code}" error message "${response.body?.error?.message}"`
            );
          }

          // The response retains the tokenized request URL, which
          // cy.wrap would log despite `log: false` on the request.
          return cy.wrap(response, { log: false });
        });

    // If signature required
    if (webhookConfig.webhookSecret) {
      const bodyString = JSON.stringify(webhookBody);
      body = bodyString;

      return cy
        .task("hmac_sha256", {
          secret: webhookConfig.webhookSecret,
          message: bodyString,
        })
        .then((signature) => {
          headers[webhookConfig.signatureHeader] =
            `${webhookConfig.signaturePrefix}${signature}`;
        })
        .then(() => sendRequest());
    }

    return sendRequest();
  }
);

// POST to one of the webhook-token admin endpoints of the merchant's active
// connector account. Not logged: rotate and generate reveal a freshly minted
// webhook URL in their response body.
const webhookTokenAdminRequest = (globalState, action) =>
  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/connectors/${globalState.get("merchantConnectorId")}/webhook-token/${action}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
    log: false,
  });

// Mints the connector's first webhook token. Rejected with 400 when one was
// already minted on connector create, which is what `expectedStatus` is for.
Cypress.Commands.add(
  "webhookTokenGenerateCall",
  (globalState, expectedStatus = 200) => {
    return webhookTokenAdminRequest(globalState, "generate").then(
      (response) => {
        logRequestId(response.headers["x-request-id"]);

        expect(response.status).to.eq(expectedStatus);

        // The response body carries the freshly minted webhook URL, which
        // cy.wrap would log despite `log: false` on the request itself.
        return cy.wrap(response, { log: false });
      }
    );
  }
);

// Mints a candidate token. The previous URL stays active until the connector
// is seen calling the new one, so `previousUrl` is asserted to differ rather
// than to be replaced.
Cypress.Commands.add("webhookTokenRotateCall", (globalState, previousUrl) => {
  return webhookTokenAdminRequest(globalState, "rotate").then((response) => {
    logRequestId(response.headers["x-request-id"]);

    expect(response.status).to.eq(200);
    expect(
      isTokenized(response.body.webhook_url),
      "rotate returns a tokenized webhook URL"
    ).to.be.true;

    if (previousUrl) {
      expect(
        response.body.webhook_url === previousUrl,
        "candidate webhook URL differs from the previous one"
      ).to.be.false;
    }

    // The response body carries the freshly minted webhook URL, which
    // cy.wrap would log despite `log: false` on the request itself.
    return cy.wrap(response, { log: false });
  });
});

// Drops the retiring token, if a rotation grace period is in progress.
// `expectedRevoked` is false when nothing was retiring -- which is how a
// candidate that was never promoted is asserted.
Cypress.Commands.add(
  "webhookTokenRevokeCall",
  (globalState, expectedRevoked) => {
    return webhookTokenAdminRequest(globalState, "revoke").then((response) => {
      logRequestId(response.headers["x-request-id"]);

      expect(response.status).to.eq(200);

      if (expectedRevoked !== undefined) {
        expect(response.body.revoked).to.eq(expectedRevoked);
      }

      return cy.wrap(response, { log: false });
    });
  }
);

// POSTs to a connector webhook URL and asserts only the token authentication
// outcome: `authenticates` false expects 401, true expects anything else (the
// body may still be rejected downstream, which is not what is under test).
// The URL is a bearer credential, so the request is not logged.
Cypress.Commands.add(
  "connectorWebhookAuthCall",
  (webhookUrl, { body = {}, contentType, authenticates }) => {
    const type = contentType || "application/json";

    return cy
      .request({
        method: "POST",
        url: webhookUrl,
        headers: { "Content-Type": type },
        body:
          type === "application/x-www-form-urlencoded"
            ? Object.entries(body)
                .map(
                  ([k, v]) =>
                    `${encodeURIComponent(k)}=${encodeURIComponent(v)}`
                )
                .join("&")
            : body,
        failOnStatusCode: false,
        log: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        expect(
          response.status === 401,
          authenticates
            ? "webhook token authenticates the request"
            : "webhook token is rejected"
        ).to.eq(!authenticates);

        return cy.wrap(response, { log: false });
      });
  }
);

// Retrieves the connector account and asserts its webhook URLs against the
// revealed URLs the caller holds. Equality with the exactly masked form is
// what proves the one-time reveal contract, and -- since the active URL can
// only change by promotion -- which token is currently active.
// `retiringUrl` of null asserts that no rotation grace period is in progress.
Cypress.Commands.add(
  "webhookUrlRetrieveCall",
  (globalState, { activeUrl, retiringUrl }) => {
    return cy
      .request({
        method: "GET",
        url: `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/connectors/${globalState.get("merchantConnectorId")}`,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": globalState.get("apiKey"),
        },
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        expect(response.status).to.eq(200);
        expect(
          response.body.secure_webhook_url === maskedUrl(activeUrl),
          "active webhook URL is the expected one, masked exactly"
        ).to.be.true;

        if (retiringUrl) {
          expect(
            response.body.retiring_webhook_url === maskedUrl(retiringUrl),
            "retiring webhook URL is the expected one, masked exactly"
          ).to.be.true;
        } else {
          expect(response.body.retiring_webhook_url).to.not.exist;
        }

        return cy.wrap(response, { log: false });
      });
  }
);

Cypress.Commands.add(
  "customerCreateCall",
  (globalState, customerCreateBody) => {
    const reqData = { ...customerCreateBody };
    reqData.merchant_reference_id = `customer_${Date.now()}`;

    cy.request({
      method: "POST",
      url: `${globalState.get("pmServiceUrl")}/v1/customers`,
      headers: {
        "Content-Type": "application/json",
        Authorization: `api-key=${globalState.get("apiKey")}`,
        "x-profile-id": globalState.get("profileId"),
      },
      body: reqData,
      failOnStatusCode: false,
    }).then((response) => {
      if (response.status === 200) {
        globalState.set("customerId", response.body.id);
        expect(response.body.id, "customer_id").to.not.be.empty;
        expect(customerCreateBody.email, "email").to.equal(response.body.email);
        expect(customerCreateBody.name, "name").to.equal(response.body.name);
        expect(customerCreateBody.phone, "phone").to.equal(response.body.phone);
        expect(customerCreateBody.metadata, "metadata").to.deep.equal(
          response.body.metadata
        );
        expect(customerCreateBody.address, "address").to.deep.equal(
          response.body.address
        );
        expect(
          customerCreateBody.phone_country_code,
          "phone_country_code"
        ).to.equal(response.body.phone_country_code);
      } else if (response.status === 400) {
        if (response.body.error.message.includes("already exists")) {
          expect(response.body.error.code).to.equal("IR_12");
          expect(response.body.error.message).to.equal(
            "Customer with the given `customer_id` already exists"
          );
        }
      } else {
        throw new Error(
          `Customer create call failed with status: ${response.status} and message: ${response.body?.error?.message}`
        );
      }
    });
  }
);

// Payment Methods Commands (v2 code - port 8082)
Cypress.Commands.add("paymentMethodCreateCall", (globalState, pmData) => {
  const apiKey = globalState.get("apiKey");
  const profileId = globalState.get("profileId");
  const customerId = globalState.get("customerId");

  const requestBody = {
    ...pmData,
    customer_id: customerId,
  };

  cy.request({
    method: "POST",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-methods`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      "X-Profile-Id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    body: requestBody,
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      globalState.set("paymentMethodId", response.body.id);
      expect(requestBody.customer_id, "customer_id").to.equal(
        response.body.customer_id
      );
      expect(requestBody.payment_method_type, "payment_method_type").to.equal(
        response.body.payment_method_type
      );
      expect(
        requestBody.payment_method_subtype,
        "payment_method_subtype"
      ).to.equal(response.body.payment_method_subtype);
      expect(requestBody.storage_type, "storage_type").to.equal(
        response.body.storage_type
      );
    } else {
      throw new Error(
        `Payment method create failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

// >>> pmMatch
// `Response.status` may be an array where the service's answer is not pinned
// to one value: the response must be one of them and is then checked like a
// single-status entry.
const pmExpected = (response, resData) => {
  const allowed = [].concat(resData.status);
  expect(
    allowed,
    `status_code ${response.status} (body: ${JSON.stringify(response.body)})`
  ).to.include(response.status);
  return { ...resData, status: response.status };
};

// Recursively checks that every key in `expected` matches `actual`. Nested
// objects are matched partially (extra keys in the response are fine), which
// suits PM responses that carry many null fields the specs do not care about.
const assertPmBodyMatches = (actual, expected, path = "") => {
  Object.keys(expected).forEach((key) => {
    const keyPath = path ? `${path}.${key}` : key;
    const expectedValue = expected[key];
    if (
      expectedValue !== null &&
      typeof expectedValue === "object" &&
      !Array.isArray(expectedValue)
    ) {
      expect(actual?.[key], keyPath).to.be.an("object");
      assertPmBodyMatches(actual[key], expectedValue, keyPath);
    } else if (Array.isArray(expectedValue)) {
      expect(actual?.[key], keyPath).to.be.an("array");
      expectedValue.forEach((item, index) => {
        assertPmBodyMatches(actual[key][index], item, `${keyPath}[${index}]`);
      });
    } else {
      expect(actual?.[key], keyPath).to.deep.equal(expectedValue);
    }
  });
};
// <<< pmMatch

// >>> pmCreate
Cypress.Commands.add("pmCreateTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs = {} } = data;
  // `Configs.CUSTOMER_ID` overrides the customer, e.g. to use an unknown one
  // (an empty string is a valid override).
  const customerId = globalState.get("customerId");

  // Auth/header overrides for the negative cases: `OMIT_API_KEY`, `API_KEY`,
  // `USE_PUBLISHABLE_KEY`, `OMIT_PROFILE_ID`, `PROFILE_ID`; `RAW_BODY` sends a
  // string as the body, e.g. malformed JSON.
  const headers = {
    "Content-Type": "application/json",
    Accept: "application/json",
  };
  if (!configs.OMIT_PROFILE_ID) {
    headers["X-Profile-Id"] =
      configs.PROFILE_ID || globalState.get("profileId");
  }
  if (configs.USE_PUBLISHABLE_KEY) {
    headers.Authorization = `publishable-key=${globalState.get("publishableKey")}`;
  } else if (!configs.OMIT_API_KEY) {
    headers.Authorization = `api-key=${
      configs.API_KEY || globalState.get("apiKey")
    }`;
  }

  cy.request({
    method: "POST",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-methods`,
    headers,
    body:
      configs.RAW_BODY ||
      (configs.NO_CUSTOMER
        ? reqData
        : {
            ...reqData,
            customer_id:
              configs.CUSTOMER_ID !== undefined
                ? configs.CUSTOMER_ID
                : customerId,
          }),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      const expected = pmExpected(response, resData);

      if (expected.status === 200) {
        globalState.set("paymentMethodId", response.body.id);
        // Relationships between payment method ids across calls (duplicate
        // detection): remember an id, expect the same one, or expect a new one.
        if (configs.SAME_PM_AS) {
          expect(
            response.body.id,
            "resolves to the existing payment method"
          ).to.equal(globalState.get(configs.SAME_PM_AS));
        }
        if (configs.DIFFERENT_PM_FROM) {
          expect(response.body.id, "creates a new payment method").to.not.equal(
            globalState.get(configs.DIFFERENT_PM_FROM)
          );
        }
        if (configs.SAVE_AS) {
          globalState.set(configs.SAVE_AS, response.body.id);
        }
        // Merchant-scoped card fingerprint (only returned when the org has
        // `vaulting.should_generate_merchant_scoped_payment_method_fingerprint`
        // on): `FINGERPRINT_SAVE_AS` expects one and remembers it,
        // `FINGERPRINT_SAME_AS` / `FINGERPRINT_DIFFERENT_FROM` compare it with a
        // remembered one.
        if (configs.FINGERPRINT_SAVE_AS) {
          expect(response.body.fingerprint_id, "fingerprint_id").to.be.a(
            "string"
          );
          expect(response.body.fingerprint_id, "fingerprint_id").to.not.be
            .empty;
          globalState.set(
            configs.FINGERPRINT_SAVE_AS,
            response.body.fingerprint_id
          );
        }
        if (configs.FINGERPRINT_SAME_AS) {
          expect(
            response.body.fingerprint_id,
            "same card, same fingerprint"
          ).to.equal(globalState.get(configs.FINGERPRINT_SAME_AS));
        }
        if (configs.FINGERPRINT_DIFFERENT_FROM) {
          expect(
            response.body.fingerprint_id,
            "different card, different fingerprint"
          ).to.not.equal(globalState.get(configs.FINGERPRINT_DIFFERENT_FROM));
        }
        if (configs.NO_CUSTOMER) {
          expect(response.body.customer_id, "customer_id").to.be.oneOf([
            null,
            undefined,
          ]);
        } else {
          expect(response.body.customer_id, "customer_id").to.equal(customerId);
        }
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, expected);
      }
    });
  });
});
// <<< pmCreate

// >>> pmDelete
Cypress.Commands.add("pmDeleteTest", (data, globalState) => {
  const { Response: resData, Configs: configs } = data;
  const paymentMethodId = globalState.get(configs.PM_ID_KEY);

  cy.request({
    method: "DELETE",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-methods/${paymentMethodId}`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      "X-Profile-Id": globalState.get("profileId"),
      Authorization: `api-key=${globalState.get("apiKey")}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);

      if (resData.status === 200) {
        expect(response.body.id, "deleted id").to.equal(paymentMethodId);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});
// <<< pmDelete

// >>> pmSession
// Auth/header overrides for the negative cases: `OMIT_API_KEY`, `API_KEY`,
// `USE_PUBLISHABLE_KEY`, `OMIT_PROFILE_ID`, `PROFILE_ID`; `CUSTOMER_ID`
// replaces the customer (an empty string is valid); `RAW_BODY` sends a string
// as the body, e.g. malformed JSON.
Cypress.Commands.add("pmSessionCreateTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs = {} } = data;
  const customerId = globalState.get("customerId");

  const headers = {
    "Content-Type": "application/json",
    Accept: "application/json",
  };
  if (!configs.OMIT_PROFILE_ID) {
    headers["x-profile-id"] =
      configs.PROFILE_ID || globalState.get("profileId");
  }
  if (configs.USE_PUBLISHABLE_KEY) {
    headers.Authorization = `publishable-key=${globalState.get("publishableKey")}`;
  } else if (!configs.OMIT_API_KEY) {
    headers.Authorization = `api-key=${
      configs.API_KEY || globalState.get("apiKey")
    }`;
  }

  cy.request({
    method: "POST",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions`,
    headers,
    body:
      configs.RAW_BODY ||
      (configs.NO_CUSTOMER
        ? reqData
        : {
            ...reqData,
            customer_id:
              configs.CUSTOMER_ID !== undefined
                ? configs.CUSTOMER_ID
                : customerId,
          }),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);

      if (resData.status === 200) {
        expect(response.body).to.have.property("id");
        expect(response.body).to.have.property("client_secret");
        globalState.set("paymentMethodSessionId", response.body.id);
        globalState.set("clientSecret", response.body.client_secret);
        if (configs.NO_CUSTOMER) {
          expect(response.body.customer_id, "customer_id").to.be.oneOf([
            null,
            undefined,
          ]);
        } else {
          expect(response.body.customer_id, "customer_id").to.equal(customerId);
        }
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});
// <<< pmSession

// >>> pmSessionConfirm
// The session is confirmed with its publishable key and client secret.
// Negative-case overrides: `PUBLISHABLE_KEY`, `CLIENT_SECRET`, `USE_API_KEY`
// (api-key instead of the session credentials), `NO_AUTH`, `SESSION_ID`.
Cypress.Commands.add("pmSessionConfirmTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs = {} } = data;

  const headers = {
    "Content-Type": "application/json",
    Accept: "application/json",
    "x-profile-id": globalState.get("profileId"),
  };
  if (configs.USE_API_KEY) {
    headers.Authorization = `api-key=${globalState.get("apiKey")}`;
  } else if (!configs.NO_AUTH) {
    headers.Authorization = `publishable-key=${
      configs.PUBLISHABLE_KEY || globalState.get("publishableKey")
    },client-secret=${configs.CLIENT_SECRET || globalState.get("clientSecret")}`;
  }

  cy.request({
    method: "POST",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions/${
      configs.SESSION_ID || globalState.get("paymentMethodSessionId")
    }/confirm`,
    headers,
    body: reqData,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      const expected = pmExpected(response, resData);

      if (expected.status === 200) {
        globalState.set(
          "paymentMethodToken",
          response.body.associated_payment_methods[0].payment_method_token.data
        );
        // `EXPECT_ASSOCIATED_TOKEN`: a token id is created for the customer.
        if (configs.EXPECT_ASSOCIATED_TOKEN) {
          expect(
            response.body.associated_token_id,
            "associated_token_id"
          ).to.match(/_tok_/);
        }
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, expected);
      }
    });
  });
});
// <<< pmSessionConfirm

// >>> pmSessionGet
// Reads the session (`Configs.PATH` empty) or one of its sub-resources, e.g.
// `/list-payment-methods`, with the session credentials. Overrides:
// `CLIENT_SECRET`, `SESSION_ID`, `NO_AUTH`.
Cypress.Commands.add("pmSessionGetTest", (data, globalState) => {
  const { Response: resData, Configs: configs = {} } = data;

  const headers = {
    "Content-Type": "application/json",
    Accept: "application/json",
    "x-profile-id": globalState.get("profileId"),
  };
  if (!configs.NO_AUTH) {
    headers.Authorization = `publishable-key=${globalState.get("publishableKey")},client-secret=${
      configs.CLIENT_SECRET || globalState.get("clientSecret")
    }`;
  }

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions/${
      configs.SESSION_ID || globalState.get("paymentMethodSessionId")
    }${configs.PATH || ""}`,
    headers,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);

      if (resData.status === 200) {
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});
// <<< pmSessionGet

// >>> pmPayment
// Payment against a saved payment method. `Configs.PM_ID_KEY` names the
// globalState key holding the payment method id to send as
// `recurring_details`; `Configs.PAYMENT_TOKEN_KEY` names the key holding the
// value to send as `payment_token`. `Configs.PM_ID` / `Configs.PAYMENT_TOKEN`
// send a literal instead. `Configs.CUSTOMER_ID` overrides the customer and
// `Configs.NO_CUSTOMER` omits it.
// The request's own fields are sent as-is.
Cypress.Commands.add("pmPaymentTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs = {} } = data;

  // A missing id would be dropped from the JSON body and answered with a
  // misleading 400 "missing field `data`"; say what is missing instead.
  if (
    configs.MANDATE_ID_KEY &&
    !configs.MANDATE_ID &&
    !globalState.get(configs.MANDATE_ID_KEY)
  ) {
    throw new Error(
      `pmPaymentTest: no ${configs.MANDATE_ID_KEY} in global state; the payment that establishes the mandate must return a mandate_id first`
    );
  }

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payments`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: {
      ...reqData,
      ...(configs.NO_CUSTOMER
        ? {}
        : {
            // `CUSTOMER_ID_KEY` names the state key of another customer id,
            // e.g. the merchant reference id of the customer.
            customer_id:
              configs.CUSTOMER_ID !== undefined
                ? configs.CUSTOMER_ID
                : globalState.get(configs.CUSTOMER_ID_KEY || "customerId"),
          }),
      profile_id: globalState.get("profileId"),
      ...(configs.PAYMENT_TOKEN_KEY || configs.PAYMENT_TOKEN
        ? {
            payment_token:
              configs.PAYMENT_TOKEN ||
              globalState.get(configs.PAYMENT_TOKEN_KEY),
          }
        : {}),
      ...(configs.PM_ID_KEY || configs.PM_ID
        ? {
            recurring_details: {
              type: "payment_method_id",
              data: configs.PM_ID || globalState.get(configs.PM_ID_KEY),
            },
          }
        : {}),
      ...(configs.NTID_CARD
        ? {
            recurring_details: {
              type: "network_transaction_id_and_card_details",
              data: {
                card_number: configs.NTID_CARD.card_number,
                card_exp_month: configs.NTID_CARD.card_exp_month,
                card_exp_year: configs.NTID_CARD.card_exp_year,
                card_holder_name: configs.NTID_CARD.card_holder_name,
                network_transaction_id: globalState.get("networkTransactionId"),
              },
            },
          }
        : {}),
      ...(configs.LIMITED_CARD
        ? {
            recurring_details: {
              type: "card_with_limited_data",
              data: {
                card_number: configs.LIMITED_CARD.card_number,
                card_exp_month: configs.LIMITED_CARD.card_exp_month,
                card_exp_year: configs.LIMITED_CARD.card_exp_year,
                network_transaction_id: globalState.get("networkTransactionId"),
              },
            },
          }
        : {}),
      ...(configs.MANDATE_ID_KEY || configs.MANDATE_ID
        ? {
            recurring_details: {
              type: "mandate_id",
              data:
                configs.MANDATE_ID || globalState.get(configs.MANDATE_ID_KEY),
            },
          }
        : {}),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      // The body is in the message so an unexpected status explains itself.
      const expected = pmExpected(response, resData);

      if (expected.status === 200) {
        // `NOT_SUCCEEDED`: the payment was answered but must not have succeeded
        // (a connector that needs a billing that never reached it).
        if (configs.NOT_SUCCEEDED) {
          expect(response.body.status, "payment status").to.not.equal(
            "succeeded"
          );
        }
        globalState.set("paymentID", response.body.payment_id);
        // A mandate-establishing payment exposes the mandate for the
        // list / get / revoke commands, as v1's mandate specs do.
        if (response.body.mandate_id) {
          globalState.set("mandateId", response.body.mandate_id);
        }
        if (response.body.network_transaction_id) {
          globalState.set(
            "networkTransactionId",
            response.body.network_transaction_id
          );
        }
        if (configs.EXPECT_NTID) {
          expect(
            response.body.network_transaction_id,
            "network_transaction_id"
          ).to.be.a("string").and.not.be.empty;
        }
        if (configs.EXPECT_MANDATE_ID) {
          expect(response.body.mandate_id, "mandate_id").to.be.a("string");
        }
        if (configs.EXPECT_NO_MANDATE_ID) {
          expect(response.body.mandate_id, "mandate_id").to.not.exist;
        }
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, expected);
      }
    });
  });
});
// <<< pmPayment

// >>> pmProfile
// Updates the business profile with the entry's request, e.g.
// `is_connector_agnostic_mit_enabled` or `is_network_tokenization_enabled`.
// `UpdateBusinessProfileTest` always rewrites the wallet collection flags, so
// it cannot be used for these.
Cypress.Commands.add("pmProfileUpdateTest", (data, globalState) => {
  const { Request: reqData, Response: resData } = data;

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/business_profile/${globalState.get("profileId")}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: reqData,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(
        response.status,
        `status_code (body: ${JSON.stringify(response.body)})`
      ).to.equal(resData.status);
      assertPmBodyMatches(response.body, resData.body);
    });
  });
});
// <<< pmProfile

// >>> pmPaymentUpdate
// Updates the payment in global state (`Configs.PAYMENT_ID` sends another id):
// the entry's request is the body, `Response.status` may be an array, and a
// 200 is matched field by field. `UpdateBusinessProfile`-style shared update
// commands only know the integration-type error, so this one is separate.
Cypress.Commands.add("pmPaymentUpdateTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs = {} } = data;

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payments/${
      configs.PAYMENT_ID || globalState.get("paymentID")
    }`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: reqData,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      const expected = pmExpected(response, resData);
      if (expected.status === 200) {
        assertPmBodyMatches(response.body, expected.body || {});
      } else {
        defaultErrorHandler(response, expected);
      }
    });
  });
});
// <<< pmPaymentUpdate

// >>> pmRefund
// Refund endpoints. `pmRefundTest` posts the entry's request for the payment in
// global state (`Configs.PAYMENT_ID` sends a literal id, `REFUND_ID_KEY` names
// the state key of a merchant refund_id, created on first use). On a 200 the
// refund id is kept; `REFUND_STATUS_ONE_OF` lists the accepted refund statuses.
Cypress.Commands.add("pmRefundTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs = {} } = data;
  const body = {
    ...reqData,
    payment_id: configs.PAYMENT_ID || globalState.get("paymentID"),
  };
  if (configs.REFUND_ID_KEY) {
    if (!globalState.get(configs.REFUND_ID_KEY)) {
      globalState.set(configs.REFUND_ID_KEY, `sg_ref_${Date.now()}`);
    }
    body.refund_id = globalState.get(configs.REFUND_ID_KEY);
  }

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/refunds`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      const expected = pmExpected(response, resData);
      if (expected.status === 200) {
        globalState.set("refundId", response.body.refund_id);
        if (configs.REFUND_STATUS_ONE_OF) {
          expect(configs.REFUND_STATUS_ONE_OF, "refund status").to.include(
            response.body.status
          );
        }
        assertPmBodyMatches(response.body, expected.body || {});
      } else {
        defaultErrorHandler(response, expected);
      }
    });
  });
});

// Reads the last refund with a connector sync; it must belong to the payment.
Cypress.Commands.add("pmRefundRetrieveTest", (data, globalState) => {
  const { Response: resData } = data;

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/refunds/${globalState.get("refundId")}?force_sync=true`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(
        response.status,
        `status_code (body: ${JSON.stringify(response.body)})`
      ).to.equal(resData.status);
      expect(response.body.payment_id, "payment_id").to.equal(
        globalState.get("paymentID")
      );
      assertPmBodyMatches(response.body, resData.body || {});
    });
  });
});

// Lists the refunds of the payment in global state; `Configs.EXPECT_COUNT`.
Cypress.Commands.add("pmRefundListTest", (data, globalState) => {
  const { Response: resData, Configs: configs = {} } = data;

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/refunds/list`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: { payment_id: globalState.get("paymentID") },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(
        response.status,
        `status_code (body: ${JSON.stringify(response.body)})`
      ).to.equal(resData.status);
      expect(response.body.data, "refunds").to.have.length(
        configs.EXPECT_COUNT
      );
    });
  });
});
// <<< pmRefund

// >>> pmPaymentCancel
// Cancels the payment in global state (`Configs.PAYMENT_ID` sends another id).
Cypress.Commands.add("pmPaymentCancelTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs = {} } = data;

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/payments/${
      configs.PAYMENT_ID || globalState.get("paymentID")
    }/cancel`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: reqData,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      const expected = pmExpected(response, resData);
      if (expected.status === 200) {
        assertPmBodyMatches(response.body, expected.body || {});
      } else {
        defaultErrorHandler(response, expected);
      }
    });
  });
});
// <<< pmPaymentCancel

// >>> pmMandate
// Mandate endpoints (get, list, revoke). `Configs.MANDATE_ID` sends a literal
// id instead of the one in global state, `NO_AUTH` omits the api key and
// `API_KEY` sends another one. Unlike v1's mandate commands these fail when no
// mandate was created, so a broken setup cannot pass silently.
const pmMandateId = (configs, globalState, command) => {
  const mandateId = configs.MANDATE_ID || globalState.get("mandateId");
  if (!mandateId) {
    throw new Error(
      `${command}: no mandate_id; the payment that establishes the mandate must succeed first`
    );
  }
  return mandateId;
};

const pmMandateHeaders = (configs, globalState) => {
  const headers = { "Content-Type": "application/json" };
  if (!configs.NO_AUTH) {
    headers["api-key"] = configs.API_KEY || globalState.get("apiKey");
  }
  return headers;
};

Cypress.Commands.add("pmMandateGetTest", (data, globalState) => {
  const { Response: resData, Configs: configs = {} } = data;
  const mandateId = pmMandateId(configs, globalState, "pmMandateGetTest");

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/mandates/${mandateId}`,
    headers: pmMandateHeaders(configs, globalState),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(
        response.status,
        `status_code (body: ${JSON.stringify(response.body)})`
      ).to.equal(resData.status);
      if (resData.status === 200) {
        expect(response.body.mandate_id, "mandate_id").to.equal(mandateId);
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

// Lists the customer's mandates, or the merchant's with `Configs.LIST_QUERY`
// (e.g. "mandate_status=active"). A 200 list must contain the mandate under
// test, or must not when `Configs.ABSENT` is set. `Configs.CUSTOMER_ID`
// overrides the customer.
Cypress.Commands.add("pmMandateListTest", (data, globalState) => {
  const { Response: resData, Configs: configs = {} } = data;
  const customerId =
    configs.CUSTOMER_ID !== undefined
      ? configs.CUSTOMER_ID
      : globalState.get("customerId");
  const url =
    configs.LIST_QUERY !== undefined
      ? `${globalState.get("baseUrl")}/mandates/list?${configs.LIST_QUERY}`
      : `${globalState.get("baseUrl")}/customers/${customerId}/mandates`;

  cy.request({
    method: "GET",
    url,
    headers: pmMandateHeaders(configs, globalState),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(
        response.status,
        `status_code (body: ${JSON.stringify(response.body).slice(0, 300)})`
      ).to.equal(resData.status);
      if (resData.status === 200) {
        expect(response.body, "list").to.be.an("array");
        const mandateId = globalState.get("mandateId");
        const entry = response.body.find((m) => m.mandate_id === mandateId);
        if (configs.ABSENT) {
          expect(entry, "mandate must not be listed").to.equal(undefined);
        } else {
          expect(entry, `mandate ${mandateId} must be listed`).to.not.equal(
            undefined
          );
          assertPmBodyMatches(entry, resData.body);
        }
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

Cypress.Commands.add("pmMandateRevokeTest", (data, globalState) => {
  const { Response: resData, Configs: configs = {} } = data;
  const mandateId = pmMandateId(configs, globalState, "pmMandateRevokeTest");

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/mandates/revoke/${mandateId}`,
    headers: pmMandateHeaders(configs, globalState),
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(
        response.status,
        `status_code (body: ${JSON.stringify(response.body)})`
      ).to.equal(resData.status);
      if (resData.status === 200) {
        expect(response.body.mandate_id, "mandate_id").to.equal(mandateId);
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});
// <<< pmMandate

// >>> pmGet
Cypress.Commands.add("pmGetTest", (data, globalState) => {
  const { Response: resData, Configs: configs = {} } = data;
  const paymentMethodId = globalState.get("paymentMethodId");

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-methods/${paymentMethodId}`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      "X-Profile-Id": globalState.get("profileId"),
      Authorization: `api-key=${globalState.get("apiKey")}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);

      if (resData.status === 200) {
        expect(response.body.id, "id").to.equal(paymentMethodId);
        // `EXPECT_NTID`: a non-empty network_transaction_id is stored;
        // `EXPECT_PROPERTY`: the named field is present (its value may be null).
        if (configs.EXPECT_NTID) {
          expect(
            response.body.network_transaction_id,
            "network_transaction_id"
          ).to.be.a("string").and.not.be.empty;
        }
        if (configs.EXPECT_PROPERTY) {
          expect(response.body, "payment method body").to.have.property(
            configs.EXPECT_PROPERTY
          );
        }
        // `SAME_PM_AS`: the payment method is the one remembered under this key.
        if (configs.SAME_PM_AS) {
          expect(response.body.id, "same payment method").to.equal(
            globalState.get(configs.SAME_PM_AS)
          );
        }
        // `FINGERPRINT_SAME_AS`: the stored fingerprint_id equals a remembered one.
        if (configs.FINGERPRINT_SAME_AS) {
          expect(response.body.fingerprint_id, "fingerprint_id").to.equal(
            globalState.get(configs.FINGERPRINT_SAME_AS)
          );
        }
        if (configs.CUSTOMER_MATCHES_STATE) {
          expect(response.body.customer_id, "customer_id").to.equal(
            globalState.get("customerId")
          );
        }
        assertPmBodyMatches(response.body, resData.body);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});
// <<< pmGet

// >>> pmSavedList
// Lists the customer's saved payment methods; `Configs.NOT_LISTED_KEY` names
// the globalState key of a payment method id that must not appear in it.
Cypress.Commands.add("pmSavedListTest", (data, globalState) => {
  const { Response: resData, Configs: configs = {} } = data;

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/customers/${globalState.get("customerId")}/saved-payment-methods`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": globalState.get("profileId"),
      Authorization: `api-key=${globalState.get("apiKey")}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);

      // `EXPECT_COUNT`: the customer has exactly this many saved cards.
      if (configs.EXPECT_COUNT !== undefined) {
        expect(
          response.body.customer_payment_methods,
          "saved payment methods"
        ).to.have.length(configs.EXPECT_COUNT);
      }
      if (configs.NOT_LISTED_KEY) {
        const listedIds = (response.body.customer_payment_methods || []).map(
          (pm) => pm.id
        );
        expect(listedIds, "saved payment methods").to.not.include(
          globalState.get(configs.NOT_LISTED_KEY)
        );
      }
    });
  });
});
// <<< pmSavedList

// >>> pmTokenDetails
Cypress.Commands.add("pmTokenDetailsTest", (data, globalState) => {
  const { Response: resData, Configs: configs } = data;

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-methods/token/${configs.TOKEN}/details`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": globalState.get("profileId"),
      Authorization: `api-key=${globalState.get("apiKey")}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);
      defaultErrorHandler(response, resData);
    });
  });
});
// <<< pmTokenDetails

// >>> pmCustomer
// Creates a customer through the PM service with a caller-chosen
// merchant_reference_id (`Configs.REFERENCE_ID_KEY` names the globalState key
// holding it), so the same id can be sent twice to check the duplicate error.
Cypress.Commands.add("pmCustomerCreateTest", (data, globalState) => {
  const { Request: reqData, Response: resData, Configs: configs } = data;

  cy.request({
    method: "POST",
    url: `${globalState.get("pmServiceUrl")}/v1/customers`,
    headers: {
      "Content-Type": "application/json",
      // `PROFILE_ID_KEY` creates the customer under another profile.
      "x-profile-id": globalState.get(configs.PROFILE_ID_KEY || "profileId"),
      Authorization: `api-key=${globalState.get("apiKey")}`,
    },
    body: {
      ...reqData,
      merchant_reference_id: globalState.get(configs.REFERENCE_ID_KEY),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);

      if (resData.status === 200) {
        globalState.set("customerId", response.body.id);
      } else {
        defaultErrorHandler(response, resData);
      }
    });
  });
});

// Deletes the customer in globalState through the PM service.
Cypress.Commands.add("pmCustomerDeleteTest", (data, globalState) => {
  const { Response: resData } = data;
  const customerId = globalState.get("customerId");

  cy.request({
    method: "DELETE",
    url: `${globalState.get("pmServiceUrl")}/v1/customers/${customerId}`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": globalState.get("profileId"),
      Authorization: `api-key=${globalState.get("apiKey")}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(resData.status);
      if (resData.status !== 200) {
        defaultErrorHandler(response, resData);
      }
    });
  });
});
// <<< pmCustomer

// >>> pmPayWithPmId
// Pays with the payment method created by `pmEntry` (state `paymentMethodId`):
// create the payment (confirm false), confirm it with the saved payment
// method, then retrieve it, as v1's card specs do. The CVC is sent only when
// the payment method was created with one, or when `confirmCvc` is given (a
// card saved without CVC, paid with the CVC supplied at confirm time). Pass
// `null` as `confirmCvc` to confirm without a CVC even if the card has one.
Cypress.Commands.add(
  "pmPayWithPmIdTest",
  (paymentRequest, pmEntry, globalState, confirmCvc, retrieveBody = {}) => {
    const cvc =
      confirmCvc === undefined
        ? pmEntry.Request.payment_method_data?.card?.card_cvc
        : confirmCvc;

    cy.step("Payments call with pm_id", () => {
      // `retrievePaymentCallTest` asserts the retrieved amount against
      // `paymentAmount`, which `paymentWithSavedPMCall` does not set
      globalState.set("paymentAmount", paymentRequest.amount);

      cy.paymentWithSavedPMCall(globalState, {
        ...paymentRequest,
        confirm: false,
      });

      cy.confirmWithSavedPMCall(globalState, {
        ...paymentRequest,
        ...(cvc
          ? { payment_method_data: { card_token: { card_cvc: cvc } } }
          : {}),
      });
    });

    cy.step("Retrieve Payment", () => {
      // `retrieveBody` overrides expected fields of the connector's retrieve
      // config, e.g. a card network that returns no network_transaction_link_id.
      const retrieveData = getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["No3DSAutoCapture"];
      cy.retrievePaymentCallTest({
        globalState,
        data: {
          ...retrieveData,
          Response: {
            ...retrieveData.Response,
            body: { ...retrieveData.Response.body, ...retrieveBody },
          },
        },
        expectedIntentStatus: "succeeded",
      });
    });
  }
);
// <<< pmPayWithPmId

// >>> pmSavedCardConfirm
// Creates a payment for the saved card and confirms it with `data.Request`
// laid over the payment request (e.g. another CVC, or none); the confirm must
// answer with `data.Response`: an error status, or a 200 whose payment has the
// body's fields (a failure at the connector).
Cypress.Commands.add(
  "pmSavedCardConfirmTest",
  (paymentRequest, data, globalState, useToken = false) => {
    const { Request: reqData, Response: resData } = data;

    cy.step("Payments call with the saved card", () => {
      cy.then(() => globalState.set("paymentAmount", paymentRequest.amount));
      cy.paymentWithSavedPMCall(
        globalState,
        { ...paymentRequest, confirm: false },
        useToken
      );
      cy.confirmWithSavedPMCall(
        globalState,
        { ...paymentRequest, ...reqData },
        useToken,
        resData
      );
    });
  }
);
// <<< pmSavedCardConfirm

// >>> pmThreeDsPay
// A 3DS payment on a saved payment method: create the payment, confirm it with
// the card's CVC, complete the challenge and retrieve. Options:
//   useToken   pay with the session payment token instead of the pm id
//   manual     manual capture: expect `requires_capture`, capture, retrieve
//   abandon    skip the challenge: expect `requires_customer_action`, void
//   confirmCvc undefined uses the entry's CVC, null sends none
Cypress.Commands.add(
  "pmThreeDsPayTest",
  (paymentRequest, pmEntry, globalState, options = {}) => {
    const { useToken = false, manual = false, abandon = false } = options;
    const cvc =
      options.confirmCvc === undefined
        ? pmEntry.Request.payment_method_data?.card?.card_cvc
        : options.confirmCvc;
    const request = {
      ...paymentRequest,
      authentication_type: "three_ds",
      capture_method: manual ? "manual" : "automatic",
    };
    const connectorCard = () =>
      getConnectorDetails(globalState.get("connectorId"))["card_pm"];

    cy.step("Payment call (three_ds)", () => {
      globalState.set("paymentAmount", request.amount);
      cy.paymentWithSavedPMCall(
        globalState,
        { ...request, confirm: false },
        useToken
      );
      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...request,
          ...(cvc
            ? { payment_method_data: { card_token: { card_cvc: cvc } } }
            : {}),
        },
        useToken
      );
    });

    if (abandon) {
      cy.step("Retrieve Payment: waiting for the challenge", () => {
        cy.retrievePaymentCallTest({
          globalState,
          // the saved card is already active from earlier payments
          data: { Configs: { skipPaymentMethodStatusAssertion: true } },
          expectedIntentStatus: "requires_customer_action",
        });
      });
      cy.step("Void the abandoned payment", () => {
        const voidData = connectorCard()["Void"];
        cy.voidCallTest({}, voidData, globalState);
      });
      cy.step("Retrieve Payment: cancelled", () => {
        cy.retrievePaymentCallTest({
          globalState,
          data: { Configs: {} },
          expectedIntentStatus: "cancelled",
        });
      });
      return;
    }

    cy.step("handle redirection", () => {
      cy.handleRedirection(globalState, request.return_url);
    });

    cy.step("Retrieve Payment", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: manual ? "requires_capture" : "succeeded",
      });
    });

    if (manual) {
      cy.step("Capture Payment", () => {
        const captureData = connectorCard()["Capture"];
        cy.captureCallTest({}, captureData, globalState);
      });
      cy.step("Retrieve Payment after capture", () => {
        cy.retrievePaymentCallTest({
          globalState,
          data: { Configs: {} },
          expectedIntentStatus: "succeeded",
        });
      });
    }
  }
);
// <<< pmThreeDsPay

// >>> pmPayWithToken
// Pays with the payment token a session confirm produced
// (`confirmEntry` is the confirm that produced it): create the payment, confirm
// it with the token and the card's CVC, then retrieve it.
Cypress.Commands.add(
  "pmPayWithTokenTest",
  (paymentRequest, confirmEntry, globalState) => {
    cy.step("Payments call with pm_token", () => {
      globalState.set("paymentAmount", paymentRequest.amount);

      cy.paymentWithSavedPMCall(
        globalState,
        { ...paymentRequest, confirm: false },
        true
      );

      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...paymentRequest,
          payment_method_data: {
            card_token: {
              card_cvc: confirmEntry.Request.payment_method_data.card.card_cvc,
            },
          },
        },
        true
      );
    });

    cy.step("Retrieve Payment", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: getConnectorDetails(globalState.get("connectorId"))["card_pm"][
          "No3DSAutoCapture"
        ],
        expectedIntentStatus: "succeeded",
      });
    });
  }
);
// <<< pmPayWithToken

Cypress.Commands.add(
  "getRawPaymentMethodDetailsCall",
  (globalState, pmData) => {
    const apiKey = globalState.get("apiKey");
    const profileId = globalState.get("profileId");
    const paymentMethodId = globalState.get("paymentMethodId");

    cy.request({
      method: "GET",
      url: `${globalState.get("pmServiceUrl")}/v1/payment-methods/${paymentMethodId}?fetch_raw_detail=true`,
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "X-Profile-Id": profileId,
        Authorization: `api-key=${apiKey}`,
      },
      failOnStatusCode: false,
    }).then((response) => {
      if (response.status === 200) {
        expect(response.body).to.have.property("id");
        expect(response.body.id).to.equal(paymentMethodId);
        expect(response.body).to.have.property("payment_method_type");
        expect(response.body).to.have.property("payment_method_subtype");
        expect(response.body).to.have.property("payment_method_data");
        const card = response.body.payment_method_data.card;
        expect(card).to.have.property("last4_digits");
        expect(card).to.have.property("expiry_month");
        expect(card).to.have.property("expiry_year");
        expect(card).to.have.property("card_holder_name");
        expect(card).to.have.property("saved_to_locker");
        expect(card.saved_to_locker).to.be.true;

        // `fetch_raw_detail=true` only includes raw_payment_method_data when
        // the merchant-scoped
        // `payments.should_return_raw_payment_method_details` superposition
        // config allows it for external api keys — a denied fetch silently
        // omits the field, so asserting it here verifies that config too
        const expectedCard = pmData?.payment_method_data?.card;
        if (expectedCard) {
          const rawCard = response.body.raw_payment_method_data?.card;
          expect(rawCard, "raw_payment_method_data.card").to.not.be.undefined;
          expect(rawCard.card_number, "raw card_number").to.equal(
            expectedCard.card_number
          );
          expect(rawCard.card_exp_month, "raw card_exp_month").to.equal(
            expectedCard.card_exp_month
          );
          expect(rawCard.card_exp_year, "raw card_exp_year").to.equal(
            expectedCard.card_exp_year
          );
          if (expectedCard.card_holder_name) {
            expect(rawCard.card_holder_name, "raw card_holder_name").to.equal(
              expectedCard.card_holder_name
            );
          }
        }
      } else {
        throw new Error(
          `Get raw payment method details failed with status ${response.status}: ${JSON.stringify(response.body)}`
        );
      }
    });
  }
);

Cypress.Commands.add("updateSavedPMCall", (globalState, updateData) => {
  const apiKey = globalState.get("apiKey");
  const profileId = globalState.get("profileId");
  const paymentMethodId = globalState.get("paymentMethodId");

  cy.request({
    method: "PUT",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-methods/${paymentMethodId}/update-saved-payment-method`,
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json",
      "X-Profile-Id": profileId,
      "X-Resource-Type": "payment_method",
      Authorization: `api-key=${apiKey}`,
    },
    body: updateData,
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      expect(response.body).to.have.property("id");
    } else {
      throw new Error(
        `Update saved PM failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

Cypress.Commands.add("listSavedPMCall", (globalState) => {
  const apiKey = globalState.get("apiKey");
  const profileId = globalState.get("profileId");
  const customerId = globalState.get("customerId");

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/customers/${customerId}/saved-payment-methods`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      expect(response.body.customer_payment_methods).to.be.an("array");

      // Mirror `listCustomerPMByClientSecret`: expose the first saved payment
      // method so a following payment can be made against it. This list carries
      // no `payment_method_token` — its `id` (0a_pm_...) is what a payment
      // sends as `payment_token`. Only the session scoped list returns a
      // separate token, hence the conditional below.
      const [savedPaymentMethod] = response.body.customer_payment_methods;
      if (savedPaymentMethod) {
        globalState.set("paymentMethodId", savedPaymentMethod.id);
        if (savedPaymentMethod.payment_method_token) {
          globalState.set(
            "paymentToken",
            savedPaymentMethod.payment_method_token
          );
        }
      }
    } else {
      throw new Error(
        `List saved PM failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

// Payment Method Session Commands (v2 code - port 8082)
Cypress.Commands.add("pmSessionCreateCall", (globalState, sessionData) => {
  const apiKey = globalState.get("apiKey");
  const profileId = globalState.get("profileId");
  const customerId = globalState.get("customerId");

  const requestBody = {
    ...sessionData,
    customer_id: customerId,
  };

  cy.request({
    method: "POST",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    body: requestBody,
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      globalState.set("paymentMethodSessionId", response.body.id);
      globalState.set("clientSecret", response.body.client_secret);
      expect(response.body).to.have.property("id");
      expect(response.body).to.have.property("client_secret");
    } else {
      throw new Error(
        `PM session create failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

Cypress.Commands.add("pmSessionRetrieveCall", (globalState) => {
  const profileId = globalState.get("profileId");
  const sessionId = globalState.get("paymentMethodSessionId");
  const publishableKey = globalState.get("publishableKey");
  const clientSecret = globalState.get("clientSecret");

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions/${sessionId}`,
    headers: {
      "x-profile-id": profileId,
      Authorization: `publishable-key=${publishableKey},client-secret=${clientSecret}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      expect(response.body).to.have.property("id");
    } else {
      throw new Error(
        `PM session retrieve failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

// `selectPmIdKey` names the global state key of the payment method id whose
// token is kept, for a customer with several saved cards; without it the
// first one is.
Cypress.Commands.add("pmSessionListPMCall", (globalState, selectPmIdKey) => {
  const profileId = globalState.get("profileId");
  const sessionId = globalState.get("paymentMethodSessionId");
  const publishableKey = globalState.get("publishableKey");
  const clientSecret = globalState.get("clientSecret");

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions/${sessionId}/list-payment-methods`,
    headers: {
      "x-profile-id": profileId,
      Authorization: `publishable-key=${publishableKey},client-secret=${clientSecret}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      const saved = response.body.customer_payment_methods;
      const chosen = selectPmIdKey
        ? saved.find((pm) => pm.id === globalState.get(selectPmIdKey))
        : saved[0];
      if (!chosen) {
        throw new Error(
          `PM session list PM: no saved card with id ${globalState.get(selectPmIdKey)} among ${saved.length}`
        );
      }
      globalState.set("paymentMethodToken", chosen.payment_method_token);
    } else {
      throw new Error(
        `PM session list PM failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

Cypress.Commands.add("pmSessionUpdatePMCall", (globalState, updateData) => {
  const profileId = globalState.get("profileId");
  const sessionId = globalState.get("paymentMethodSessionId");
  const publishableKey = globalState.get("publishableKey");
  const clientSecret = globalState.get("clientSecret");

  const payment_method_token = globalState.get("paymentMethodToken");

  if (!payment_method_token) {
    throw new Error("Payment method token is required for PM session update");
  }

  const req_body = {
    ...updateData,
    payment_method_token,
  };

  cy.request({
    method: "PUT",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions/${sessionId}/update-saved-payment-method`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": profileId,
      Authorization: `publishable-key=${publishableKey},client-secret=${clientSecret}`,
    },
    body: req_body,
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      expect(response.body).to.have.property("id");
    } else {
      throw new Error(
        `PM session update PM failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

Cypress.Commands.add("pmSessionConfirmCall", (globalState, confirmData) => {
  const profileId = globalState.get("profileId");
  const sessionId = globalState.get("paymentMethodSessionId");
  const publishableKey = globalState.get("publishableKey");
  const clientSecret = globalState.get("clientSecret");

  cy.request({
    method: "POST",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-method-sessions/${sessionId}/confirm`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": profileId,
      Authorization: `publishable-key=${publishableKey},client-secret=${clientSecret}`,
    },
    body: confirmData,
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      globalState.set(
        "paymentMethodToken",
        response.body.associated_payment_methods[0].payment_method_token.data
      );
      expect(response.body).to.have.property("id");
    } else {
      throw new Error(
        `PM session confirm failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

Cypress.Commands.add("getPMFromTokenCall", (globalState) => {
  const apiKey = globalState.get("apiKey");
  const profileId = globalState.get("profileId");
  const paymentMethodToken = globalState.get("paymentMethodToken");

  cy.request({
    method: "GET",
    url: `${globalState.get("pmServiceUrl")}/v1/payment-methods/token/${paymentMethodToken}/details`,
    headers: {
      "Content-Type": "application/json",
      "x-profile-id": profileId,
      Authorization: `api-key=${apiKey}`,
    },
    failOnStatusCode: false,
  }).then((response) => {
    if (response.status === 200) {
      globalState.set("paymentMethodId", response.body.id);
      expect(response.body).to.have.property("id");
    } else {
      throw new Error(
        `Get PM from token failed with status ${response.status}: ${JSON.stringify(response.body)}`
      );
    }
  });
});

Cypress.Commands.add(
  "paymentWithSavedPMCall",
  (globalState, paymentData, useToken = false) => {
    const baseUrl = globalState.get("baseUrl");
    const apiKey = globalState.get("apiKey");
    const customerId = globalState.get("customerId");
    const profileId = globalState.get("profileId");

    // `paymentMethodToken` comes from the payment method session flow, while
    // `paymentToken` is what the customer payment method list publishes; either
    // is a valid token to pay with, so accept whichever the caller produced.
    const paymentToken = useToken
      ? globalState.get("paymentMethodToken") || globalState.get("paymentToken")
      : globalState.get("paymentMethodId");

    if (!paymentToken) {
      throw new Error(
        useToken
          ? "paymentWithSavedPMCall: no payment token found. Set `paymentMethodToken` via the payment method session flow, or `paymentToken` via a customer payment method list, before calling with useToken"
          : "paymentWithSavedPMCall: no `paymentMethodId` found; call a payment method create or list first"
      );
    }

    const requestBody = {
      ...paymentData,
      customer_id: customerId,
      profile_id: profileId,
      payment_token: paymentToken,
    };

    cy.request({
      method: "POST",
      url: `${baseUrl}/payments`,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body: requestBody,
      failOnStatusCode: false,
    }).then((response) => {
      if (response.status === 200) {
        globalState.set("paymentId", response.body.payment_id);
        // `retrievePaymentCallTest` and friends read the `paymentID` spelling
        globalState.set("paymentID", response.body.payment_id);
        expect(response.body).to.have.property("payment_id");
        expect(response.body).to.have.property("status");
        expect(response.body.amount).to.equal(paymentData.amount);
        expect(response.body.currency).to.equal(paymentData.currency);
      } else {
        throw new Error(
          `Payment with saved PM failed with status ${response.status}: ${JSON.stringify(response.body)}`
        );
      }
    });
  }
);

Cypress.Commands.add(
  "confirmWithSavedPMCall",
  (
    globalState,
    confirmData,
    useToken = false,
    expectedFailure = null,
    expectedBody = null
  ) => {
    const baseUrl = globalState.get("baseUrl");
    const apiKey = globalState.get("apiKey");
    const customerId = globalState.get("customerId");
    const profileId = globalState.get("profileId");
    const paymentIntentId = globalState.get("paymentID");

    // Same token resolution as paymentWithSavedPMCall — the payment being
    // confirmed was created against this token.
    const paymentToken = useToken
      ? globalState.get("paymentMethodToken") || globalState.get("paymentToken")
      : globalState.get("paymentMethodId");

    if (!paymentIntentId) {
      throw new Error(
        "confirmWithSavedPMCall: no `paymentID` found; create the payment with paymentWithSavedPMCall first"
      );
    }

    if (!paymentToken) {
      throw new Error(
        "confirmWithSavedPMCall: no payment token found. Set `paymentMethodId` via a payment method create, or `paymentMethodToken` via the payment method session flow, before calling this command"
      );
    }

    const requestBody = {
      ...confirmData,
      confirm: true,
      customer_id: customerId,
      profile_id: profileId,
      payment_token: paymentToken,
    };

    cy.request({
      method: "POST",
      url: `${baseUrl}/payments/${paymentIntentId}/confirm`,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body: requestBody,
      failOnStatusCode: false,
    }).then((response) => {
      // `expectedFailure` ({ status, body: { error } }) turns the call into a
      // negative test: the confirm must be rejected with that error (or, for a
      // status of 200, the payment must fail with the body's fields).
      if (expectedFailure) {
        const expected = pmExpected(response, expectedFailure);
        // A rejection by the connector comes back as a 200 whose payment has
        // status failed; its fields are matched like any other body.
        if (expected.status === 200) {
          assertPmBodyMatches(response.body, expected.body);
        } else {
          defaultErrorHandler(response, expected);
        }
        return;
      }
      if (response.status === 200) {
        globalState.set("paymentId", response.body.payment_id);
        globalState.set("paymentID", response.body.payment_id);
        // Mirror confirmCallTest's handling: a 3DS challenge surfaces here as
        // next_action.redirect_to_url, which handleRedirection reads off
        // globalState — without this, handleRedirection always sees it
        // unset and silently treats a real pending challenge as frictionless.
        globalState.set(
          "nextActionUrl",
          response.body.next_action?.redirect_to_url || null
        );
        expect(response.body).to.have.property("payment_id");
        expect(response.body).to.have.property("status");
        expect(response.body.amount).to.equal(confirmData.amount);
        expect(response.body.currency).to.equal(confirmData.currency);
        // `expectedBody`: fields the confirmed payment must have, e.g. its status.
        if (expectedBody) {
          assertPmBodyMatches(response.body, expectedBody);
        }
      } else {
        throw new Error(
          `Confirm with saved PM failed with status ${response.status}: ${JSON.stringify(response.body)}`
        );
      }
    });
  }
);

Cypress.Commands.add("step", (stepName, fn) => {
  cy.task("cli_log", `\nSTEP: ${stepName}`);

  const log = Cypress.log({
    name: "step",
    displayName: "⬡ STEP",
    message: `**${stepName}**`,
    groupStart: true,
    consoleProps: () => ({ Step: stepName }),
  });

  let failed = false;

  try {
    fn();
  } catch (err) {
    failed = true;
    Cypress.log({ groupEnd: true, emitOnly: true });
    throw err;
  }

  cy.then(() => {
    if (failed) {
      log.set({ displayName: "✗ STEP", message: stepName });
    } else {
      log.set({ displayName: "✓ STEP", message: stepName, collapsed: true });
    }
    Cypress.log({ groupEnd: true, emitOnly: true });
  });
});

Cypress.Commands.add(
  "merchantListByOrgCall",
  (globalState, expectedMerchants = []) => {
    const baseUrl = globalState.get("baseUrl");
    const organizationId = globalState.get("organizationId");
    const url = `${baseUrl}/accounts/list?organization_id=${organizationId}`;

    return cy
      .request({
        method: "GET",
        url,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          ...getManagementAuthHeaders(globalState),
        },
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        if (response.status === 200) {
          expect(response.body).to.be.an("array");
          expect(response.body.length).to.be.at.least(expectedMerchants.length);

          expectedMerchants.forEach(({ merchantIdKey, expectedType }) => {
            const merchant = response.body.find(
              (m) => m.merchant_id === globalState.get(merchantIdKey)
            );
            expect(merchant).to.exist;
            expect(merchant.merchant_account_type).to.equal(expectedType);
          });
        } else {
          throw new Error(
            `Merchant list call failed with status: ${response.status} and body: ${JSON.stringify(response.body)}`
          );
        }
      });
  }
);

Cypress.Commands.add(
  "createPaymentWithHeaderCall",
  (
    paymentBody,
    apiKey,
    connectedMerchantId,
    globalState,
    expectedStatus,
    stateKey
  ) => {
    const baseUrl = globalState.get("baseUrl");
    const url = `${baseUrl}/payments`;

    return cy
      .request({
        method: "POST",
        url,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": apiKey,
          "x-connected-merchant-id": connectedMerchantId,
        },
        body: paymentBody,
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        expect(response.status).to.equal(expectedStatus);

        if (response.status === 200) {
          expect(response.body).to.have.property("payment_id");

          if (stateKey) {
            globalState.set(stateKey, response.body.payment_id);
          }
        }
      });
  }
);

Cypress.Commands.add(
  "createBusinessProfileWithHeaderCall",
  (
    businessProfileBody,
    apiKey,
    connectedMerchantId,
    globalState,
    expectedStatus,
    stateKey
  ) => {
    const baseUrl = globalState.get("baseUrl");
    const merchantId = globalState.get("merchantId");
    const url = `${baseUrl}/account/${merchantId}/business_profile`;

    return cy
      .request({
        method: "POST",
        url,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": apiKey,
          "x-connected-merchant-id": connectedMerchantId,
        },
        body: businessProfileBody,
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        expect(response.status).to.equal(expectedStatus);

        if (response.status === 200) {
          expect(response.body).to.have.property("profile_id");

          if (stateKey) {
            globalState.set(stateKey, response.body.profile_id);
          }
        }
      });
  }
);

Cypress.Commands.add(
  "listPaymentsWithApiKeyCall",
  (apiKey, globalState, excludedPaymentIdKey) => {
    const baseUrl = globalState.get("baseUrl");
    const url = `${baseUrl}/payments/list`;

    return cy
      .request({
        method: "GET",
        url,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": apiKey,
        },
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        if (response.status === 200) {
          expect(response.body).to.have.property("data");
          expect(response.body.data).to.be.an("array");

          if (excludedPaymentIdKey) {
            const excludedPaymentId = globalState.get(excludedPaymentIdKey);
            const hasExcludedPayment = response.body.data.some(
              (payment) => payment.payment_id === excludedPaymentId
            );
            expect(hasExcludedPayment).to.be.false;
          }
        } else {
          throw new Error(
            `List payments call failed with status: ${response.status} and body: ${JSON.stringify(response.body)}`
          );
        }
      });
  }
);

Cypress.Commands.add(
  "createConnectorWithHeaderCall",
  (connectorBody, apiKey, connectedMerchantId, globalState, expectedStatus) => {
    const baseUrl = globalState.get("baseUrl");
    const merchantId = globalState.get("merchantId");
    const url = `${baseUrl}/account/${merchantId}/connectors`;

    return cy
      .request({
        method: "POST",
        url,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": apiKey,
          "x-connected-merchant-id": connectedMerchantId,
        },
        body: connectorBody,
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);

        expect(response.status).to.equal(expectedStatus);

        if (response.status === 200) {
          expect(response.body).to.have.property("connector_name");
        }
      });
  }
);

Cypress.Commands.add("listDisputesCallTest", (data, globalState) => {
  const { Response: resData } = data || {};

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/disputes/list`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.status === 200) {
        globalState.set("disputesList", response.body.data || response.body);
        if (Array.isArray(response.body) && response.body.length > 0) {
          globalState.set("disputeId", response.body[0].dispute_id);
        } else if (response.body.data && response.body.data.length > 0) {
          globalState.set("disputeId", response.body.data[0].dispute_id);
        }
      }
      if (resData && resData.body) {
        for (const key in resData.body) {
          // Only assert if expected value is defined
          if (resData.body[key] !== undefined) {
            expect(
              response.body[key],
              `"${key}" in response body`
            ).to.deep.equal(resData.body[key]);
          }
        }
      }
    });
  });
});

Cypress.Commands.add("retrieveDisputeCallTest", (data, globalState) => {
  const { Response: resData } = data || {};
  const disputeId = globalState.get("disputeId");

  if (!disputeId) {
    cy.log("No disputeId found in globalState, skipping retrieve dispute");
    return;
  }

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/disputes/${disputeId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.status === 200) {
        expect(response.body.dispute_id).to.equal(disputeId);
        globalState.set("disputeStage", response.body.dispute_stage);
        globalState.set("disputeStatus", response.body.dispute_status);
      }
      if (resData && resData.body) {
        for (const key in resData.body) {
          expect(resData.body[key]).to.equal(response.body[key]);
        }
      }
    });
  });
});

Cypress.Commands.add("acceptDisputeCallTest", (data, globalState) => {
  const { Response: resData } = data || {};
  const disputeId = globalState.get("disputeId");

  if (!disputeId) {
    cy.log("No disputeId found in globalState, skipping accept dispute");
    return;
  }

  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/disputes/accept/${disputeId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (response.status === 200) {
        globalState.set("disputeStatus", response.body.dispute_status);
        globalState.set("disputeStage", response.body.dispute_stage);
      }
      if (resData && resData.body) {
        for (const key in resData.body) {
          expect(resData.body[key]).to.equal(response.body[key]);
        }
      }
    });
  });
});

Cypress.Commands.add(
  "submitEvidenceCallTest",
  (requestBody, data, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const disputeId = globalState.get("disputeId");

    if (!disputeId) {
      cy.log("No disputeId found in globalState, skipping submit evidence");
      return;
    }

    execConfig(validateConfig(configs));

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }
    requestBody.dispute_id = disputeId;

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/disputes/evidence`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          globalState.set("disputeStatus", response.body.dispute_status);
          globalState.set("disputeStage", response.body.dispute_stage);
        }
        if (resData && resData.body) {
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
        }
      });
    });
  }
);

Cypress.Commands.add("retrieveDisputeEvidenceCallTest", (data, globalState) => {
  const { Response: resData } = data || {};
  const disputeId = globalState.get("disputeId");

  if (!disputeId) {
    cy.log(
      "No disputeId found in globalState, skipping retrieve dispute evidence"
    );
    return;
  }

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/disputes/evidence/${disputeId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.headers["content-type"]).to.include("application/json");
      if (resData && resData.body) {
        for (const key in resData.body) {
          expect(resData.body[key]).to.equal(response.body[key]);
        }
      }
    });
  });
});

Cypress.Commands.add("fetchDisputesCallTest", (data, globalState) => {
  const { Response: resData } = data || {};
  const connectorId = globalState.get("connectorId");

  if (!connectorId) {
    cy.log("No connectorId found in globalState, skipping fetch disputes");
    return;
  }

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/disputes/${connectorId}/fetch`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      // fetch-disputes endpoint may return text/plain content type
      if (resData && resData.body) {
        for (const key in resData.body) {
          expect(resData.body[key]).to.deep.equal(response.body[key]);
        }
      }
    });
  });
});

Cypress.Commands.add(
  "listDisputesWithFilterCallTest",
  (queryParams, data, globalState) => {
    const { Response: resData } = data || {};

    const queryString = Object.entries(queryParams || {})
      .filter(([, v]) => v !== undefined && v !== null)
      .map(([k, v]) => `${k}=${encodeURIComponent(v)}`)
      .join("&");

    const url = `${globalState.get("baseUrl")}/disputes/list${queryString ? `?${queryString}` : ""}`;

    cy.request({
      method: "GET",
      url,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          if (
            response.headers["content-type"] &&
            response.headers["content-type"].includes("application/json")
          ) {
            const disputes = Array.isArray(response.body)
              ? response.body
              : response.body.data || [];
            globalState.set("disputesList", disputes);
            if (disputes.length > 0) {
              globalState.set("disputeId", disputes[0].dispute_id);
            }
          }
          if (resData && resData.body) {
            for (const key in resData.body) {
              if (resData.body[key] !== undefined) {
                expect(response.body[key]).to.deep.equal(resData.body[key]);
              }
            }
          }
        } else {
          if (resData && resData.status) {
            expect(response.status).to.equal(resData.status);
          }
          if (
            response.headers["content-type"] &&
            response.headers["content-type"].includes("application/json") &&
            response.body &&
            response.body.error
          ) {
            defaultErrorHandler(response, resData);
          }
        }
      });
    });
  }
);

Cypress.Commands.add(
  "retrieveDisputeByIdCallTest",
  (disputeId, data, globalState) => {
    const { Response: resData } = data || {};

    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/disputes/${disputeId}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          expect(response.body.dispute_id).to.equal(disputeId);
          globalState.set("disputeStage", response.body.dispute_stage);
          globalState.set("disputeStatus", response.body.dispute_status);
        }
        if (resData && resData.status) {
          expect(response.status).to.equal(resData.status);
        }
        if (resData && resData.body) {
          if (response.body.error) {
            for (const key in resData.body.error) {
              expect(response.body.error[key]).to.equal(
                resData.body.error[key]
              );
            }
          }
        }
      });
    });
  }
);

Cypress.Commands.add(
  "acceptDisputeByIdCallTest",
  (disputeId, data, globalState) => {
    const { Response: resData } = data || {};

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/disputes/accept/${disputeId}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          globalState.set("disputeStatus", response.body.dispute_status);
          globalState.set("disputeStage", response.body.dispute_stage);
        }
        if (resData && resData.status) {
          expect(response.status).to.equal(resData.status);
        }
        if (resData && resData.body) {
          if (response.body.error) {
            for (const key in resData.body.error) {
              expect(response.body.error[key]).to.equal(
                resData.body.error[key]
              );
            }
          }
        }
      });
    });
  }
);

Cypress.Commands.add(
  "submitDisputeEvidenceByIdCallTest",
  (requestBody, data, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    execConfig(validateConfig(configs));

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/disputes/evidence`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          globalState.set("disputeStatus", response.body.dispute_status);
          globalState.set("disputeStage", response.body.dispute_stage);
        }
        if (resData && resData.status) {
          expect(response.status).to.equal(resData.status);
        }
        if (resData && resData.body) {
          if (response.body.error) {
            for (const key in resData.body.error) {
              expect(response.body.error[key]).to.equal(
                resData.body.error[key]
              );
            }
          }
        }
      });
    });
  }
);

Cypress.Commands.add(
  "attachDisputeEvidenceFileCallTest",
  (data, globalState) => {
    const { Response: resData } = data || {};

    cy.request({
      method: "PUT",
      url: `${globalState.get("baseUrl")}/disputes/evidence`,
      headers: {
        "api-key": globalState.get("apiKey"),
        "Content-Type": "multipart/form-data",
      },
      body: {
        purpose: "dispute_evidence",
        file: "@/dev/null;filename=empty.pdf",
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (resData && resData.status) {
          expect(response.status).to.equal(resData.status);
        }
        if (resData && resData.body) {
          if (response.body.error) {
            for (const key in resData.body.error) {
              expect(response.body.error[key]).to.equal(
                resData.body.error[key]
              );
            }
          }
        }
      });
    });
  }
);

Cypress.Commands.add(
  "fetchDisputesFromConnectorCallTest",
  (connectorId, queryParams, data, globalState) => {
    const { Response: resData } = data || {};

    const queryString = Object.entries(queryParams || {})
      .filter(([, v]) => v !== undefined && v !== null)
      .map(([k, v]) => `${k}=${encodeURIComponent(v)}`)
      .join("&");

    const url = `${globalState.get("baseUrl")}/disputes/${connectorId}/fetch${queryString ? `?${queryString}` : ""}`;

    cy.request({
      method: "GET",
      url,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          cy.task(
            "cli_log",
            `Fetched disputes from connector ${connectorId}: ${JSON.stringify(response.body)}`
          );
        }
        if (resData && resData.status) {
          expect(response.status).to.equal(resData.status);
        }
        if (resData && resData.body) {
          if (response.body.error) {
            for (const key in resData.body.error) {
              expect(response.body.error[key]).to.deep.equal(
                resData.body.error[key]
              );
            }
          }
        }
      });
    });
  }
);

Cypress.Commands.add(
  "createConfirmPaymentDynamicRouting",
  (
    createConfirmPaymentBody,
    data,
    authentication_type,
    capture_method,
    globalState
  ) => {
    const { Request: reqData, Response: resData } = data || {};

    const profile_id = globalState.get("profileId");
    const customer_id = globalState.get("customerId");

    createConfirmPaymentBody.authentication_type = authentication_type;
    createConfirmPaymentBody.capture_method = capture_method;
    createConfirmPaymentBody.profile_id = profile_id;
    createConfirmPaymentBody.customer_id = customer_id;

    globalState.set("captureMethod", capture_method);
    globalState.set(
      "paymentAmount",
      createConfirmPaymentBody.amount || (reqData && reqData.amount)
    );
    globalState.set(
      "paymentCurrency",
      createConfirmPaymentBody.currency || (reqData && reqData.currency)
    );

    for (const key in reqData) {
      createConfirmPaymentBody[key] = reqData[key];
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: createConfirmPaymentBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          globalState.set("paymentAmount", createConfirmPaymentBody.amount);
          globalState.set("paymentID", response.body.payment_id);
          globalState.set("clientSecret", response.body.client_secret);

          const routedConnector = response.body.connector;
          globalState.set("connectorId", routedConnector);

          if (routedConnector === "adyen") {
            globalState.set(
              "merchantConnectorId",
              globalState.get("adyenMcaId")
            );
          } else {
            globalState.set(
              "merchantConnectorId",
              globalState.get("stripeMcaId")
            );
          }

          for (const key in resData.body) {
            // Skip connector comparison for dynamic routing - either stripe or adyen is valid
            if (key === "connector") {
              expect(response.body[key]).to.be.oneOf(["adyen", "stripe"]);
            } else {
              expect(resData.body[key], [key]).to.deep.equal(
                response.body[key]
              );
            }
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("retrievePaymentDynamicRoutingTest", ({ globalState }) => {
  const payment_id = globalState.get("paymentID");

  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/payments/${payment_id}?force_sync=true`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(200);
      expect(response.body.payment_id).to.equal(payment_id);
      expect(response.body.connector).to.equal(globalState.get("connectorId"));
    });
  });
});

Cypress.Commands.add(
  "toggleDynamicRoutingByType",
  (routingType, data, globalState) => {
    const { Response: resData } = data || {};
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get("profileId");

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/account/${merchantId}/business_profile/${profileId}/dynamic_routing/${routingType}/toggle?enable=dynamic_connector_selection`,
      headers: {
        "api-key": globalState.get("apiKey"),
        "Content-Type": "application/json",
      },
      failOnStatusCode: false,
      body: {},
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          for (const key in resData.body) {
            expect(resData.body[key]).to.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("blocklistToggle", (status, globalState) => {
  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");
  const url = `${baseUrl}/blocklist/toggle?status=${status}`;

  cy.request({
    method: "POST",
    url: url,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        cy.log(`Blocklist toggled successfully to status: ${status}`);
      } else {
        throw new Error(
          `Blocklist toggle failed with status: ${response.status} and message: ${response.body?.error?.message}`
        );
      }
    });
  });
});

Cypress.Commands.add(
  "mitUsingCardWithLimitedData",
  (requestBody, data, globalState) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};
    const configInfo = execConfig(validateConfig(configs));
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);

    for (const key in reqData) {
      requestBody[key] = reqData[key];
    }

    requestBody.profile_id = profileId;

    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");

    cy.request({
      method: "POST",
      url: `${baseUrl}/payments`,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        if (response.status === 200) {
          expect(response.headers["content-type"]).to.include(
            "application/json"
          );
          globalState.set("paymentID", response.body.payment_id);
          for (const key in resData.body) {
            expect(resData.body[key], [key]).to.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "createPaymentAndCaptureConnector",
  (createConfirmPaymentBody, allowedConnectors, globalState) => {
    const baseUrl = globalState.get("baseUrl");
    const apiKey = globalState.get("apiKey");
    const profileId = globalState.get("profileId");
    const customerId = globalState.get("customerId");

    cy.request({
      method: "POST",
      url: `${baseUrl}/payments`,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
      body: {
        ...createConfirmPaymentBody,
        profile_id: profileId,
        customer_id: customerId,
      },
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      cy.wrap(response).then(() => {
        expect(response.status).to.eq(200);
        const actualConnector = response.body.connector;
        expect(actualConnector).to.be.oneOf(allowedConnectors);

        globalState.set("connectorId", actualConnector);
        const mcaKey = `${actualConnector}McaId`;
        globalState.set("merchantConnectorId", globalState.get(mcaKey));
        globalState.set("paymentID", response.body.payment_id);
        globalState.set("paymentAmount", response.body.amount);
      });
    });
  }
);

Cypress.Commands.add(
  "assertNetworkTransactionId",
  (globalState, shouldExist = true) => {
    const ntid = globalState.get("networkTransactionId");
    if (shouldExist) {
      expect(ntid, "network_transaction_id").to.exist;
      expect(ntid, "network_transaction_id").to.not.be.empty;
    } else {
      expect(
        ntid === undefined || ntid === null,
        "network_transaction_id should not exist for excluded connector"
      ).to.be.true;
    }
  }
);

// ============================================
// Card Issuer Management Commands
// ============================================

Cypress.Commands.add("createCardIssuer", (body, globalState) => {
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "POST",
    url: `${baseUrl}/card_issuers`,
    headers: {
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    body: body,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        globalState.set("cardIssuerId", response.body.id);
        globalState.set("cardIssuerName", response.body.issuer_name);
        expect(response.body).to.have.property("id");
        expect(response.body).to.have.property("issuer_name");
        expect(response.body.issuer_name).to.equal(body.issuer_name);
      } else if (response.status === 400) {
        expect(response.body.error).to.exist;
      } else if (response.status === 409) {
        expect(response.body.error).to.exist;
        expect(response.body.error.code).to.equal("IR_00");
      }
    });
  });
});

Cypress.Commands.add("listCardIssuers", (globalState) => {
  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "GET",
    url: `${baseUrl}/card_issuers`,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(200);
      expect(Array.isArray(response.body.issuers)).to.be.true;
    });
  });
});

Cypress.Commands.add("updateCardIssuer", (id, body, globalState) => {
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "PUT",
    url: `${baseUrl}/card_issuers/${id}`,
    headers: {
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    body: body,
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.body).to.have.property("id", id);
        expect(response.body).to.have.property("issuer_name");
        if (body.issuer_name) {
          expect(response.body.issuer_name).to.equal(body.issuer_name);
        }
      } else if (response.status === 404) {
        expect(response.status).to.equal(404);
      } else if (response.status === 400) {
        expect(response.body.error).to.exist;
      }
    });
  });
});

Cypress.Commands.add("verifyIframeRedirection", (globalState, options = {}) => {
  const {
    expectRedirectInsidePopup = true,
    expectNullNextActionUrl = true,
    expectedStatus = "requires_customer_action",
  } = options;

  expect(globalState.get("paymentIntentStatus")).to.equal(expectedStatus);

  if (expectRedirectInsidePopup) {
    expect(globalState.get("nextActionType")).to.equal("redirect_inside_popup");
    expect(globalState.get("nextActionUrl")).to.not.be.null;
  } else {
    expect(
      globalState.get("nextActionType"),
      "nextActionType should not be redirect_inside_popup"
    ).to.not.equal("redirect_inside_popup");
    if (expectNullNextActionUrl) {
      expect(globalState.get("nextActionUrl"), "nextActionUrl should be null")
        .to.be.null;
    }
  }
});
// ============================================
// Payment Method Collect Link Commands
// ============================================

Cypress.Commands.add(
  "paymentMethodCollectLinkCreate",
  (requestBody, data, globalState) => {
    const { Request: reqData, Response: resData } = data || {};

    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const customerId = globalState.get("customerId");
    const url = `${baseUrl}/payment_methods/collect`;

    const body = {
      ...requestBody,
      ...reqData,
      customer_id: customerId,
    };

    cy.request({
      method: "POST",
      url: url,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body: body,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          globalState.set("pmCollectId", response.body.pm_collect_link_id);
          globalState.set("pmCollectLink", response.body.link);

          expect(response.body).to.have.property("pm_collect_link_id").and.not
            .be.empty;
          expect(response.body).to.have.property("link").and.not.be.empty;
          expect(response.body).to.have.property("customer_id").and.not.be
            .empty;
        }

        if (resData && resData.body) {
          for (const key in resData.body) {
            if (resData.body[key] !== undefined) {
              expect(response.body[key]).to.deep.equal(resData.body[key]);
            }
          }
        }
      });
    });
  }
);

Cypress.Commands.add("paymentMethodCollectLinkRender", (data, globalState) => {
  const { Response: resData } = data || {};

  const baseUrl = globalState.get("baseUrl");
  const merchantId = globalState.get("merchantId");
  const pmCollectId = globalState.get("pmCollectId");

  if (!pmCollectId) {
    cy.log("No pmCollectId found in globalState, skipping render call");
    return;
  }

  const url = `${baseUrl}/payment_methods/collect/${merchantId}/${pmCollectId}`;

  cy.request({
    method: "GET",
    url: url,
    headers: {
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        expect(response.headers["content-type"]).to.include("text/html");
        expect(response.body).to.be.a("string");
      } else if (response.status === 400 || response.status === 404) {
        if (resData && resData.body) {
          for (const key in resData.body) {
            expect(response.body[key]).to.deep.equal(resData.body[key]);
          }
        }
      }
    });
  });
});

// ============================================
// Payment Link Commands
// ============================================

Cypress.Commands.add(
  "createPaymentIntentWithPaymentLinkTest",
  (
    createPaymentBody,
    data,
    authentication_type,
    capture_method,
    globalState
  ) => {
    const { Request: reqData = {}, Response: resData = {} } = data || {};

    const profile_id =
      globalState.get("profileId") || globalState.get("defaultProfileId");

    const requestBody = {
      ...createPaymentBody,
      ...reqData,
      authentication_type: authentication_type || "no_three_ds",
      capture_method: capture_method || "automatic",
      customer_id: globalState.get("customerId"),
      profile_id: profile_id,
      payment_link: true,
      return_url: reqData.return_url || "https://example.com/return",
    };

    globalState.set("paymentAmount", requestBody.amount);

    const headers = {
      "Content-Type": "application/json",
      Accept: "application/json",
      "api-key": globalState.get("apiKey"),
    };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers,
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (resData.status === 200 || response.status === 200) {
          expect(response.status).to.equal(200);
          expect(response.body).to.have.property("payment_id");
          expect(response.body).to.have.property("client_secret");
          expect(response.body).to.have.property("payment_link");
          expect(response.body.payment_link).to.have.property("link");
          expect(response.body.payment_link).to.have.property(
            "payment_link_id"
          );

          globalState.set("paymentID", response.body.payment_id);
          globalState.set("clientSecret", response.body.client_secret);
          globalState.set(
            "paymentLinkId",
            response.body.payment_link.payment_link_id
          );
          globalState.set("paymentLinkUrl", response.body.payment_link.link);

          cy.task(
            "cli_log",
            `Payment Link created: ${response.body.payment_link.payment_link_id}`
          );
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

// ============================================
// OIDC Authentication Commands
// ============================================
// OIDC Authentication Commands
// ============================================

/**
 * OIDC Discovery Document call - GET /.well-known/openid-configuration
 * Validates that the discovery document contains required OIDC fields
 * Stores discovered token and JWKS endpoints in globalState for subsequent calls
 */
Cypress.Commands.add("oidcDiscoveryCallTest", (globalState) => {
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "GET",
    url: `${baseUrl}/.well-known/openid-configuration`,
    headers: {
      Accept: "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.eq(200);
      expect(response.body).to.have.property("issuer");
      expect(response.body).to.have.property("authorization_endpoint");
      expect(response.body).to.have.property("token_endpoint");
      expect(response.body).to.have.property("jwks_uri");

      globalState.set("oidcTokenEndpoint", response.body.token_endpoint);
      globalState.set("oidcJwksUri", response.body.jwks_uri);

      cy.task("cli_log", `Token endpoint: ${response.body.token_endpoint}`);
      cy.task("cli_log", `JWKS URI: ${response.body.jwks_uri}`);
    });
  });
});

/**
 * Tests the /oidc/authorize route on the API server.
 * Hardcoded path with query params for OIDC authorize flow verification.
 */
Cypress.Commands.add("oidcAuthorizeRouteCheck", (globalState) => {
  const baseUrl = globalState.get("baseUrl");
  const path = `/oidc/authorize?client_id=test&redirect_uri=http://localhost/callback&scope=openid&response_type=code&state=test-state&nonce=test-nonce`;

  cy.request({
    method: "GET",
    url: `${baseUrl}${path}`,
    headers: {
      Accept: "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.be.oneOf([
        200, 301, 302, 307, 308, 400, 401, 403,
      ]);

      cy.task("cli_log", `${path} responded with status ${response.status}`);
    });
  });
});

/**
 * OIDC JWKS Endpoint call - GET /oauth2/jwks
 * Fetches the JSON Web Key Set for OIDC token validation.
 * Asserts 200 with {"keys": [...]} which is the correct behavior when OIDC is enabled.
 * A 500/OI_05 response indicates a malformed OIDC signing key configuration on the server,
 * which is a real defect — not an acceptable outcome. That defect should surface as a test
 * failure rather than being masked.
 */
Cypress.Commands.add("oidcJwksCallTest", (globalState) => {
  const jwksUri = globalState.get("oidcJwksUri");
  const url = jwksUri || `${globalState.get("baseUrl")}/oauth2/jwks`;

  cy.request({
    method: "GET",
    url: url,
    headers: {
      Accept: "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.eq(200);
      expect(response.body).to.have.property("keys");
      expect(response.body.keys).to.be.an("array");
    });
  });
});

/**
 * OIDC Token Endpoint Probe call - POST /oauth2/token
 * Probes the token endpoint to verify it exists and responds appropriately
 * Does not perform actual token exchange (requires valid auth code)
 */
Cypress.Commands.add("oidcTokenEndpointProbeCallTest", (globalState) => {
  cy.request({
    method: "POST",
    url: globalState.get("oidcTokenEndpoint"),
    headers: {
      Accept: "application/json",
      "Content-Type": "application/x-www-form-urlencoded",
    },
    body: "grant_type=authorization_code&code=invalid&redirect_uri=http://localhost/callback",
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.be.oneOf([200, 400, 401, 403]);
      cy.task(
        "cli_log",
        `/oauth2/token responded with status ${response.status} (route exists)`
      );
    });
  });
});

Cypress.Commands.add(
  "relayCallTest",
  (requestBody, data, globalState, isErrorTest = false) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);

    let body;
    if (isErrorTest) {
      body = reqData || {};
    } else {
      requestBody.connector_resource_id = globalState.get(
        "connectorTransactionID"
      );
      requestBody.connector_id = globalState.get("merchantConnectorId");

      for (const key in reqData) {
        requestBody[key] = reqData[key];
      }
      body = requestBody;
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/relay`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
        "X-Profile-Id": profileId,
        "X-Idempotency-Key": isErrorTest
          ? `relay_err_${Date.now()}`
          : `relay_${Date.now()}`,
      },
      failOnStatusCode: false,
      body,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (isErrorTest) {
          defaultErrorHandler(response, resData);
        } else if (response.status === 200) {
          globalState.set("relayId", response.body.id);
          for (const key in resData.body) {
            expect(resData.body[key], key).to.deep.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("initiatePaymentLinkTest", (data, globalState) => {
  const paymentLinkUrl = globalState.get("paymentLinkUrl");

  if (!paymentLinkUrl) {
    cy.task("cli_log", "Skipping: No payment link URL available");
    return;
  }

  const runningInCI = RequestBodyUtils.isCI();

  if (runningInCI) {
    cy.request({
      method: "GET",
      url: paymentLinkUrl,
      failOnStatusCode: false,
      followRedirect: true,
      timeout: 30000,
    }).then((response) => {
      const contentType = response.headers["content-type"] || "";
      const isHtml = contentType.includes("text/html");

      if (response.status === 200 && isHtml) {
        const bodyText = typeof response.body === "string" ? response.body : "";
        const hasHyperLoader =
          bodyText.includes("HyperLoader") ||
          bodyText.includes("hyperloader-sdk");

        if (hasHyperLoader) {
          cy.task(
            "cli_log",
            "Payment Link page validated (CI): contains HyperLoader SDK"
          );
        } else {
          cy.task(
            "cli_log",
            `Payment Link page validated (CI): status=${response.status}, body length=${bodyText.length}`
          );
        }

        expect(response.status).to.equal(200);
        expect(isHtml).to.be.true;
      } else {
        cy.task(
          "cli_log",
          `Payment Link non-HTML or error response (CI): status=${response.status}, content-type=${contentType}`
        );
        expect(response.status).to.equal(200);
      }
    });
  } else {
    cy.visit(paymentLinkUrl, { failOnStatusCode: false });

    cy.get("body", { timeout: 30000 }).then(($body) => {
      const bodyText = $body.text() || "";
      const hasHyperLoader =
        bodyText.includes("HyperLoader") ||
        $body.find("#hyperloader-sdk").length > 0;

      if (hasHyperLoader) {
        cy.task("cli_log", "Payment Link page loaded with HyperLoader SDK");
      } else {
        cy.task(
          "cli_log",
          `Payment Link page loaded (body length: ${bodyText.length})`
        );
      }
    });
  }
});

Cypress.Commands.add("retrievePaymentLinkTest", (data, globalState) => {
  const paymentLinkId = globalState.get("paymentLinkId");
  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");

  if (!paymentLinkId) {
    cy.task("cli_log", "Skipping: No payment link ID available");
    return;
  }

  cy.request({
    method: "GET",
    url: `${baseUrl}/payment_link/${paymentLinkId}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(200);
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body).to.have.property("payment_link_id", paymentLinkId);
      expect(response.body).to.have.property("link_to_pay");
      expect(response.body).to.have.property("status");

      cy.task("cli_log", `Payment Link retrieved: ${response.body.status}`);
    });
  });
});

Cypress.Commands.add("listPaymentLinksTest", (data, globalState) => {
  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "POST",
    url: `${baseUrl}/payment_link/list`,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    body: {
      limit: 10,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(200);
      expect(response.headers["content-type"]).to.include("application/json");
      expect(response.body).to.be.an("object");
      expect(response.body).to.have.property("data").that.is.an("array");
      expect(response.body).to.have.property("size").that.is.a("number");
      expect(response.body).to.have.property("total_count").that.is.a("number");

      cy.task(
        "cli_log",
        `Listed ${response.body.size} payment links (total: ${response.body.total_count})`
      );
    });
  });
});

Cypress.Commands.add(
  "createPaymentWithoutPaymentLinkTest",
  (createPaymentBody, globalState) => {
    const profile_id =
      globalState.get("profileId") || globalState.get("defaultProfileId");

    const requestBody = {
      ...createPaymentBody,
      currency: "USD",
      amount: 6000,
      description: "Test without Payment Link",
      email: "test@example.com",
      authentication_type: "no_three_ds",
      capture_method: "automatic",
      customer_id: globalState.get("customerId"),
      profile_id: profile_id,
    };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(200);
        expect(response.body).to.have.property("payment_id");
        expect(response.body.payment_link).to.be.null;
      });
    });
  }
);

Cypress.Commands.add(
  "retrieveRelayCallTest",
  (data, globalState, forceSync = false, relayIdOverride = null) => {
    const { Configs: configs = {}, Response: resData } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);
    const relayId = relayIdOverride || globalState.get("relayId");

    const url = forceSync
      ? `${globalState.get("baseUrl")}/relay/${relayId}?force_sync=true`
      : `${globalState.get("baseUrl")}/relay/${relayId}`;

    cy.request({
      method: "GET",
      url,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
        "X-Profile-Id": profileId,
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");
        if (response.status === 200) {
          expect(response.body.id).to.equal(relayId);
          for (const key in resData.body) {
            expect(resData.body[key], key).to.deep.equal(response.body[key]);
          }
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add(
  "confirmWithSdkAuthTest",
  (confirmBody, data, confirm, globalState, overrideSdkAuth) => {
    const {
      Configs: configs = {},
      Request: reqData,
      Response: resData,
    } = data || {};

    const configInfo = execConfig(validateConfig(configs));
    const merchantConnectorId = globalState.get(
      `${configInfo.merchantConnectorPrefix}Id`
    );
    const paymentIntentID = globalState.get("paymentID");
    const profileId = globalState.get(`${configInfo.profilePrefix}Id`);
    const url = `${globalState.get("baseUrl")}/payments/${paymentIntentID}/confirm`;

    if (confirmBody.split_payments) {
      delete confirmBody.split_payments;
    }

    const sdkAuth = globalState.get("sdkAuthorization") || "";
    const authParts = {};
    if (sdkAuth) {
      try {
        const decodedSdkAuth = atob(sdkAuth);
        decodedSdkAuth.split(",").forEach((part) => {
          const [key, ...valueParts] = part.split("=");
          authParts[key.trim()] = valueParts.join("=").trim();
        });
      } catch (e) {
        Cypress.log({
          name: "confirmWithSdkAuthTest",
          message: `Failed to decode sdkAuthorization: ${e.message}`,
        });
      }
    } else {
      Cypress.log({
        name: "confirmWithSdkAuthTest",
        message:
          "sdkAuthorization is empty - falling back to publishable_key auth",
      });
    }

    const publishableKey =
      authParts["publishable_key"] || globalState.get("publishableKey");
    const clientSecret =
      authParts["client_secret"] || globalState.get("clientSecret");
    const profileIdForHeader = authParts["profile_id"] || profileId;
    const customerIdFromAuth = authParts["customer_id"];
    const paymentIdFromAuth = authParts["payment_id"];

    let authorizationHeader;
    if (overrideSdkAuth === "missing_session") {
      // Legacy fallback: do NOT send Authorization header.
      // confirmWithSdkAuthTest will naturally fall back to api-key header
      // and client_secret in body when authorizationHeader is undefined.
      authorizationHeader = undefined;
    } else if (overrideSdkAuth === "invalid_session") {
      let header = `profile_id=${profileIdForHeader},publishable_key=${publishableKey},client_secret=${clientSecret},client_session_id=cs_invalid_tampered_session_id`;
      if (customerIdFromAuth) header += `,customer_id=${customerIdFromAuth}`;
      if (paymentIdFromAuth) header += `,payment_id=${paymentIdFromAuth}`;
      authorizationHeader = btoa(header);
    } else if (
      overrideSdkAuth &&
      overrideSdkAuth !== "missing_session" &&
      overrideSdkAuth !== "invalid_session"
    ) {
      authorizationHeader = overrideSdkAuth;
    } else {
      authorizationHeader = sdkAuth;
    }

    if (!authorizationHeader) {
      confirmBody.client_secret = clientSecret;
    }
    confirmBody.confirm = confirm;
    confirmBody.profile_id = profileId;

    for (const key in reqData) {
      if (key !== "split_payments") {
        confirmBody[key] = reqData[key];
      }
    }

    if (!reqData?.setup_future_usage && confirmBody.setup_future_usage) {
      delete confirmBody.setup_future_usage;
    }

    const headers = {
      "Content-Type": "application/json",
    };
    if (authorizationHeader) {
      headers["Authorization"] = authorizationHeader;
    } else {
      headers["api-key"] = publishableKey;
    }

    cy.request({
      method: "POST",
      url: url,
      headers: headers,
      failOnStatusCode: false,
      body: confirmBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      storeRequestId(response.headers["x-request-id"], globalState);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          globalState.set("paymentID", paymentIntentID);
          updateConnectorState(globalState, response.body.connector);
          globalState.set(
            "connectorTransactionID",
            response.body.connector_transaction_id
          );
          globalState.set("paymentIntentStatus", response.body.status);

          const expectedConnector = getOriginalConnectorName(
            globalState.get("connectorId")
          );
          expect(response.body.connector, "connector").to.equal(
            expectedConnector
          );
          expect(paymentIntentID, "payment_id").to.equal(
            response.body.payment_id
          );
          expect(response.body.payment_method_data, "payment_method_data").to
            .not.be.empty;
          expect(merchantConnectorId, "connector_id").to.equal(
            response.body.merchant_connector_id
          );

          for (const key in resData.body) {
            expect(resData.body[key], [key]).to.deep.equal(response.body[key]);
          }

          validateErrorMessage(response, resData);
        } else {
          const errorDetail = `status=${response.status} body=${JSON.stringify(response.body)}`;
          if (resData.status === 200) {
            throw new Error(
              `Expecting valid response but got an error response: ${errorDetail}`
            );
          }
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("retrieveNonExistentPaymentLinkTest", (globalState) => {
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/payment_link/non_existent_link_12345`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(404);
    });
  });
});

/**
 * Fetches merchant account config and stores payment response hash settings in globalState.
 * Merchants are created with the key from getPaymentResponseHashKey (the test
 * default, or CYPRESS_PAYMENT_RESPONSE_HASH_KEY); account responses expose only
 * its first four characters.
 * Also skips the suite if enable_payment_response_hash is false/absent.
 *
 * The backend falls back to merchant-account-level settings when business profile
 * fields are unset, so we fetch from the merchant account endpoint to reliably
 * read the payment_response_hash configuration.
 *
 * @param {Object} globalState - The global state object
 */
Cypress.Commands.add("fetchPaymentResponseHashConfig", (globalState) => {
  const merchantId = globalState.get("merchantId");
  const baseUrl = globalState.get("baseUrl");
  const url = `${baseUrl}/accounts/${merchantId}`;

  cy.request({
    method: "GET",
    url,
    headers: {
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    failOnStatusCode: false,
  }).then((response) => {
    if (!response || response.status !== 200) {
      cy.task(
        "cli_log",
        `Failed to fetch merchant account config (status: ${response?.status}) - skipping spec`
      );
      return;
    }

    const enablePaymentResponseHash =
      response.body.enable_payment_response_hash;
    const paymentResponseHashKeyPrefix =
      response.body.payment_response_hash_key;

    if (!enablePaymentResponseHash) {
      cy.task(
        "cli_log",
        "enable_payment_response_hash is false/absent - skipping spec"
      );
      // Explicitly store false so the negative test can distinguish
      // "confirmed disabled" from "fetch failed"
      globalState.set("enablePaymentResponseHash", false);
      return;
    }

    // Signature verification requires the full configured key, not the API prefix.
    const paymentResponseHashKey = RequestBodyUtils.getPaymentResponseHashKey();

    expect(
      paymentResponseHashKeyPrefix,
      "payment_response_hash_key prefix"
    ).to.equal(Array.from(paymentResponseHashKey).slice(0, 4).join(""));

    globalState.set("paymentResponseHashKey", paymentResponseHashKey);
    globalState.set("enablePaymentResponseHash", true);

    cy.task(
      "cli_log",
      `Merchant account config verified - enable_payment_response_hash: true, key length: ${paymentResponseHashKey.length}`
    );
  });
});

/**
 * Verifies that the payment response hash feature is properly configured on the business profile.
 *
 * The payment_response_hash feature adds HMAC signatures to redirect URLs (as
 * `signature` and `signature_algorithm` query params) and to outgoing webhook headers
 * (as `Stripe-Signature` or `X-Webhook-Signature`). It does NOT add a field to the
 * payment response JSON body.
 *
 * This command uses the values already stored in globalState by the before hook
 * (enablePaymentResponseHash and paymentResponseHashKey) — it does NOT re-fetch the
 * business profile API.
 *
 * @param {Object} globalState - The global state object
 */
Cypress.Commands.add("assertPaymentResponseHashEnabled", (globalState) => {
  const enablePaymentResponseHash = globalState.get(
    "enablePaymentResponseHash"
  );
  const hashKey = globalState.get("paymentResponseHashKey");

  expect(
    enablePaymentResponseHash,
    "enable_payment_response_hash should be true"
  ).to.equal(true);

  expect(hashKey, "payment_response_hash_key should exist").to.be.a("string")
    .and.not.be.empty;

  cy.task(
    "cli_log",
    `Payment response hash config verified - enable_payment_response_hash: true, key length: ${hashKey.length}`
  );
});

Cypress.Commands.add("verifyRedirectSignature", (globalState) => {
  const redirectUrl =
    globalState.get("redirectReturnUrl") || globalState.get("nextActionUrl");

  if (!redirectUrl) {
    cy.task(
      "cli_log",
      "No redirect URL in global state - redirect signature verification not applicable for this flow"
    );
    return;
  }

  const urlObj = new URL(redirectUrl);
  const signature = urlObj.searchParams.get("signature");
  const signatureAlgorithm = urlObj.searchParams.get("signature_algorithm");

  expect(signature, "signature should exist in redirect URL").to.be.a("string")
    .and.not.be.empty;

  // Validate hex format: exactly 128 lowercase hex characters
  expect(
    signature,
    `signature must be a valid ${SIGNATURE_HEX_LENGTH}-char hex string`
  ).to.match(/^[0-9a-f]{128}$/);

  expect(
    signatureAlgorithm,
    "signature_algorithm must be HMAC-SHA512"
  ).to.equal(EXPECTED_ALGORITHM);

  cy.task(
    "cli_log",
    `Redirect signature verified - algorithm: ${signatureAlgorithm}, signature length: ${signature.length}, hex format: valid`
  );
});

Cypress.Commands.add("computeAndVerifyRedirectSignature", (globalState) => {
  const hashKey = globalState.get("paymentResponseHashKey");
  expect(
    hashKey,
    "payment_response_hash_key should exist in global state"
  ).to.be.a("string").and.not.be.empty;

  const redirectUrl =
    globalState.get("redirectReturnUrl") || globalState.get("nextActionUrl");

  if (!redirectUrl) {
    cy.task(
      "cli_log",
      "No redirect URL in global state - HMAC computation not applicable for this flow"
    );
    return;
  }

  const urlObj = new URL(redirectUrl);
  const signature = urlObj.searchParams.get("signature");
  const signatureAlgorithm = urlObj.searchParams.get("signature_algorithm");

  expect(signature, "signature should exist in redirect URL").to.be.a("string")
    .and.not.be.empty;
  expect(
    signatureAlgorithm,
    "signature_algorithm must be HMAC-SHA512"
  ).to.equal(EXPECTED_ALGORITHM);

  const signatureParams = [];
  urlObj.searchParams.forEach((value, key) => {
    if (key !== "signature" && key !== "signature_algorithm") {
      signatureParams.push([key, value]);
    }
  });

  signatureParams.sort((a, b) => {
    if (a[0] < b[0]) return -1;
    if (a[0] > b[0]) return 1;
    return 0;
  });
  const signingPayload = signatureParams.map(([k, v]) => `${k}=${v}`).join("&");
  const algorithm = resolveAlgorithm(signatureAlgorithm);

  cy.task("computeHmac", {
    key: hashKey,
    message: signingPayload,
    algorithm,
  }).then((computedSignature) => {
    expect(computedSignature, "HMAC computation should not return null").to.not
      .be.null;

    expect(
      computedSignature,
      "Computed HMAC signature should match the received signature"
    ).to.equal(signature);

    globalState.set("computedSigningPayload", signingPayload);
    globalState.set("computedSignature", computedSignature);

    cy.task(
      "cli_log",
      `HMAC computed and verified (algorithm: ${EXPECTED_ALGORITHM}) - signing payload: ${signingPayload.substring(0, 80)}..., signature match: YES`
    );
  });
});

Cypress.Commands.add("verifyTamperedSignatureFails", (globalState) => {
  const computedSignature = globalState.get("computedSignature");
  const hashKey = globalState.get("paymentResponseHashKey");
  const signingPayload = globalState.get("computedSigningPayload");

  expect(
    computedSignature,
    "computedSignature must exist from prior step - ensure computeAndVerifyRedirectSignature was called first"
  ).to.be.a("string").and.not.be.empty;

  expect(
    hashKey,
    "payment_response_hash_key must exist in global state - ensure proper test setup"
  ).to.be.a("string").and.not.be.empty;

  expect(
    signingPayload,
    "computedSigningPayload must exist from prior step - ensure computeAndVerifyRedirectSignature was called first"
  ).to.be.a("string").and.not.be.empty;

  const algorithm = HASH_ALGO;
  const tamperedPayload = signingPayload + "&tampered=true";

  cy.task("computeHmac", {
    key: hashKey,
    message: tamperedPayload,
    algorithm,
  }).then((tamperedSignature) => {
    expect(
      tamperedSignature,
      "Tampered payload should produce a different signature"
    ).to.not.equal(computedSignature);

    cy.task(
      "cli_log",
      `Failure scenario verified - tampered payload produces different signature`
    );
  });
});

Cypress.Commands.add("verifyWrongKeySignatureFails", (globalState) => {
  const computedSignature = globalState.get("computedSignature");
  const signingPayload = globalState.get("computedSigningPayload");

  expect(
    computedSignature,
    "computedSignature must exist from prior step - ensure computeAndVerifyRedirectSignature was called first"
  ).to.be.a("string").and.not.be.empty;

  expect(
    signingPayload,
    "computedSigningPayload must exist from prior step - ensure computeAndVerifyRedirectSignature was called first"
  ).to.be.a("string").and.not.be.empty;

  const algorithm = HASH_ALGO;
  const wrongKey = "wrong_key_that_should_not_match";

  cy.task("computeHmac", {
    key: wrongKey,
    message: signingPayload,
    algorithm,
  }).then((wrongKeySignature) => {
    expect(
      wrongKeySignature,
      "Signature computed with wrong key should not match the correct signature"
    ).to.not.equal(computedSignature);

    cy.task(
      "cli_log",
      `Failure scenario verified - wrong-key signature does not match the correct signature`
    );
  });
});

Cypress.Commands.add("captureRedirectReturnUrl", (globalState) => {
  globalState.set("redirectReturnUrl", null);
  const paymentId = globalState.get("paymentID");
  cy.intercept(
    /\/redirect\/(?:token\/[^/]+\/)?(?:response|complete)\//,
    (req) => {
      // `includes`, not `startsWith`: the base URL can carry a prefix (e.g. /api)
      if (!new URL(req.url).pathname.includes(`/payments/${paymentId}/`))
        return;
      req.on("response", (response) => {
        const location = response.headers.location;
        if (
          typeof location === "string" &&
          new URL(location, req.url).searchParams.has("signature")
        ) {
          globalState.set("redirectReturnUrl", new URL(location, req.url).href);
        }
      });
    }
  );
});

// ============================================
// Forex Rates Commands
// ============================================

Cypress.Commands.add("getForexRates", (globalState) => {
  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "GET",
    url: `${baseUrl}/forex/rates`,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status).to.equal(200);
      expect(response.body).to.have.property("data");
      expect(response.body.data).to.have.property("base_currency");
      expect(response.body.data).to.have.property("conversion");
      expect(typeof response.body.data.conversion).to.equal("object");
      cy.task(
        "cli_log",
        `Forex rates - base_currency: ${response.body.data.base_currency}, rates count: ${Object.keys(response.body.data.conversion).length}`
      );
    });
  });
});

function requestForexConvert(
  baseUrl,
  apiKey,
  amount,
  fromCurrency,
  toCurrency
) {
  return cy.request({
    method: "GET",
    url: `${baseUrl}/forex/convert_from_minor?amount=${amount}&from_currency=${fromCurrency}&to_currency=${toCurrency}`,
    headers: {
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    failOnStatusCode: false,
  });
}

Cypress.Commands.add(
  "convertCurrency",
  (amount, fromCurrency, toCurrency, globalState, options = {}) => {
    const apiKey = options.apiKey || globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");

    requestForexConvert(baseUrl, apiKey, amount, fromCurrency, toCurrency).then(
      (response) => {
        logRequestId(response.headers["x-request-id"]);

        if (options.assert) {
          options.assert(response);
          return;
        }

        cy.wrap(response).then(() => {
          if (response.status === 200) {
            expect(response.body).to.have.property("converted_amount");
            expect(response.body).to.have.property("currency");
            expect(response.body.currency).to.equal(toCurrency);
            cy.task(
              "cli_log",
              `Converted ${amount} ${fromCurrency} → ${response.body.converted_amount} ${response.body.currency}`
            );
          } else if (response.status === 400 || response.status === 422) {
            expect(response.body).to.exist;
          } else {
            throw new Error(
              `Unexpected forex convert status: ${response.status} - ${JSON.stringify(response.body)}`
            );
          }
        });
      }
    );
  }
);

Cypress.Commands.add("getForexRatesWithoutAuth", (globalState) => {
  const baseUrl = globalState.get("baseUrl");

  cy.request({
    method: "GET",
    url: `${baseUrl}/forex/rates`,
    headers: {
      "Content-Type": "application/json",
    },
    failOnStatusCode: false,
  }).then((response) => {
    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(401);
    });
  });
});

// ============================================
// Extended Card Info Commands
// ============================================

Cypress.Commands.add("toggleExtendedCardInfoTest", (enabled, globalState) => {
  const baseUrl = globalState.get("baseUrl");
  const merchantId = globalState.get("merchantId");
  const profileId = globalState.get("profileId");

  cy.request({
    method: "POST",
    url: `${baseUrl}/account/${merchantId}/business_profile/${profileId}/toggle_extended_card_info`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      ...getManagementAuthHeaders(globalState),
    },
    body: { enabled },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(200);
      expect(response.body.enabled, "extended_card_info_enabled").to.equal(
        enabled
      );
      globalState.set("extendedCardInfoEnabled", enabled);
    });
  });
});

Cypress.Commands.add(
  "retrieveExtendedCardInfoTest",
  (expectedStatus, globalState) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const paymentId = globalState.get("paymentID");

    cy.request({
      method: "GET",
      url: `${baseUrl}/payments/${paymentId}/extended_card_info`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status, "status_code").to.equal(expectedStatus);
        if (response.status === 200) {
          expect(response.body, "response body").to.have.property("payload");
          expect(response.body.payload, "payload").to.be.a("string").and.to.not
            .be.empty;
        }
      });
    });
  }
);

Cypress.Commands.add("setExtendedCardInfoConfigTest", (globalState) => {
  const apiKey = globalState.get("apiKey");
  const baseUrl = globalState.get("baseUrl");
  const merchantId = globalState.get("merchantId");
  const profileId = globalState.get("profileId");

  // NOTE: This is a test RSA public key used for encrypting extended card info.
  // In production, the merchant would provide their own public key (typically via dashboard/API).
  // The corresponding private key is required to decrypt the encrypted card data.
  // For testing purposes, we use a generated key pair that the test runner has access to.
  const publicKey =
    "-----BEGIN PUBLIC KEY-----\n" +
    "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAwa6siKaSYqD1o4J3AbHq\n" +
    "Km8oVTvep7GoN/C45qY60C7DO72H1O7Ujt6ZsSiK83EyI0CaUg3ORPS3ayobFNmu\n" +
    "zR366ckK8GIf3BG7sVI6u/9751z4OvBHZMM9JFWa7Bx/RCPQ8aeM+iJoqf9auuQm\n" +
    "3NCTlfaZJif45pShswR+xuZTR/bqnsOSP/MFROI9ch0NE7KRogy0tvrZe21lP24i\n" +
    "Ro2LJJG+bYshxBddhxQf2ryJ85+/Trxdu16PunodGzCl6EMT3bvb4ZC41i15omqU\n" +
    "aXXV1Z1wYUhlsO0jyd1bVvjyuE/KE1TbBS0gfR/RkacODmmE2zEdZ0EyyiXwqkmc\n" +
    "oQIDAQAB\n" +
    "-----END PUBLIC KEY-----";

  cy.request({
    method: "POST",
    url: `${baseUrl}/account/${merchantId}/business_profile/${profileId}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": apiKey,
    },
    body: {
      extended_card_info_config: {
        public_key: publicKey,
        ttl_in_secs: 900,
      },
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      expect(response.status, "status_code").to.equal(200);
      expect(
        response.body.extended_card_info_config,
        "extended_card_info_config"
      ).to.not.be.null;
    });
  });
});

Cypress.Commands.add(
  "convertCurrencyMissingParam",
  (missingParam, amount, fromCurrency, toCurrency, globalState) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");

    const params = new URLSearchParams();
    if (missingParam !== "amount") params.set("amount", amount);
    if (missingParam !== "from_currency")
      params.set("from_currency", fromCurrency);
    if (missingParam !== "to_currency") params.set("to_currency", toCurrency);

    cy.request({
      method: "GET",
      url: `${baseUrl}/forex/convert_from_minor?${params.toString()}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);
      expect(response.status).to.be.oneOf([400, 422]);
    });
  }
);

// ============================================
// Payout Link Commands
// ============================================

/**
 * Creates a payout with payout_link enabled.
 * Separate from createConfirmPayoutTest because:
 * 1. It validates payout_link object in the response (link, payout_link_id)
 * 2. It sets profile_id instead of confirm/auto_fulfill flags
 * 3. It handles special customer_id null deletion for validation error tests
 */
Cypress.Commands.add(
  "createPayoutWithLinkTest",
  (createPayoutBody, data, globalState) => {
    const { Request: reqData = {}, Response: resData = {} } = data || {};

    const profileId =
      globalState.get("profileId") || globalState.get("defaultProfileId");

    const requestBody = {
      ...createPayoutBody,
      ...reqData,
      profile_id: profileId,
    };

    // Use the real customer ID from global state unless the test config
    // explicitly sets customer_id (e.g. null for validation error tests).
    if (!("customer_id" in reqData)) {
      requestBody.customer_id = globalState.get("customerId");
    }

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payouts/create`,
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
      body: requestBody,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.headers["content-type"]).to.include("application/json");

        if (response.status === 200) {
          expect(response.status).to.equal(200);
          expect(response.body).to.have.property("payout_id");
          expect(response.body).to.have.property("payout_link");
          expect(response.body.payout_link).to.have.property("link");
          expect(response.body.payout_link).to.have.property("payout_link_id");

          if (resData.body) {
            for (const key in resData.body) {
              if (key === "payout_link") {
                // payout_link is already validated above; skip deep-equal
                // because config uses regex patterns (e.g. ".*") which
                // deep.equal cannot match against dynamic IDs/URLs.
                continue;
              }
              expect(response.body[key]).to.deep.equal(resData.body[key]);
            }
          }

          globalState.set("payoutID", response.body.payout_id);
          globalState.set(
            "payoutLinkId",
            response.body.payout_link.payout_link_id
          );
          globalState.set("payoutLinkUrl", response.body.payout_link.link);
          globalState.set("payoutAmount", requestBody.amount);

          cy.task(
            "cli_log",
            `Payout Link created: ${response.body.payout_link.payout_link_id}`
          );
        } else {
          defaultErrorHandler(response, resData);
        }
      });
    });
  }
);

Cypress.Commands.add("initiatePayoutLinkTest", (data, globalState) => {
  const payoutLinkUrl = globalState.get("payoutLinkUrl");

  if (!payoutLinkUrl) {
    cy.task("cli_log", "Skipping: No payout link URL available");
    return;
  }

  const redirectionUrl = new URL(payoutLinkUrl);
  handleRedirection("payout_link_init", { redirectionUrl }, null, null, {});
});

Cypress.Commands.add(
  "handlePayoutLinkBankRedirection",
  (globalState, bankData, expectedOutcome = "success") => {
    const payoutLinkUrl = globalState.get("payoutLinkUrl");

    if (!payoutLinkUrl) {
      cy.task("cli_log", "Skipping: No payout link URL available");
      return;
    }

    const connectorId = globalState.get("connectorId") || "stripe";
    const redirectionUrl = new URL(payoutLinkUrl);
    const expectedUrl = new URL("https://example.com/return");

    handleRedirection(
      "payout_link",
      { redirectionUrl, expectedUrl },
      connectorId,
      null,
      { bankData, expectedOutcome, payoutLinkType: "bank" }
    );
  }
);

/**
 * Resets the business profile's payout_link_config to null.
 * Used in before/after hooks to ensure a clean state between test contexts.
 *
 * @param {Object} globalState - The global state object
 */
Cypress.Commands.add("resetBusinessProfilePayoutLinkConfig", (globalState) => {
  const profileId =
    globalState.get("profileId") || globalState.get("defaultProfileId");
  cy.request({
    method: "POST",
    url: `${globalState.get("baseUrl")}/account/${globalState.get("merchantId")}/business_profile/${profileId}`,
    headers: {
      Accept: "application/json",
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    body: {
      payout_link_config: null,
    },
    failOnStatusCode: false,
  }).then((response) => {
    expect(response.status).to.equal(200);
  });
});

/**
 * Lists payouts and validates the response structure.
 *
 * @param {Object} globalState - The global state object
 */
Cypress.Commands.add("listPayoutsTest", (globalState) => {
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/payouts/list?limit=10`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);
    expect(response.status).to.equal(200);
    expect(response.body).to.have.property("data");
    expect(response.body.data).to.be.an("array");
  });
});

/**
 * Retrieves a non-existent payout and verifies a 404 response.
 *
 * @param {Object} globalState - The global state object
 */
Cypress.Commands.add("retrieveNonExistentPayoutTest", (globalState) => {
  cy.request({
    method: "GET",
    url: `${globalState.get("baseUrl")}/payouts/non_existent_payout_12345`,
    headers: {
      "Content-Type": "application/json",
      "api-key": globalState.get("apiKey"),
    },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);
    expect(response.status).to.equal(404);
  });
});

/**
 * Creates an acquirer configuration for a business profile.
 *
 * POST /profile_acquirer
 *
 * @param {Object} requestBody  - Acquirer config fields (profile_id is set from globalState on success)
 * @param {Object} globalState  - Global state instance
 * @param {number} expectedStatus - Expected HTTP status (default 200)
 * @param {string} profilePrefix - globalState key prefix for profileId (default "profile")
 * @param {string} stateKey - globalState key for storing profile_acquirer_id (default "profileAcquirerId")
 */
Cypress.Commands.add(
  "createAcquirerConfigTest",
  (
    requestBody,
    globalState,
    expectedStatus = 200,
    profilePrefix = "profile",
    stateKey = "profileAcquirerId"
  ) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");

    if (expectedStatus === 200 && !requestBody.profile_id) {
      requestBody.profile_id = globalState.get(`${profilePrefix}Id`);
    }

    cy.request({
      method: "POST",
      url: `${baseUrl}/profile_acquirer`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body: requestBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);

        if (expectedStatus === 200) {
          globalState.set(stateKey, response.body.profile_acquirer_id);
          expect(response.body).to.have.property("profile_acquirer_id");
          expect(response.body.profile_id).to.equal(
            globalState.get(`${profilePrefix}Id`)
          );
          expect(response.body.network).to.equal(requestBody.network);
          expect(response.body.acquirer_assigned_merchant_id).to.equal(
            requestBody.acquirer_assigned_merchant_id
          );
          expect(response.body.merchant_name).to.equal(
            requestBody.merchant_name
          );
          expect(response.body.acquirer_bin).to.equal(requestBody.acquirer_bin);
          if (requestBody.acquirer_ica !== undefined) {
            expect(response.body.acquirer_ica).to.equal(
              requestBody.acquirer_ica
            );
          }
          if (requestBody.acquirer_fraud_rate !== undefined) {
            expect(response.body.acquirer_fraud_rate).to.equal(
              requestBody.acquirer_fraud_rate
            );
          }
          expect(response.body.acquirer_country_code).to.be.oneOf([
            requestBody.acquirer_country_code,
            "840",
          ]);
          if (requestBody.is_default !== undefined) {
            expect(response.body.is_default).to.equal(requestBody.is_default);
          }
        } else {
          expect(response.body.error).to.exist;
          if (expectedStatus === 404) {
            expect(response.body.error.code).to.equal("HE_02");
          } else if (expectedStatus === 422) {
            expect(response.body.error.code).to.equal("IR_06");
          }
        }
      });
    });
  }
);

/**
 * Updates an existing acquirer configuration.
 *
 * POST /profile_acquirer/{profile_id}/{profile_acquirer_id}
 *
 * @param {Object} requestBody  - Fields to update (must include `network` unless only changing is_default)
 * @param {Object} globalState  - Global state instance
 * @param {number} expectedStatus - Expected HTTP status (default 200)
 * @param {string} profilePrefix - globalState key prefix for profileId (default "profile")
 * @param {string|null} profileAcquirerIdOverride - Override for profileAcquirerId (for error cases)
 */
Cypress.Commands.add(
  "updateAcquirerConfigTest",
  (
    requestBody,
    globalState,
    expectedStatus = 200,
    profilePrefix = "profile",
    profileAcquirerIdOverride = null
  ) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const profileId = globalState.get(`${profilePrefix}Id`);
    const profileAcquirerId =
      profileAcquirerIdOverride || globalState.get("profileAcquirerId");

    cy.request({
      method: "POST",
      url: `${baseUrl}/profile_acquirer/${profileId}/${profileAcquirerId}`,
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
        "api-key": apiKey,
      },
      body: requestBody,
      failOnStatusCode: false,
    }).then((response) => {
      logRequestId(response.headers["x-request-id"]);

      cy.wrap(response).then(() => {
        expect(response.status).to.equal(expectedStatus);

        if (expectedStatus === 200) {
          expect(response.body.profile_acquirer_id).to.equal(profileAcquirerId);
          expect(response.body.profile_id).to.equal(profileId);
          expect(response.body.network).to.equal(requestBody.network);
          expect(response.body.acquirer_assigned_merchant_id).to.equal(
            requestBody.acquirer_assigned_merchant_id
          );
          expect(response.body.merchant_name).to.equal(
            requestBody.merchant_name
          );
          expect(response.body.acquirer_bin).to.equal(requestBody.acquirer_bin);
          if (requestBody.acquirer_ica !== undefined) {
            expect(response.body.acquirer_ica).to.equal(
              requestBody.acquirer_ica
            );
          }
          if (requestBody.acquirer_fraud_rate !== undefined) {
            expect(response.body.acquirer_fraud_rate).to.equal(
              requestBody.acquirer_fraud_rate
            );
          }
          expect(response.body.acquirer_country_code).to.be.oneOf([
            requestBody.acquirer_country_code,
            "840",
          ]);
          if (requestBody.is_default !== undefined) {
            expect(response.body.is_default).to.equal(requestBody.is_default);
          }
        } else {
          expect(response.body.error).to.exist;
          if (expectedStatus === 404) {
            expect(response.body.error.code).to.equal("HE_02");
          } else if (expectedStatus === 422) {
            expect(response.body.error.code).to.equal("IR_06");
          }
        }
      });
    });
  }
);

Cypress.Commands.add(
  "verifyBusinessProfileAcquirerConfigTest",
  (globalState, profilePrefix = "profile", verificationType = null) => {
    const apiKey = globalState.get("apiKey");
    const baseUrl = globalState.get("baseUrl");
    const merchantId = globalState.get("merchantId");
    const profileId = globalState.get(`${profilePrefix}Id`);

    return cy
      .request({
        method: "GET",
        url: `${baseUrl}/account/${merchantId}/business_profile/${profileId}`,
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
          "api-key": apiKey,
        },
        failOnStatusCode: false,
      })
      .then((response) => {
        logRequestId(response.headers["x-request-id"]);
        expect(response.status).to.equal(200);

        if (verificationType === "verifyMultipleAcquirerConfigs") {
          expect(response.body.acquirer_configs).to.be.an("array");
          expect(response.body.acquirer_configs.length).to.be.at.least(2);
          expect(response.body.acquirer_config_bucket).to.not.be.null;
          expect(response.body.acquirer_config_bucket.configs).to.have.property(
            globalState.get("visaAcquirerId")
          );
          expect(response.body.acquirer_config_bucket.configs).to.have.property(
            globalState.get("mastercardAcquirerId")
          );

          const networks = response.body.acquirer_configs.map(
            (config) => config.network
          );
          expect(networks).to.include("Visa");
          expect(networks).to.include("Mastercard");
          return;
        }

        expect(response.body.acquirer_configs).to.be.an("array");
        expect(response.body.acquirer_configs.length).to.be.greaterThan(0);
        expect(response.body.acquirer_config_bucket).to.not.be.null;
        expect(response.body.acquirer_config_bucket).to.have.property(
          "default_acquirer_config"
        );
        expect(response.body.acquirer_config_bucket).to.have.property(
          "configs"
        );
        expect(
          response.body.acquirer_config_bucket.default_acquirer_config
        ).to.equal(globalState.get("profileAcquirerId"));

        const configs =
          response.body.acquirer_config_bucket.configs[
            globalState.get("profileAcquirerId")
          ];
        expect(configs).to.be.an("array");
        expect(configs[0].network).to.equal("Visa");
        expect(configs[0].acquirer_bin).to.equal(
          globalState.get("visaAcquirerBin")
        );
        expect(configs[0].acquirer_country_code).to.be.oneOf(["US", "840"]);
      });
  }
);

// ============================================
// Superposition Config Commands
// ============================================

// Payout flows require explicit enablement even when the demo Superposition
// service has no authentication configured. Keep this context separate from
// profile-scoped feature overrides that individual specs create and remove.
Cypress.Commands.add(
  "enablePayouts",
  (globalState, merchantId = globalState.get("merchantId")) => {
    const superpositionBaseUrl = globalState.get("superpositionBaseUrl");
    const superpositionSecret = globalState.get("superpositionSecret");
    const superpositionAuthToken = globalState.get("superpositionAuthToken");

    if (!superpositionBaseUrl) {
      throw new Error(
        "Payout tests require Superposition enablement. Set SUPERPOSITION_BASE_URL (or CYPRESS_SUPERPOSITION_BASE_URL), SUPERPOSITION_ORG_ID and SUPERPOSITION_WORKSPACE_ID for the router's Superposition workspace."
      );
    }
    if (!merchantId) {
      throw new Error("Create the test merchant before enabling payouts.");
    }

    return cy
      .request({
        method: "PUT",
        url: `${superpositionBaseUrl}/context`,
        headers: {
          "User-Agent": "Mozilla/5.0",
          "x-org-id": globalState.get("superpositionOrgId") || "hyperswitch",
          "x-workspace":
            globalState.get("superpositionWorkspaceId") || "hyperswitch",
          "Content-Type": "application/json",
          ...(superpositionSecret
            ? { "X-Superposition-Secret": superpositionSecret }
            : {}),
          ...(superpositionAuthToken
            ? { Authorization: `Bearer ${superpositionAuthToken}` }
            : {}),
        },
        body: {
          override: { "payouts.should_allow_payouts": true },
          context: { processor_merchant_id: merchantId },
          description: "Enable payouts for the Cypress test merchant",
          change_reason: "Payout test setup",
        },
        failOnStatusCode: false,
      })
      .then((response) => {
        expect(response.status, "payout allowlist setup status").to.equal(200);
        // CI uses development.toml's five-minute polling interval. Allow a
        // complete poll and a buffer without changing the router configuration.
        // eslint-disable-next-line cypress/no-unnecessary-waiting
        cy.wait(310000);
      });
  }
);

// Base command: PUT a superposition context carrying one or more overrides.
// `overrides` is a plain object of config key to value; a single PUT is used so
// that configs sharing a context land on one context rather than replacing each
// other, and cost one polling interval instead of several.
// `context` is a plain object whose keys match the superposition dimension names
// required by the target config (see dimension_config.rs for each config's dimensions).
Cypress.Commands.add(
  "createSuperpositionOverrides",
  (globalState, overrides, context) => {
    const superpositionBaseUrl = globalState.get("superpositionBaseUrl");
    const superpositionSecret = globalState.get("superpositionSecret");
    const superpositionAuthToken = globalState.get("superpositionAuthToken");
    const orgId = globalState.get("superpositionOrgId") || "hyperswitch";
    const workspaceId =
      globalState.get("superpositionWorkspaceId") || "hyperswitch";

    if (
      !superpositionBaseUrl ||
      !superpositionSecret ||
      !superpositionAuthToken
    ) {
      cy.task(
        "cli_log",
        "Superposition credentials not set (SUPERPOSITION_BASE_URL, SUPERPOSITION_SECRET, SUPERPOSITION_AUTH_TOKEN) — skipping config set"
      );
      return;
    }

    // The workspace allows one write at a time and answers 409 while another
    // write holds the lock (it is released within a minute), so retry on 409.
    // A 502/503/504 ("no healthy upstream") is a gateway blip, retried too.
    const maxAttempts = 8;
    const putContext = (attempt) =>
      cy
        .request({
          method: "PUT",
          url: `${superpositionBaseUrl}/context`,
          headers: {
            "User-Agent": "Mozilla/5.0",
            "x-org-id": orgId,
            "x-workspace": workspaceId,
            "X-Superposition-Secret": superpositionSecret,
            Authorization: `Bearer ${superpositionAuthToken}`,
            "Content-Type": "application/json",
          },
          body: {
            override: overrides,
            context,
            description: "test config",
            change_reason: "automated test",
          },
          failOnStatusCode: false,
        })
        .then((response) => {
          logRequestId(response.headers["x-request-id"]);

          if (
            [409, 502, 503, 504].includes(response.status) &&
            attempt < maxAttempts
          ) {
            cy.task(
              "cli_log",
              `Superposition write returned ${response.status} (attempt ${attempt}/${maxAttempts}); retrying in 10 s`
            );
            // eslint-disable-next-line cypress/no-unnecessary-waiting
            cy.wait(10000);
            putContext(attempt + 1);
            return;
          }

          cy.wrap(response).then(() => {
            expect(
              response.status,
              `superposition_config_status (body: ${JSON.stringify(response.body).slice(0, 300)}; overrides: ${Object.keys(overrides).join(",")}; context: ${JSON.stringify(context)})`
            ).to.equal(200);
            cy.task(
              "cli_log",
              `Superposition config set: ${JSON.stringify(overrides)}, context=${JSON.stringify(context)}`
            );
          });
        });
    putContext(1);
      cy.wrap(response).then(() => {
        expect(response.status, "superposition_config_status").to.equal(200);
        cy.task(
          "cli_log",
          `Superposition config set: ${JSON.stringify(overrides)}, context=${JSON.stringify(context)}`
        );
        // Label later tests with the payment method flow this selects
        if (Object.hasOwn(overrides || {}, PM_MODULAR_FLAG)) {
          const flow = flowOf(overrides[PM_MODULAR_FLAG]);
          cy.task("recordPmFlow", { context, flow }, { log: false }).then(() =>
            recordPmFlowLocally(context, flow)
          );
        }
      });
    });
    // Polling interval is 10 s in CI (ROUTER__SUPERPOSITION__POLLING_INTERVAL)
    // and 15 s elsewhere. Wait for two full CI poll cycles plus a buffer —
    // a single 15 s wait only has ~5 s of margin over one CI poll tick, which
    // isn't enough if the write lands just after a tick or there's network
    // jitter: the next test can then run against stale config (seen as
    // flaky failures in 54-IntegrationTypeValidation.cy.js in CI).
    cy.wait(21000);
  }
);

// The keys that identify the suite merchant, its api key, profiles and
// connector accounts in the global state.
const isSuiteMerchantKey = (key) =>
  [
    "merchantId",
    "organizationId",
    "profileId",
    "apiKey",
    "apiKeyId",
    "publishableKey",
    "merchantDetails",
    "connectorId",
    "originalConnectorId",
    "merchantConnectorId",
  ].includes(key) || /(McaId|ProfileId)$/.test(key);

// Remember the suite merchant (created by 01 to 03) so that a spec which
// creates a merchant of its own can put it back when it is done.
Cypress.Commands.add("rememberSuiteMerchant", (globalState) => {
  const suiteMerchant = {};
  Object.entries(globalState.data)
    .filter(([key]) => isSuiteMerchantKey(key))
    .forEach(([key, value]) => {
      suiteMerchant[key] = JSON.parse(JSON.stringify(value ?? null));
    });
  globalState.set("suiteMerchant", suiteMerchant);
});

// Put the suite merchant back into the global state. Returns false, and
// changes nothing, when 03 has not run in this process, so the caller can fall
// back to a snapshot.
Cypress.Commands.add("restoreSuiteMerchant", (globalState) => {
  const suiteMerchant = globalState.get("suiteMerchant");
  if (!suiteMerchant) {
    return cy.wrap(false, { log: false });
  }
  Object.entries(suiteMerchant).forEach(([key, value]) =>
    globalState.set(key, JSON.parse(JSON.stringify(value ?? null)))
  );
  cy.task("setGlobalState", globalState.data);
  return cy.wrap(true, { log: false });
});

// Base command: PUT a superposition context with a single override.
Cypress.Commands.add(
  "createSuperpositionConfig",
  (globalState, overrideKey, overrideValue, context) => {
    cy.createSuperpositionOverrides(
      globalState,
      { [overrideKey]: overrideValue },
      context
    );
  }
);

// Base command: DELETE a superposition context.
// `context` must match the dimension context used when the override was created.
Cypress.Commands.add("deleteSuperpositionContext", (globalState, context) => {
  const superpositionBaseUrl = globalState.get("superpositionBaseUrl");
  const superpositionSecret = globalState.get("superpositionSecret");
  const superpositionAuthToken = globalState.get("superpositionAuthToken");
  const orgId = globalState.get("superpositionOrgId") || "hyperswitch";
  const workspaceId =
    globalState.get("superpositionWorkspaceId") || "hyperswitch";

  if (
    !superpositionBaseUrl ||
    !superpositionSecret ||
    !superpositionAuthToken
  ) {
    cy.task(
      "cli_log",
      "Superposition credentials not set — skipping context delete"
    );
    return;
  }

  cy.request({
    method: "DELETE",
    url: `${superpositionBaseUrl}/context`,
    headers: {
      "User-Agent": "Mozilla/5.0",
      "x-org-id": orgId,
      "x-workspace": workspaceId,
      "X-Superposition-Secret": superpositionSecret,
      Authorization: `Bearer ${superpositionAuthToken}`,
      "Content-Type": "application/json",
    },
    body: { context },
    failOnStatusCode: false,
  }).then((response) => {
    logRequestId(response.headers["x-request-id"]);

    cy.wrap(response).then(() => {
      if (response.status === 200) {
        cy.task(
          "cli_log",
          `Superposition context deleted: ${JSON.stringify(context)}`
        );
        // A PM flow set in this context went with it
        cy.task("clearPmFlow", context, { log: false }).then(() =>
          clearPmFlowLocally(context)
        );
      } else {
        cy.task(
          "cli_log",
          `Superposition context delete returned ${response.status} (may not exist)`
        );
      }
    });
  });
  // Polling interval is 10 s in CI and 15 s in all other envs
  cy.wait(15000);
});

// Set an arbitrary superposition config.
// `context` should match the dimensions required by the target config (see dimension_config.rs).
// Example for requires_cvv (DimensionsWithProcessorAndProviderMerchantId):
//   { provider_merchant_id: merchantId, processor_merchant_id: merchantId }
Cypress.Commands.add(
  "setSuperpositionConfig",
  (globalState, overrideKey, overrideValue, context) => {
    cy.createSuperpositionConfig(
      globalState,
      overrideKey,
      overrideValue,
      context
    );
  }
);

// Set several superposition configs that share one context, in a single PUT.
// `overrides` is a plain object of config key to value.
Cypress.Commands.add(
  "setSuperpositionConfigs",
  (globalState, overrides, context) => {
    cy.createSuperpositionOverrides(globalState, overrides, context);
  }
);

// Wait for a superposition config change to propagate to the router.
// Polls payment creation with throwaway customer_ids until the response status
// matches `expectedStatus` (e.g. 404 while block_implicit_customer_creation is
// propagating, 200 after it is reset). `label` prefixes the throwaway customer ids.
Cypress.Commands.add(
  "waitForConfigPropagation",
  (globalState, expectedStatus, label) => {
    const maxAttempts = 60;
    const intervalMs = 5000;
    const poll = (attempt) => {
      if (attempt >= maxAttempts) {
        throw new Error(
          `Superposition config did not propagate within ${(maxAttempts * intervalMs) / 1000}s`
        );
      }
      const suffix = `_${Date.now()}_${attempt}`;
      const idPrefix = `config_poll_${label}`
        .replace(/[^a-zA-Z0-9_-]/g, "_")
        .slice(0, 64 - suffix.length);
      cy.request({
        method: "POST",
        url: `${globalState.get("baseUrl")}/payments`,
        headers: {
          "api-key": globalState.get("apiKey"),
          "Content-Type": "application/json",
        },
        body: {
          currency: "USD",
          amount: 100,
          customer_id: `${idPrefix}${suffix}`,
          authentication_type: "no_three_ds",
          capture_method: "automatic",
          profile_id: globalState.get("profileId"),
        },
        failOnStatusCode: false,
      }).then((response) => {
        if (response.status === expectedStatus) {
          cy.task(
            "cli_log",
            `Config propagated after ${attempt + 1} poll attempt(s)`
          );
        } else {
          cy.task(
            "cli_log",
            `Poll attempt ${attempt + 1}: got ${response.status}, waiting ${intervalMs / 1000}s...`
          );
          // eslint-disable-next-line cypress/no-unnecessary-waiting
          cy.wait(intervalMs).then(() => poll(attempt + 1));
        }
      });
    };
    poll(0);
  }
);

// Delete a superposition config context.
// `context` must match the dimensions used when the override was created.
Cypress.Commands.add("deleteSuperpositionConfig", (globalState, context) => {
  cy.deleteSuperpositionContext(globalState, context);
});

// Set enable_extended_card_bin for a profile.
// Uses DimensionsWithProcessorAndProviderMerchantIdAndProfileId (see dimension_config.rs).
Cypress.Commands.add(
  "setExtendedCardBinConfig",
  (globalState, value, profileId) => {
    const context = {
      provider_merchant_id: globalState.get("merchantId"),
      processor_merchant_id: globalState.get("merchantId"),
      profile_id: profileId || globalState.get("profileId"),
    };
    cy.createSuperpositionConfig(
      globalState,
      "enable_extended_card_bin",
      value,
      context
    );
  }
);

// Delete the enable_extended_card_bin superposition context for a profile.
Cypress.Commands.add(
  "deleteExtendedCardBinConfig",
  (globalState, profileId) => {
    const context = {
      provider_merchant_id: globalState.get("merchantId"),
      processor_merchant_id: globalState.get("merchantId"),
      profile_id: profileId || globalState.get("profileId"),
    };
    cy.deleteSuperpositionContext(globalState, context);
  }
);

Cypress.Commands.add("resetRedirectReadCount", (testIdHash) => {
  resetMitmRedirectSeq(testIdHash);
});

// CI's egress IP can trip the edge's rate limit under concurrent connector
// runs; that 429 comes back from the edge, not the router, so retrying is
// the correct fix rather than asking infra to exempt the IP from the limit.
// Lives here so it's reusable, but only `enableRateLimitRetry()` actually
// registers it -- callers opt in explicitly instead of it applying globally.
const RATE_LIMIT_STATUS_CODE = 429;
const RATE_LIMIT_MAX_RETRIES = 3;
const RATE_LIMIT_BASE_DELAY_MS = 1000;

function requestWithRateLimitRetry(originalFn, opts, attempt = 0) {
  const shouldFailOnStatusCode = opts.failOnStatusCode !== false;

  return originalFn({ ...opts, failOnStatusCode: false }).then((response) => {
    if (
      response.status === RATE_LIMIT_STATUS_CODE &&
      attempt < RATE_LIMIT_MAX_RETRIES
    ) {
      const delayMs = RATE_LIMIT_BASE_DELAY_MS * 2 ** attempt;
      // eslint-disable-next-line no-console
      console.log(
        `[429-retry] attempt ${attempt + 1}/${RATE_LIMIT_MAX_RETRIES} after ${delayMs}ms for ${opts.method || "GET"} ${opts.url}`
      );
      // A queued cy command (cy.wait()) can't be invoked inside a .then()
      // chained off cy.request() -- Cypress.Promise.delay is a real promise,
      // not a queued command, so it doesn't hit that restriction.
      return Cypress.Promise.delay(delayMs).then(() =>
        requestWithRateLimitRetry(originalFn, opts, attempt + 1)
      );
    }

    // Not a 429 (or retries exhausted): replicate cy.request's own
    // failOnStatusCode behavior from the response we already have, instead
    // of re-issuing the request -- a second real call here would double
    // traffic (and any side effects) for every expected-failure assertion
    // that doesn't pass failOnStatusCode: false itself.
    if (shouldFailOnStatusCode && response.status >= 400) {
      throw new Error(
        `cy.request() failed on: ${opts.url}\n\nThe response we received from your web server had status code ${response.status}, which indicates that the request failed.\n\nIf you expect this status code, you should add 'failOnStatusCode: false' to this request.`
      );
    }

    return response;
  });
}

// Call once, at the top of a spec file, to retry 429s for every cy.request()
// in that spec. Scoped to just CoreFlows for now -- move to support/e2e.js
// once proven there.
export function enableRateLimitRetry() {
  Cypress.Commands.overwrite("request", (originalFn, opts) =>
    requestWithRateLimitRetry(originalFn, opts)
  );
}
