import State from "../../../utils/State";
import { enableRateLimitRetry } from "../../../support/commands";
import getConnectorDetails from "../../configs/Payment/Utils";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import * as fixtures from "../../../fixtures/imports";
import {
  pmSession,
  pmSessionConfirm,
  pmSessionGet,
} from "../../configs/Payment/ModularPm";

let globalState;

// This spec sends about 55 requests within half a minute, which can trip the
// edge's rate limit (429, answered before the router); retry those.
enableRateLimitRetry();

// The connector's own test cards (configs/Payment/<Connector>.js, card_pm)
const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Payment method session variations", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmSpecEnabled(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
        );
        specShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (specShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context("Customer presence variations", () => {
    it("Create a session with customer -> Confirm -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceSessionConfirm"),
        globalState
      );
    });

    it("Create a session without customer", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoCustomer, globalState);
    });

    it("Create a session with only the required fields -> Confirm -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionMinimal, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceSessionConfirm"),
        globalState
      );
    });
  });

  context("Storage type x customer presence", () => {
    it("Create a session with customer - persistent storage", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    });

    it("Create a session with customer - volatile storage -> Confirm -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionVolatile, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServiceSessionConfirmVolatile"),
        globalState
      );
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceSessionConfirmVolatile"),
        globalState
      );
    });

    it("Create a session without customer - persistent storage", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoCustomer, globalState);
    });

    it("Create a session without customer - volatile storage", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionVolatileNoCustomer,
        globalState
      );
    });
  });

  context("keep_alive variations", () => {
    it("Create a session with keep_alive = true", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    });

    it("Create a session with keep_alive = false -> Confirm -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionKeepAliveFalse, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceSessionConfirm"),
        globalState
      );
    });

    it("Create a session without the keep_alive field -> Confirm -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoKeepAlive, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceSessionConfirm"),
        globalState
      );
    });
  });

  context("Session create validations", () => {
    it("storage_type missing", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionStorageTypeMissing,
        globalState
      );
    });

    it("storage_type invalid", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionStorageTypeInvalid,
        globalState
      );
    });

    it("storage_type null", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionStorageTypeNull, globalState);
    });

    it("storage_type is a number", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionStorageTypeNumeric,
        globalState
      );
    });

    it("keep_alive is a string", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionKeepAliveString, globalState);
    });

    it("unknown customer_id", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionUnknownCustomer, globalState);
    });

    it("empty customer_id", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionEmptyCustomerId, globalState);
    });

    it("customer_id is a number", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNumericCustomerId, globalState);
    });

    it("billing as a string", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionBillingString, globalState);
    });

    it("billing with an invalid country", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionBillingInvalidCountry,
        globalState
      );
    });

    it("billing with an invalid email", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionBillingInvalidEmail,
        globalState
      );
    });

    it("network_tokenization as a string", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionNetworkTokenizationString,
        globalState
      );
    });

    it("invalid return_url", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionInvalidReturnUrl, globalState);
    });

    it("negative expires_in", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNegativeExpiresIn, globalState);
    });

    it("empty request body", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionEmptyBody, globalState);
    });

    it("malformed JSON body", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionMalformedJson, globalState);
    });
  });

  context("Session create authentication and header validations", () => {
    it("missing api-key", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoApiKey, globalState);
    });

    it("invalid api-key", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionInvalidApiKey, globalState);
    });

    it("missing profile id", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoProfileId, globalState);
    });

    it("invalid profile id", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionInvalidProfileId, globalState);
    });

    it("publishable key instead of the api-key", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionPublishableKeyAsAuth,
        globalState
      );
    });
  });

  context("Session confirm validations", () => {
    it("wrong client secret", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWrongClientSecret,
        globalState
      );
    });

    it("wrong publishable key", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWrongPublishableKey,
        globalState
      );
    });

    it("api-key instead of the session credentials", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmApiKeyAsAuth,
        globalState
      );
    });

    it("no authorization", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmNoAuth,
        globalState
      );
    });

    it("unknown session id", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmUnknownSession,
        globalState
      );
    });

    it("payment_method_data missing", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmMissingPaymentMethodData,
        globalState
      );
    });

    it("payment_method_type missing", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmMissingPaymentMethodType,
        globalState
      );
    });

    it("empty request body", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmEmptyBody,
        globalState
      );
    });

    it("invalid card number", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmInvalidCardNumber,
        globalState
      );
    });

    it("card_number missing", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmCardNumberMissing,
        globalState
      );
    });

    it("invalid expiry month", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmExpiryMonthInvalid,
        globalState
      );
    });

    it("expiry year in the past", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmExpiryYearPast,
        globalState
      );
    });

    it("expired card", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmExpiredCard,
        globalState
      );
    });

    it("customer_acceptance as a string", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmCustomerAcceptanceString,
        globalState
      );
    });

    it("card_cvc missing", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmNoCvc,
        globalState
      );
    });
  });

  context("Session confirm, retrieve and list end to end", () => {
    it("keep_alive null -> Confirm -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionKeepAliveNull, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceSessionConfirm"),
        globalState
      );
    });

    it("Create a session -> Confirm -> Retrieve the session -> List payment methods -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmSessionGetTest(
        pmSessionGet.PmSessionRetrieveAfterConfirm,
        globalState
      );
      cy.pmSessionGetTest(
        pmSessionGet.PmSessionListPaymentMethods,
        globalState
      );
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceSessionConfirm"),
        globalState
      );
    });

    it("Confirm a second card into the same session -> Pay with the new pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServiceMastercardSessionConfirm"),
        globalState
      );
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceMastercardSessionConfirm"),
        globalState
      );
    });

    it("Retrieve a session with a wrong client secret", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionGetTest(
        pmSessionGet.PmSessionRetrieveWrongClientSecret,
        globalState
      );
    });

    it("Retrieve a session without authorization", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionGetTest(pmSessionGet.PmSessionRetrieveNoAuth, globalState);
    });

    it("Retrieve an unknown session", () => {
      cy.pmSessionGetTest(
        pmSessionGet.PmSessionRetrieveUnknownSession,
        globalState
      );
    });

    it("List payment methods without authorization", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionGetTest(pmSessionGet.PmSessionListNoAuth, globalState);
    });

    it("List payment methods with a wrong client secret", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionGetTest(
        pmSessionGet.PmSessionListWrongClientSecret,
        globalState
      );
    });
  });

  // A customer session with tokenization_data gets a token id when a card is
  // confirmed into it; a guest session, or one without it, does not.
  context("Session tokenization_data", () => {
    it("Guest session with tokenization_data -> confirm gives no token id", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionGuestWithTokenizationData,
        globalState
      );
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmNoAssociatedToken,
        globalState
      );
    });

    it("Customer session without tokenization_data -> confirm gives no token id", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionVolatileNoTokenizationData,
        globalState
      );
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmNoAssociatedToken,
        globalState
      );
    });

    it("Customer session with tokenization_data -> confirm creates a token id", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionVolatileWithTokenizationData,
        globalState
      );
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmAssociatedToken,
        globalState
      );
    });
  });
});
