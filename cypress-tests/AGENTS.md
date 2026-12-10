# Cypress tests: guidance for coding agents

Recurring review feedback on `cypress-tests/` (~2k comments). This applies in addition to the
repository-wide [`AGENTS.md`](../AGENTS.md).

## Where code goes

- Every HTTP call is a custom command in `cypress/support/commands.js`. Spec files
  (`cypress/e2e/spec/**`) only orchestrate commands. No `cy.request`, `cy.then`, or ad-hoc helper
  functions in specs.
- Reuse existing commands (`merchantRetrieveCallTest`, payment list, customer create, ...). If a
  command almost fits, extend it with an options object instead of copying it under a new name.
- Redirection and 3DS page handling belongs in `cypress/support/redirectionHandler.js`.
- Expected statuses, amounts and error bodies belong in the connector configs
  (`cypress/e2e/configs/Payment/<Connector>.js` / `Commons.js`), not as assertions in specs.

## Connector configs

- Don't redefine entries that `Commons.js` already provides, for example `CaptureCapturedAmount`,
  `ConfirmSuccessfulPayment`, `RefundGreaterAmount`, `pm_list`, and variation/invalid-input cases.
  Only override what really differs for the connector.
- Use `getCustomExchange` only when you override something. Remove duplicate configs whose request
  and response are identical.
- Share repeated data with a `const` plus object spread, for example card details that differ only
  in the card number.
- Don't add configs for flows the connector or test credentials don't support. For unsupported
  flows, assert the real `501`/not-supported error with this connector's message. Never copy
  another connector's error text, and never bend an expectation to fit a bug. If a skip is
  unavoidable, explain why next to it.
- Don't send `currency` in confirm calls. It belongs on create.

## Connector selection

- Never hardcode connector names in specs or commands. Add the connector to the relevant
  `CONNECTOR_LISTS.INCLUDE` / `EXCLUDE` list in `cypress/e2e/configs/Payment/Utils.js` (keys in
  `UPPER_SNAKE_CASE`, lists alphabetical) and check membership inside the `describe`.
- Don't put connector names in test titles.

## Spec structure and hygiene

- One `describe` per spec file, with `context`s inside. Keep mutable state (`let skip`, etc.)
  inside the `describe`, not at module level.
- Reuse the merchant, API key, customer and connector created by the setup specs (via
  `globalState`). Don't create them again in later specs.
- Don't use `{ force: true }` on `click`/`type`. Assert the page state before taking screenshots.
- Remove `console.log`s, commented-out code and unused helpers.
