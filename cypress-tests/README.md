# Hyperswitch Cypress Testing Framework <!-- omit in toc -->

## Overview

This is a comprehensive testing framework built with [Cypress](https://cypress.io) to automate testing for [Hyperswitch](https://github.com/juspay/hyperswitch/). The framework supports API testing with features like multiple credential management, configuration management, global state handling, and extensive utility functions. The framework provides extensive support for API testing with advanced features including:

- [Multiple credential management](#multiple-credential-support)
- [Dynamic configuration management](#dynamic-configuration-management)
- Global state handling
- Extensive utility functions
- Parallel test execution
- Connector-specific implementations

## Table of Contents

- [Overview](#overview)
- [Table of Contents](#table-of-contents)
- [Quick Start](#quick-start)
- [Getting Started](#getting-started)
  - [Prerequisites](#prerequisites)
  - [Installation](#installation)
  - [Running Tests](#running-tests)
    - [Development Mode (Interactive)](#development-mode-interactive)
    - [CI Mode (Headless)](#ci-mode-headless)
    - [Execute tests against multiple connectors or in parallel](#execute-tests-against-multiple-connectors-or-in-parallel)
    - [Payment-method based spec selection](#payment-method-based-spec-selection)
- [Test reports](#test-reports)
- [Folder structure](#folder-structure)
- [Adding tests](#adding-tests)
  - [Addition of test for a new connector](#addition-of-test-for-a-new-connector)
  - [Developing Core Features or adding new tests](#developing-core-features-or-adding-new-tests)
    - [1. Create or update test file](#1-create-or-update-test-file)
    - [2. Add New Commands](#2-add-new-commands)
  - [Managing global state](#managing-global-state)
- [Debugging](#debugging)
  - [1. Interactive Mode](#1-interactive-mode)
  - [2. Logging](#2-logging)
  - [3. Screenshots](#3-screenshots)
  - [4. State Debugging](#4-state-debugging)
  - [5. Hooks](#5-hooks)
  - [6. Tasks](#6-tasks)
- [Linting](#linting)
- [Best Practices](#best-practices)
- [Additional Resources](#additional-resources)
- [Contributing](#contributing)
- [Appendix](#appendix)
  - [Example creds.json](#example-credsjson)
  - [Multiple credential support](#multiple-credential-support)
  - [Dynamic configuration management](#dynamic-configuration-management)

## Quick Start

For experienced users who want to get started quickly:

```shell
git clone https://github.com/juspay/hyperswitch.git
cd hyperswitch/cypress-tests
npm ci
# connector_id must be replaced with the connector name that is being tested (e.g. stripe, paypal, etc.)
CYPRESS_CONNECTOR="connector_id" npm run cypress:ci
```

## Getting Started

### Prerequisites

- Node.js 24.x or newer (matching the CI runtime)
- npm or yarn
- [Hyperswitch development environment](https://github.com/juspay/hyperswitch/blob/main/docs/try_local_system.md)

> [!NOTE]
> To learn about the hardware requirements and software dependencies for running Cypress, refer to the [official documentation](https://docs.cypress.io/app/get-started/install-cypress).

### Installation

1. Clone the repository and switch to the project directory:

   ```shell
   git clone https://github.com/juspay/hyperswitch.git
   cd hyperswitch/cypress-tests
   ```

2. Install Cypress and its dependencies to `cypress-tests` directory by running the following command:

   ```shell
   npm ci
   ```

   Once installed, verify the installation by running:

   ```shell
    npx cypress --version
   ```

   To learn about the supported commands, execute:

   ```shell
   npm run
   ```

3. Set up the cards database:

   ```shell
   psql --host=localhost --port=5432 --username=db_user --dbname=hyperswitch_db --command "\copy cards_info FROM '.github/data/cards_info.csv' DELIMITER ',' CSV HEADER;"
   ```

4. Set environment variables for cypress

   ```shell
   export CYPRESS_CONNECTOR="connector_id"
   export CYPRESS_BASEURL="base_url"
   export DEBUG=cypress:cli
   export CYPRESS_ADMINAPIKEY="admin_api_key"
   export CYPRESS_CONNECTOR_AUTH_FILE_PATH="path/to/creds.json"
   ```

   Individual suites need additional variables on top of the above:

   ```shell
   # Modular Payment Method Service, which is deployed separately from the
   # router. Required by `npm run cypress:modular-pm-service`, and by the
   # modular customer / saved card steps in
   # `Payment/54-ConnectorAgnosticMandates`.
   export PM_SERVICE_URL="pm_service_url"

   # Optional. The tests create merchants with a built-in payment response hash
   # key (at least 32 characters) because API responses expose only its first
   # four characters. Set this to use a different key.
   export CYPRESS_PAYMENT_RESPONSE_HASH_KEY="merchant_payment_response_hash_key_of_32_chars_or_more"
   ```

> [!IMPORTANT]
> `PM_SERVICE_URL` is passed **without** the `CYPRESS_` prefix — it is forwarded onto `Cypress.env()` by the `env` block in [`cypress.config.js`](cypress.config.js). Every other variable above relies on Cypress auto-mapping instead, where `CYPRESS_NAME` becomes `Cypress.env("NAME")` with the remainder of the name used verbatim, underscores included. So `CYPRESS_PMSERVICEURL` is **not** read as `PM_SERVICE_URL`. The names the tests consume are listed in [`cypress/utils/State.js`](cypress/utils/State.js).

> [!NOTE]
> When `PM_SERVICE_URL` is unset, `54-ConnectorAgnosticMandates` logs a message and falls back to the v1 customer, payment method list, and save card confirm calls, so the payments suite still runs.

#### Running the payments suite against the Modular Payment Method Service

The payments suite uses the legacy payment method flow by default. To run the **same specs** against the Modular Payment Method Service, set:

```shell
export PM_FLOW="modular"          # legacy (default) | modular
export PM_CARD_MODE="raw_card"    # required with PM_FLOW=modular
export PM_SERVICE_URL="pm_service_url"
export SUPERPOSITION_BASE_URL="..."
export SUPERPOSITION_SECRET="..."
export SUPERPOSITION_AUTH_TOKEN="..."

npm run cypress:payments
```

In modular mode:

- **Cards only** — `npm run cypress:payments` runs the prerequisite specs (`01`–`03`) plus the specs tagged `card` in [`specSelection/config.js`](cypress/utils/specSelection/config.js). Untagged specs are skipped and listed at startup. Add more payment methods to `MODULAR_PM_FLOW_PAYMENT_METHODS` in [`specSelection/index.js`](cypress/utils/specSelection/index.js) as the modular service gains support.
- **Prerequisites** — every merchant the suite creates gets these superposition configs: `system.should_call_pm_modular_service` on its organization and `payments.should_return_raw_payment_method_details` on the merchant (each write waits for superposition to propagate).
- **Routing** — the router rejects the legacy customer and payment method endpoints once the modular service is on, so these commands are served by the modular service at `PM_SERVICE_URL` instead: `createCustomerCallTest`, `customerRetrieveCall`, `customerUpdateCall`, `customerDeleteCall`, `createPaymentMethodTest`, `deletePaymentMethodTest`, `setDefaultPaymentMethodTest` and `listCustomerPMCallTest`. Payments still go to the router. No spec changes are involved.

The modular-only coverage lives in two places under `cypress/e2e/spec/Payment`: the `*-ModularPm*` specs (`npm run cypress:modular-pm-service`), and `describe("Modular Payment Method Service - ...")` blocks added to the legacy specs they relate to (06, 13, 15, 16, 21, 23, 42-RequiresCVV, 48-MITWithLimitedCardData, 52-UseBillingAsPaymentMethodBilling). Both only run when `PM_FLOW=modular` and `PM_CARD_MODE=raw_card` are set and skip themselves otherwise, so a legacy run (or a run with only `PM_SERVICE_URL` set) leaves them out. The blocks inside legacy specs put the shared global state back when they finish, so the specs after them are unaffected; `npm run cypress:modular-pm-service` runs the prerequisite specs (`01`–`03`) and the standalone `*-ModularPm*` specs only, not the blocks inside legacy specs. The standalone specs reuse the merchant, API key, connector and customer that `01`–`03` create.

`PM_FLOW` and `PM_CARD_MODE` are case-insensitive and can be exported with or without the `CYPRESS_` prefix. If `PM_FLOW=modular` is set without `PM_CARD_MODE=raw_card` or any of the variables above, Cypress fails at startup rather than silently running the legacy flow.

> [!TIP]
> It is recommended to install [direnv](https://github.com/direnv/direnv) and use a `.envrc` file to store these environment variables with `cypress-tests` directory. This will make it easier to manage environment variables while working with Cypress tests.

> [!NOTE]
> To learn about how `creds` file should be structured, refer to the [example.creds.json](#example-credsjson) section below.

### Running Tests

Execution of Cypress tests can be done in two modes: Development mode (Interactive) and CI mode (Headless). The tests can be executed against a single connector or multiple connectors in parallel. Time taken to execute the tests will vary based on the number of connectors and the number of tests. For a single connector, the tests will take approximately 07-12 minutes to execute (this also depends on the hardware configurations).

The connector webhook token spec (`56-ConnectorWebhookToken.cy.js`) requires the tenant's `connector_webhook_token` config to be in `enforced` mode (it asserts that token-less webhook URLs are rejected). CI applies every `.sql` file under [`.github/data/seeds/`](../.github/data/seeds) to the test database, which includes `connector_webhook_token_config.sql`; for a local run, apply those same files to the router's database before starting it.

For Development mode, the tests will run in the Cypress UI where execution of tests can be seen in real-time and provides a larger area for debugging based on the need. In CI mode (Headless), tests run in the terminal without UI interaction and generate reports automatically.

#### Development Mode (Interactive)

```shell
npm run cypress
```

#### CI Mode (Headless)

```shell
# All tests
npm run cypress:ci

# Specific test suites
npm run cypress:misc                # Miscellaneous tests (e.g. health check, memory cache etc.)
npm run cypress:payment-method-list # Payment method list tests
npm run cypress:payments            # Payment tests
npm run cypress:payouts             # Payout tests
npm run cypress:routing             # Routing tests
```

#### Execute tests against multiple connectors or in parallel

1. Set additional environment variables:

   ```shell
   export PAYMENTS_CONNECTORS="payment_connector_1 payment_connector_2 payment_connector_3 payment_connector_4"
   export PAYOUTS_CONNECTORS="payout_connector_1 payout_connector_2 payout_connector_3"
   export PAYMENT_METHOD_LIST=""
   export ROUTING=""
   ```

2. In terminal, execute:

   ```shell
   source .env
   ../scripts/execute_cypress.sh
   ```

   Optionally, `--parallel <jobs (integer)>` can be passed to run cypress tests in parallel. By default, when `parallel` command is passed, it will be run in batches of `5`.

#### Payment-method based spec selection

`npm run cypress:payments` runs every payment spec by default. Connectors listed
in `CONNECTOR_PAYMENT_METHODS` (`cypress/utils/specSelection/config.js`) instead
run the mandatory setup specs (`01-AccountCreate`, `02-CustomerCreate`,
`03-ConnectorCreate`) plus only the specs matching their payment methods:

```js
loonio: ["bank_redirect"],   // 4 specs instead of 89
cryptopay: ["crypto"],
```

The table is opt-in — **listing a connector only affects that connector**, every
other connector keeps running the full suite. It currently covers the connectors
that do not support cards, where the saving is largest.

Valid payment methods are in `PAYMENT_METHODS` in the same file.

To see what would run without executing anything:

```shell
CYPRESS_CONNECTOR=loonio npm run cypress:specs -- payments --print-specs
```

Implementation lives in `cypress/utils/specSelection/`:

| File        | Responsibility                                      |
| ----------- | --------------------------------------------------- |
| `config.js` | Connector → payment methods, spec → payment methods |
| `index.js`  | `resolveSpecs({ service, connectorId })`            |

When adding a payment spec, tag it in `config.js`. Untagged specs run for every
connector, so forgetting to tag one costs time but never coverage.

## Test reports

The test reports are generated in the `cypress/reports` directory. The reports are generated in the `mochawesome` format and can be viewed in the browser.
These reports does include:

- screenshots of the failed tests
- HTML and JSON reports

### Test Explorer (run history)

The dashboard's **Test Explorer** tab lists every test with its last result, last run, last pass, recent history and, for failures, the error and `x-request-id`. It filters by connector, suite, flow, config (PM flow) and last-run window, and the filters are kept in the URL so a view can be shared.

History comes from `test-index.json`, a compact per-test index that each run is folded into. Without it the tab still works, showing the latest report only.

```shell
npm run report:generate   # writes cypress/reports/dashboard-data.json
npm run report:index      # folds it into cypress/reports/test-index.json
```

**Config (PM flow).** Each test is labelled with the payment method flow it ran under, `modular` or `legacy`.

- The real switch is the superposition flag `system.should_call_pm_modular_service`. When a spec sets it through `cy.setSuperpositionConfigs`, tests from that point on carry the flow it selects.
- The flag is org-scoped and its context stays after the spec ends, so the label is looked up per test against the org and merchant the test runs on. A later spec that reuses that org carries the flow; a spec that creates a merchant gets a new org with the flag at its default, and from then on uses `PM_FLOW`. Deleting the context through `cy.deleteSuperpositionContext` clears it.
- Tests that run before any spec sets the flag use the run's `PM_FLOW` (or `CYPRESS_PM_FLOW`), read when the report is generated. It defaults to `legacy`. Set it only when the deployment itself defaults to the modular service.
- `ModularPmService` specs are always `modular`, setup tests included.

**Deployed tag.** At the start of a run, `cypress.config.js` reads the router's `x-hyperswitch-version` header from `${CYPRESS_BASEURL}/health`. It writes the tag to `cypress/reports/run-meta.<connector>.json`.

- The router sends that header only when built with the `vergen` feature (`crates/router/src/middleware.rs`). Without it the tag is unknown unless CI sets `DEPLOYED_TAG`, which takes precedence.
- The report only reads `run-meta` files for the connectors it contains.

**Index limits.**

- Each test keeps its last `HISTORY_LENGTH` (10) results.
- Only the last failure's message (first 300 characters) and `x-request-id`s are kept per test.
- The last 50 runs are listed.
- A test that hasn't appeared in any report for 60 days is dropped, so a connector paused for longer than that starts its history again.
- A report older than every run still in the index is skipped, so an old report can't be indexed twice.
- `npm run test:scripts` runs the tests for `scripts/update-test-index.js`.

In CI, keep one index per environment, next to that environment's `report_latest.json` (`reports/` for integ, `reports-sandbox/` for sandbox):

1. Download the previous `test-index.json` from that folder, if there is one.
2. Run `node scripts/update-test-index.js --report cypress/reports/dashboard-data.json --index cypress/reports/test-index.json`.
3. Upload `test-index.json` back to the same folder.

Re-running step 2 with the same report changes nothing. Two runs for the same environment updating the index at the same moment can lose one run's update, so the step should not run concurrently per environment.

## Folder structure

The folder structure of this directory is as follows:

```txt
.
├── .prettierrc                             # prettier configs
├── README.md                               # this file
├── cypress
│   ├── e2e
│   │   ├── configs                         # Directory for utility functions related to connectors.
│   │   │   ├── PaymentMethodList
│   │   │   │   ├── connector_<1>.js
│   │   │   │   ├── ...
│   │   │   │   └── connector_<n>.js
│   │   │   ├── Payment
│   │   │   ├── Payout
│   │   │   └── Routing
│   │   └── spec                            # Directory for test scenarios related to connectors.
│   │       ├── Misc
│   │       │   ├── 00000-test_<0>.cy.js
│   │       │   ├── ...
│   │       │   └── 0000n-test_<n>.cy.js
│   │       ├── Payment
│   │       ├── PaymentMethodList
│   │       ├── Payout
│   │       └── Routing
│   ├── fixtures                      # Directory for storing test data API request.
│   │   ├── fixture_<1>.json
│   │   ├── ...
│   │   └── fixture_<n>.json
│   ├── support                       # Directory for Cypress support files.
│   │   ├── commands.js               # File containing custom Cypress commands and utilities.
│   │   ├── e2e.js
│   │   └── redirectionHandler.js     # Functions for handling redirections in tests
│   └── utils
│       ├── RequestBodyUtils.js       # Utility Functions for handling request bodies
│       ├── State.js
│       └── featureFlags.js           # Functions for validating and controlling feature flags
├── screenshots
│   └── <connector-name>              # Connector directory for storing screenshots of test failures
│       └── <test-name>.png
├── cypress.config.js                 # Cypress configuration file.
├── eslint.config.js                  # linter configuration file.
└── package.json                      # Node.js package file.
```

## Adding tests

### Addition of test for a new connector

1. Include the connector details in the `creds.json` file

2. Add the new connector details to the ConnectorUtils folder (including CardNo and connector-specific information).

   To add a new Payment connector, refer to [`Stripe.js`](cypress/e2e/PaymentUtils/Stripe.js) file for reference.
   To add a new Payout connector, refer to [`Adyen.js`](cypress-tests/cypress/e2e/PayoutUtils/Adyen.js) file for reference.

   **File Naming:** Create a new file named <connector_name>.js for your specific connector.

   **Include Relevant Information:** Populate the file with all the necessary details specific to that connector.

   **Handling Unsupported Features:**
   - If a connector does not support a specific payment method or a feature:
   - The relevant configurations in the `<connector_name>.js` file can be omitted
   - The handling of unsupported or unimplemented features will be managed by the [`Commons.js`](cypress/e2e/PaymentUtils/Commons.js) file, which will throw the appropriate `unsupported` or `not implemented` error

3. In `Utils.js`, import the new connector details

4. If the connector has a specific redirection requirement, add relevant redirection logic in `support/redirectionHandler.js`

### Developing Core Features or adding new tests

#### 1. Create or update test file

To add a new test, create a new test file in the `e2e` directory under respective `service`. The test file should follow the naming convention `000<number>-<Service>Test.cy.js` and should contain the test cases related to the service.

```javascript
// cypress/e2e/<Service>Test/NewFeature.cy.js
import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";

describe("New Feature", () => {
  let globalState;

  before(() => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  it("tests new functionality", () => {
    // Test implementation
  });
});
```

#### 2. Add New Commands

```javascript
// cypress/support/commands.js
Cypress.Commands.add("newCommand", (params, globalState) => {
  const baseUrl = globalState.get("baseUrl");
  const apiKey = globalState.get("apiKey");
  const url = `${baseUrl}/endpoint`;

  cy.request({
    method: "POST",
    url: url,
    headers: {
      "api-key": apiKey,
    },
    body: params,
  }).then((response) => {
    // Assertions
  });
});
```

### Managing global state

The global state is used to share data between tests. The global state is stored in the `State` class and is accessible across all tests. Can only be accessed in the `before` and `after` hooks.

## Debugging

### 1. Interactive Mode

- Use `npm run cypress` for real-time test execution
- View request/response details in Cypress UI
- Use DevTools for deeper debugging

### 2. Logging

```javascript
cy.task("cli_log", "Debug message");
cy.log("Test state:", globalState.data);
```

### 3. Screenshots

- Automatically captured on test failure
- Custom screenshot capture:

```javascript
cy.screenshot("debug-state");
```

### 4. State Debugging

- Add state logging in hooks:

```javascript
beforeEach(() => {
  cy.log("Current state:", JSON.stringify(globalState.data));
});
```

### 5. Hooks

- If the `globalState` object does not contain latest data, it must be due to the hooks not being executed in the correct order
- Add `cy.log(globalState)` to the test case to verify the data in the `globalState` object

> [!NOTE]
> Refer to the Cypress's official documentation for more information on hooks and their execution order [here](https://docs.cypress.io/app/core-concepts/writing-and-organizing-tests#Hooks).

### 6. Tasks

- Use `cy.task` to interact with the Node.js environment
- Task can only be used in `support` files and `spec` files. Using them in files outside these directories will result in unexpected behavior or errors like abrupt termination of the test suite

## Linting

To run the formatting and lint checks, execute the following command:

```shell
# Format the code
npm run format

# Check the formatting
npm run format:check

# Lint the code. This wont fix the logic issues, unused imports or variables
npm run lint -- --fix
```

## Best Practices

1. Use the global state for sharing data between tests
2. Implement proper error handling
3. Use appropriate wait strategies
4. Maintain test independence
5. Follow the existing folder structure
6. Document connector-specific behaviors
7. Use descriptive test and variable names
8. Use custom commands for repetitive tasks
9. Use `cy.log` for debugging and do not use `console.log`

## Mock Server

The cypress-tests directory includes a mock server for simulating payment processor APIs during testing.

### Architecture

The mock server follows a router-based architecture:

- `mockserver.js` - Main entry point that starts the Express server
- `router.js` - Central router that forwards requests to connector-specific routers
- Connector implementations (e.g., `Silverflow.js`) - Individual router implementations for each payment processor

Each connector exports an Express router that is imported by the main router. This modular approach allows for easy addition of new connectors and simplified maintenance.

### Running the Mock Server

To start the mock server:

```bash
npm run mockserver
```

By default, the server runs on port 3010. You can change this by setting the `MOCKSERVER_PORT` environment variable:

```bash
MOCKSERVER_PORT=3010 npm run mockserver
```

### Testing with cURL

Example curl command for testing the Silverflow API:

```bash
curl -X POST "http://localhost:3010/silverflow/charges" \
-H "Content-Type: application/json" \
-H "Authorization: Basic YXBrLXRlc3RrZXkxMjM6dGVzdHNlY3JldDQ1Ng==" \
-d '{"merchantAcceptorResolver":"merchant123","card":{"number":"4111111111111111","expMonth":12,"expYear":2025,"cvc":"123"},"amount":{"value":1000,"currency":"USD"},"type":"authorization","clearingMode":"auto"}'
```

### Using with Hyperswitch

To use the mock server with Hyperswitch, you need to redirect the base URL for the Silverflow connector to the mock server. Run Hyperswitch with the following environment variable:

```bash
ROUTER__CONNECTORS__SILVERFLOW__BASE_URL=http://localhost:3010/silverflow cargo r
```

This will redirect all Silverflow API calls from Hyperswitch to your local mock server instead of the actual Silverflow API.

## Additional Resources

- [Cypress Documentation](https://docs.cypress.io/)
- [API Testing Best Practices](https://docs.cypress.io/guides/end-to-end-testing/api-testing)
- [Hyperswitch API Documentation](https://hyperswitch.io/docs)

## Contributing

1. Fork the repository
2. Create a feature branch
3. Add tests following the guidelines
4. Submit a pull request

## Appendix

### Example creds.json

```json
{
  // Connector with single credential support and metadata support
  "adyen": {
    "connector_account_details": {
      "auth_type": "SignatureKey",
      "api_key": "api_key",
      "key1": "key1",
      "api_secret": "api_secret"
    },
    "metadata": {
      "key": "value"
    }
  },
  "bankofamerica": {
    "connector_account_details": {
      "auth_type": "SignatureKey",
      "api_key": "api_key",
      "key1": "key1",
      "api_secret": "api_secret"
    }
  },
  "bluesnap": {
    "connector_account_details": {
      "auth_type": "BodyKey",
      "api_key": "api_key",
      "key1": "key1"
    }
  },
  // Connector with multiple credential support
  "cybersource": {
    "connector_1": {
      "connector_account_details": {
        "auth_type": "SignatureKey",
        "api_key": "api_key",
        "key1": "key1",
        "api_secret": "api_secret"
      }
    },
    "connector_2": {
      "connector_account_details": {
        "auth_type": "SignatureKey",
        "api_key": "api_key",
        "key1": "key1",
        "api_secret": "api_secret"
      }
    }
  },
  "nmi": {
    "connector_account_details": {
      "auth_type": "BodyKey",
      "api_key": "api_key",
      "key1": "key1"
    }
  },
  "paypal": {
    "connector_account_details": {
      "auth_type": "BodyKey",
      "api_key": "api_key",
      "key1": "key1"
    }
  },
  "stripe": {
    "connector_account_details": {
      "auth_type": "HeaderKey",
      "api_key": "api_key"
    }
  },
  "trustpay": {
    "connector_account_details": {
      "auth_type": "SignatureKey",
      "api_key": "api_key",
      "key1": "key1",
      "api_secret": "api_secret"
    }
  },
  // Payout connector with runtime-injected payout bank transfer details; `<connector_name>_payout` is read by the payout create flow, and `payout_bank_transfer` holds sensitive bank info injected into payout requests at runtime via `injectGotymePayoutBankTransfer` in `cypress/e2e/configs/Payout/Utils.js` so it never appears in committed configs.
  "gotyme_sanlam_payout": {
    "connector_account_details": {
      "auth_type": "BodyKey",
      "api_key": "api_key",
      "key1": "key1"
    },
    "payout_bank_transfer": {
      "payshap": {
        "intrabank": {
          "bank_account_number": "bank_account_number"
        },
        "interbank": {
          "bank_account_number": "bank_account_number",
          "account_holder_name": "account_holder_name",
          "bank_name": "bank_name"
        }
      },
      "payshap_proxy": {
        "shap_id": "shap_id"
      }
    }
  }
}
```

### Multiple credential support

- There are some use cases where a connector supports a feature that requires a different set of API keys (example: Network transaction ID for Stripe expects a different API Key to be passed). This forces the need for having multiple credentials that serves different use cases
- This basically means that a connector can have multiple credentials
- Additional credentials can be added using the `connector_N` format, for example `connector_3`, `connector_4`, and so on.
- The `creds.json` file should be structured to support multiple credentials for such connectors. The `creds.json` file should be structured as follows:

```json
{
  "connector_name": {
    "connector_1": {
      "connector_account_details": {
        "auth_type": "SignatureKey",
        "api_key": "api_key",
        "key1": "key1",
        "api_secret": "api_secret"
      }
    },
    "connector_2": {
      "connector_account_details": {
        "auth_type": "SignatureKey",
        "api_key": "api_key",
        "key1": "key1",
        "api_secret": "api_secret"
      }
    }
  }
}
```

### Dynamic configuration management

- `Configs` is the new `object` that is introduced to manage the dynamic configurations that are required for the tests
- This is supposed to be passed in an exchange (configuration for a specific can be passed to a test based on the need and this will impact everywhere in the test execution for that connector)
- At present, only 3 configs are supported:
  - `DELAY`: This is used to introduce a delay in the test execution. This is useful when a connector requires a delay in order to perform a specific operation
  - `CONNECTOR_CREDENTIAL`: This is used to control the connector credentials that are used in the test execution. This is useful only when a connector supports multiple credentials and the test needs to be executed with a specific credential
  - `TRIGGER_SKIP`: This is used to skip a test execution (preferably redirection flows). This is useful when a test is does not support a specific redirection flow and needs to be skipped
- Example: In order to refund a payment in Trustpay, a `DELAY` of at least `5` seconds is required. By passing `DELAY` to the `Configs` object for Trustpay, the delay will be applied to all the tests that are executed for Trustpay

```json
{
  "Configs": {
    "DELAY": {
      "STATUS": true,
      "TIMEOUT": 15000
    }
  }
}
```
