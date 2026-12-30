// One-time creation of the canary merchant whose organization runs with the
// riskier settings turned on.
import "../../Payment/01-AccountCreate.cy.js";
import "../../Payment/03-ConnectorCreate.cy.js";
import "./enableOrganizationFlags.js";
import "../CanaryBootstrap/writeCanaryMerchant.js";
