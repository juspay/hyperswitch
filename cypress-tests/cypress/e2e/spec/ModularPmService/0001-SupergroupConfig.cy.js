import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  customerAcceptance,
  payment_methods_enabled,
} from "../../configs/Payment/Commons";
import getConnectorDetails from "../../configs/Payment/Utils";

let globalState;

const SUPERGROUP_CONNECTORS = [
  "citigate",
  "ilixium",
  "worldpayxml",
  "zift",
  "nuvei",
];
const ZIFT_AUTO_RETRY_FAILURE_AMOUNT = 9000;

// Citigate is not registered in the shared Cypress connector map yet. Keep its
// verified card and required billing phone local to this spec.
const CITIGATE_PAYMENT = {
  Request: {
    payment_method: "card",
    payment_method_type: "credit",
    amount: 6000,
    currency: "USD",
    payment_method_data: {
      card: {
        card_number: "4111111111111111",
        card_exp_month: "12",
        card_exp_year: "2030",
        card_holder_name: "John Phillips",
        card_cvc: "123",
        card_network: "Visa",
      },
    },
    billing: {
      address: {
        line1: "92 West Broadway",
        city: "New York",
        state: "NY",
        zip: "10007",
        country: "US",
        first_name: "John",
        last_name: "Phillips",
      },
      phone: {
        number: "8056594427",
        country_code: "+1",
      },
      email: "john.phillips@gmail.com",
    },
    customer_acceptance: null,
  },
  Response: {
    status: 200,
    body: {
      status: "succeeded",
    },
  },
};

const getPaymentData = (connectorId) => {
  if (connectorId === "citigate") {
    return CITIGATE_PAYMENT;
  }

  return getConnectorDetails(connectorId).card_pm[
    connectorId === "ilixium" ? "No3DSManualCapture" : "No3DSAutoCapture"
  ];
};

const getSaveCardPaymentData = (paymentData) => {
  const data = Cypress._.cloneDeep(paymentData);

  data.Request.setup_future_usage = "on_session";
  data.Request.customer_acceptance = customerAcceptance;
  return data;
};

const createAndConfirmWorldpayCardPayment = (
  data,
  authenticationType = "no_three_ds",
  captureMethod = "automatic"
) => {
  cy.createPaymentIntentTest(
    fixtures.createPaymentBody,
    getPaymentIntentData("worldpayxml"),
    authenticationType,
    captureMethod,
    globalState,
    undefined,
    "server",
    globalState.get("globalCustomerId")
  );
  cy.confirmNo3DsCardPaymentWithServerIntegration(
    fixtures.confirmBody,
    data,
    globalState
  );
};

const confirmWorldpayCardInPMSession = (cardChanges) => {
  cy.pmSessionCreateCall(globalState, {
    ...Cypress._.cloneDeep(fixtures.paymentMethodSessionCreate),
    customer_id: globalState.get("globalCustomerId"),
    expires_in: 900,
    return_url: "https://hyperswitch.io",
  });

  cy.then(() => {
    const confirmBody = Cypress._.cloneDeep(
      fixtures.paymentMethodSessionConfirm
    );
    const card = {
      ...Cypress._.cloneDeep(
        getConnectorDetails("worldpayxml").card_pm.No3DSAutoCapture.Request
          .payment_method_data.card
      ),
      ...cardChanges,
    };

    confirmBody.payment_method_data.card = card;
    confirmBody.customer_acceptance = {
      acceptance_type: "online",
      accepted_at: new Date().toISOString(),
      online: {
        ip_address: "127.0.0.1",
        user_agent: "Cypress",
      },
    };
    confirmBody.return_url = "https://hyperswitch.io";

    cy.pmSessionConfirmCall(globalState, confirmBody, {
      useSessionAuthorization: true,
      expectCardCVCStored: true,
    });
  });
};

const payWithStoredWorldpaySessionToken = () => {
  cy.then(() => {
    // The PM Session token contains the stored card and CVC. Do not send raw
    // card details or card_token.card_cvc again in this payment.
    expect(
      globalState.get("paymentMethodToken"),
      "stored card CVC payment token"
    ).to.be.a("string").and.not.be.empty;

    const data = getConnectorDetails("worldpayxml").card_pm.No3DSAutoCapture;
    const resolvedCustomerId = globalState.get("globalCustomerId");
    const intentBody = {
      amount: data.Request.amount,
      currency: data.Request.currency,
      description: fixtures.modularPmServicePaymentsCall.description,
      confirm: false,
      capture_method: "automatic",
      authentication_type: "no_three_ds",
      connector: ["worldpayxml"],
      billing: Cypress._.cloneDeep(
        fixtures.modularPmServicePaymentsCall.billing
      ),
      setup_future_usage: "off_session",
    };
    const confirmBody = {
      amount: intentBody.amount,
      currency: intentBody.currency,
      description: intentBody.description,
      confirm: true,
      payment_method: "card",
      // Match the card subtype stored by the PM Session, rather than the
      // unrelated debit value used by the raw Worldpay XML no-3DS scenario.
      payment_method_type: "credit",
      authentication_type: "no_three_ds",
      connector: ["worldpayxml"],
      billing: Cypress._.cloneDeep(intentBody.billing),
      setup_future_usage: "off_session",
      customer_acceptance: {
        acceptance_type: "online",
        accepted_at: new Date().toISOString(),
        online: {
          ip_address: "127.0.0.1",
          user_agent: "Cypress",
        },
      },
    };

    globalState.set("paymentAmount", intentBody.amount);
    // Keep the required server integration and resolved global customer ID.
    // Only the confirmation consumes the token, matching the working PTV flow.
    cy.paymentWithSavedPMCall(
      globalState,
      intentBody,
      true,
      "server",
      resolvedCustomerId,
      false
    );

    cy.then(() => {
      cy.confirmWithSavedPMCall(
        globalState,
        confirmBody,
        true,
        "server",
        resolvedCustomerId
      );
    });

    cy.then(() => {
      cy.retrievePaymentCallTest({
        globalState,
        data,
        expectedIntentStatus: "succeeded",
      });
    });
  });
};

const getPaymentIntentData = (connectorId) => {
  if (connectorId === "citigate") {
    return {
      Request: { currency: "USD", customer_acceptance: null },
      Response: {
        status: 200,
        body: { status: "requires_payment_method" },
      },
    };
  }

  return getConnectorDetails(connectorId).card_pm.PaymentIntent;
};

const getAutoRetryPaymentData = (connectorId) => {
  if (connectorId === "citigate") {
    // Citigate sandbox expiry 08/28 simulates TIMED_OUT from the issuer.
    const data = Cypress._.cloneDeep(CITIGATE_PAYMENT);
    data.Request.payment_method_data.card.card_exp_month = "08";
    data.Request.payment_method_data.card.card_exp_year = "28";
    return data;
  }

  if (connectorId === "zift") {
    // Zift sandbox amounts USD 90.00-99.99 simulate a failed payment.
    const data = Cypress._.cloneDeep(getPaymentData(connectorId));
    data.Request.amount = ZIFT_AUTO_RETRY_FAILURE_AMOUNT;
    return data;
  }

  return getConnectorDetails(connectorId).card_pm.No3DSFailPayment;
};

const providerMerchantContext = () => ({
  provider_merchant_id: globalState.get("merchantId"),
});

const ensureWorldpayScenarioState = () => {
  if (globalState.get("connectorId") !== "worldpayxml") {
    return;
  }

  // A retry re-runs the root before hook. Its persisted state can predate the
  // connector and customer calls, so restore missing prerequisites instead of
  // sending undefined IDs from the Worldpay-specific contexts.
  if (!globalState.get("merchantId")) {
    cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
  }

  if (!globalState.get("apiKey")) {
    cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
  }

  if (!globalState.get("merchantConnectorId")) {
    cy.createConnectorCallTest(
      "payment_processor",
      Cypress._.cloneDeep(fixtures.createConnectorBody),
      payment_methods_enabled,
      globalState
    );
  }

  if (!globalState.get("customerId") || !globalState.get("globalCustomerId")) {
    cy.createCustomerWithReferenceId(globalState);
  }
};

const getCustomerPmlPaymentBody = () => {
  const connectorId = globalState.get("connectorId");
  const paymentData = getPaymentData(connectorId);
  const requestBody = Cypress._.cloneDeep({
    ...fixtures.modularPmServicePaymentsCall,
    amount: paymentData.Request.amount || 6000,
    currency: paymentData.Request.currency || "USD",
    confirm: false,
    capture_method: connectorId === "ilixium" ? "manual" : "automatic",
    setup_future_usage: "off_session",
    customer_acceptance: customerAcceptance,
  });

  if (paymentData.Request.billing) {
    requestBody.billing = Cypress._.cloneDeep(paymentData.Request.billing);
  }

  return requestBody;
};

const getCustomerPmlConfirmBody = () => {
  const confirmBody = getCustomerPmlPaymentBody();

  confirmBody.payment_method_data = {
    card_token: {
      card_cvc: getPaymentData(globalState.get("connectorId")).Request
        .payment_method_data.card.card_cvc,
    },
  };
  return confirmBody;
};

describe("Supergroup - Superposition configuration and payments", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!SUPERGROUP_CONNECTORS.includes(globalState.get("connectorId"))) {
        specShouldSkip = true;
        return;
      }

      if (
        !globalState.get("superpositionBaseUrl") ||
        !globalState.get("superpositionSecret") ||
        !globalState.get("superpositionAuthToken")
      ) {
        cy.task(
          "cli_log",
          "Superposition credentials not set — skipping Supergroup payments"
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

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context("happy path - configured card payments", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
    });

    it("connector create call", () => {
      cy.createConnectorCallTest(
        "payment_processor",
        fixtures.createConnectorBody,
        payment_methods_enabled,
        globalState
      );
      // Save the primary merchantConnectorId so later contexts can restore
      // it after auto retry contexts overwrite it with the secondary ID.
      cy.then(() => {
        globalState.set(
          "primaryMerchantConnectorId",
          globalState.get("merchantConnectorId")
        );
      });
    });

    it("merchant - enable merchant reference IDs and payment integrations", () => {
      cy.setSuperpositionConfigs(
        globalState,
        {
          "payments.use_merchant_reference_id_as_customer_id": true,
          "system.payment_method_integration_type": "pay_then_vault",
          "system.payment_integration_type": "server",
        },
        providerMerchantContext()
      );
    });

    it("organization - enable the modular payment method service", () => {
      cy.setSuperpositionConfig(
        globalState,
        "system.should_call_pm_modular_service",
        true,
        { organization_id: globalState.get("organizationId") }
      );
    });

    it("create customer through /v1/customers with server integration", () => {
      cy.createCustomerWithReferenceId(globalState);
    });

    it("create payment intent with server integration", () => {
      const connectorId = globalState.get("connectorId");
      const paymentIntentData = getSaveCardPaymentData(
        getPaymentIntentData(connectorId)
      );

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        paymentIntentData,
        "no_three_ds",
        connectorId === "ilixium" ? "manual" : "automatic",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );
    });

    it("confirm a save-card payment with customer acceptance", () => {
      const connectorId = globalState.get("connectorId");
      const paymentData = getSaveCardPaymentData(getPaymentData(connectorId));

      expect(paymentData.Request.customer_acceptance).to.deep.equal(
        customerAcceptance
      );
      expect(paymentData.Request.setup_future_usage).to.equal("on_session");

      if (connectorId === "zift") {
        expect(
          paymentData.Request.payment_method_data.card.card_number,
          "Zift no-3DS test card"
        ).to.equal("4111111111111111");
        cy.confirmNo3DsCardPaymentWithServerIntegration(
          Cypress._.cloneDeep(fixtures.confirmBody),
          paymentData,
          globalState
        );
        return;
      }

      cy.confirmCallTest(
        Cypress._.cloneDeep(fixtures.confirmBody),
        paymentData,
        true,
        globalState
      );
    });

    it("capture manual payment when required", () => {
      const connectorId = globalState.get("connectorId");

      if (connectorId !== "ilixium") {
        cy.task("cli_log", "Payment was captured automatically");
        return;
      }

      cy.captureCallTest(
        fixtures.captureBody,
        getConnectorDetails(connectorId).card_pm.Capture,
        globalState
      );
    });

    it("retrieve payment", () => {
      const connectorId = globalState.get("connectorId");
      const data =
        connectorId === "ilixium"
          ? getConnectorDetails(connectorId).card_pm.Capture
          : getPaymentData(connectorId);

      cy.retrievePaymentCallTest({
        globalState,
        data,
        expectedIntentStatus: connectorId === "zift" ? "succeeded" : undefined,
      });
    });

    it("create a Zift no-3DS payment with manual capture", function () {
      if (globalState.get("connectorId") !== "zift") {
        this.skip();
        return;
      }

      const paymentIntentData = getSaveCardPaymentData(
        getPaymentIntentData("zift")
      );
      const data = getSaveCardPaymentData(
        getConnectorDetails("zift").card_pm.No3DSManualCapture
      );

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        paymentIntentData,
        "no_three_ds",
        "manual",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );
      cy.confirmNo3DsCardPaymentWithServerIntegration(
        Cypress._.cloneDeep(fixtures.confirmBody),
        data,
        globalState
      );

      cy.then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data,
          expectedIntentStatus: "requires_capture",
        });
      });
    });
  });

  context("customer PML payment with customer acceptance", () => {
    it("list the saved card through customer PML", () => {
      cy.listCustomerPaymentMethods(globalState);
    });

    it("create a customer PML payment with customer acceptance", () => {
      const paymentBody = getCustomerPmlPaymentBody();

      expect(paymentBody.customer_acceptance).to.deep.equal(customerAcceptance);
      expect(paymentBody.confirm).to.equal(false);
      globalState.set("paymentAmount", paymentBody.amount);

      cy.paymentWithSavedPMCall(globalState, paymentBody, false, "server");
    });

    it("confirm the customer PML card with acceptance and valid CVC", () => {
      const confirmBody = getCustomerPmlConfirmBody();

      expect(confirmBody.customer_acceptance).to.deep.equal(customerAcceptance);
      expect(confirmBody.payment_method_data.card_token.card_cvc).to.not.be
        .empty;

      cy.confirmWithSavedPMCall(globalState, confirmBody, false, "server");
    });

    it("capture the customer PML payment for manual-capture connectors", () => {
      const connectorId = globalState.get("connectorId");

      if (connectorId !== "ilixium") {
        cy.task("cli_log", "Customer PML payment was captured automatically");
        return;
      }

      cy.captureCallTest(
        fixtures.captureBody,
        getConnectorDetails(connectorId).card_pm.Capture,
        globalState
      );
    });

    it("retrieve the customer PML payment", () => {
      const connectorId = globalState.get("connectorId");

      cy.retrievePaymentCallTest({
        globalState,
        data:
          connectorId === "ilixium"
            ? getConnectorDetails(connectorId).card_pm.Capture
            : getPaymentData(connectorId),
        expectedIntentStatus: ["worldpayxml", "zift"].includes(connectorId)
          ? "succeeded"
          : undefined,
        // Customer PML reuses an already active card. A failed duplicate
        // transaction on Citigate does not deactivate that reusable card.
        expectedPaymentMethodStatus: "active",
      });
    });
  });

  context("Zift - no-3DS amount-triggered failures", () => {
    beforeEach(function () {
      if (globalState.get("connectorId") !== "zift") {
        this.skip();
      }
    });

    it("return D05 invalid card number for a 9499 no-3DS payment", () => {
      const data =
        getConnectorDetails("zift").card_pm.No3DSAmountTriggeredFailure;
      const intentData = Cypress._.cloneDeep(getPaymentIntentData("zift"));

      // Zift's sandbox selects this failure by amount. The amount in the
      // intent and confirmation must remain identical.
      intentData.Request.amount = data.Request.amount;
      intentData.Request.currency = data.Request.currency;

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        intentData,
        "no_three_ds",
        "automatic",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );
      cy.confirmNo3DsCardPaymentWithServerIntegration(
        Cypress._.cloneDeep(fixtures.confirmBody),
        data,
        globalState
      );

      cy.then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data,
          expectedIntentStatus: "failed",
          expectedPaymentError: {
            error_code: data.Response.body.error_code,
            error_message: data.Response.body.error_message,
          },
          // The observed failed payment retains a PM ID but reports a null PM
          // status, so do not infer active/inactive from payment status here.
          expectedPaymentMethodStatus: null,
        });
      });
    });
  });

  context("Worldpay XML - no-3DS capture methods", () => {
    before("initialize Worldpay XML prerequisites", () => {
      ensureWorldpayScenarioState();
    });

    beforeEach(function () {
      if (globalState.get("connectorId") !== "worldpayxml") {
        this.skip();
      }
    });

    [
      {
        name: "automatic-capture no-3DS",
        dataKey: "No3DSAutoCapture",
        captureMethod: "automatic",
        expectedStatus: "succeeded",
      },
      {
        name: "manual-capture no-3DS",
        dataKey: "No3DSManualCapture",
        captureMethod: "manual",
        expectedStatus: "requires_capture",
      },
    ].forEach(({ name, dataKey, captureMethod, expectedStatus }) => {
      it(`complete ${name} payment with the requested test card`, () => {
        const data = Cypress._.cloneDeep(
          getConnectorDetails("worldpayxml").card_pm[dataKey]
        );

        // Do not add an implicit saved card while testing basic capture methods.
        delete data.Request.setup_future_usage;
        expect(data.Request.payment_method_data.card).to.include({
          card_number: "4444333322221111",
          card_exp_month: "01",
          card_exp_year: "27",
          card_holder_name: "Juspay Hyperswitch",
          card_cvc: "123",
        });

        createAndConfirmWorldpayCardPayment(data, "no_three_ds", captureMethod);
        cy.retrievePaymentCallTest({
          globalState,
          data,
          expectedIntentStatus: expectedStatus,
        });
      });
    });
  });

  context("Worldpay XML - saved-card deduplication", () => {
    before("initialize Worldpay XML prerequisites", () => {
      ensureWorldpayScenarioState();
    });

    beforeEach(function () {
      if (globalState.get("connectorId") !== "worldpayxml") {
        this.skip();
      }
    });

    const payWithSameCard = (cardChanges) => {
      confirmWorldpayCardInPMSession(cardChanges);
      payWithStoredWorldpaySessionToken();
    };

    const verifyPaymentMethodList = (getExpectedIds) => {
      cy.listCustomerPaymentMethods(globalState, (paymentMethods) => {
        const expectedIds = getExpectedIds();
        const ids = paymentMethods.map(({ id }) => id);

        expect(
          new Set(ids).size,
          "Customer PML should not contain duplicate payment method IDs"
        ).to.equal(ids.length);
        expect(ids, "saved payment method IDs").to.have.members(expectedIds);
        expect(ids).to.have.length(expectedIds.length);
      });
    };

    before("create the original saved card", () => {
      cy.then(() => {
        if (globalState.get("connectorId") === "worldpayxml") {
          payWithSameCard({});
        }
      });
    });

    it("record the saved-card baseline for duplicate checks", () => {
      cy.listCustomerPaymentMethods(globalState, (paymentMethods) => {
        const ids = paymentMethods.map(({ id }) => id);

        expect(ids, "saved cards before duplicate payments").not.to.be.empty;
        expect(new Set(ids).size).to.equal(ids.length);
        globalState.set("worldpayBaselinePaymentMethodIds", ids);
      });
    });

    it("reuse the saved card when only its CVC changes", () => {
      payWithSameCard({ card_cvc: "456" });

      cy.then(() => {
        expect(
          globalState.get("paymentMethodId"),
          "payment method ID for the same PAN and expiry"
        ).to.be.oneOf(globalState.get("worldpayBaselinePaymentMethodIds"));
      });
      verifyPaymentMethodList(() =>
        globalState.get("worldpayBaselinePaymentMethodIds")
      );
    });

    it("store a distinct card when its expiry changes", () => {
      payWithSameCard({
        card_cvc: "456",
        card_exp_month: "02",
        card_exp_year: "28",
      });

      cy.then(() => {
        const paymentMethodId = globalState.get("paymentMethodId");

        expect(
          paymentMethodId,
          "payment method ID for a different card expiry"
        ).not.to.be.oneOf(globalState.get("worldpayBaselinePaymentMethodIds"));
        globalState.set("worldpayNewExpiryPaymentMethodId", paymentMethodId);
      });
      cy.listCustomerPaymentMethods(globalState, (paymentMethods) => {
        const ids = paymentMethods.map(({ id }) => id);
        const matchingCards = paymentMethods.filter((paymentMethod) => {
          const card = paymentMethod.payment_method_data?.card;
          return (
            card?.last4_digits === "1111" &&
            card?.expiry_month === "02" &&
            card?.expiry_year === "28"
          );
        });

        expect(new Set(ids).size).to.equal(ids.length);
        expect(matchingCards, "saved cards for the new expiry").to.have.length(
          1
        );
        expect(matchingCards[0].id).to.equal(
          globalState.get("worldpayNewExpiryPaymentMethodId")
        );
      });
    });
  });

  context("auto retries from Zift to Worldpay XML", () => {
    beforeEach(function () {
      // This scenario deliberately starts with Zift's amount-triggered failure
      // and expects Worldpay XML to complete the sole permitted retry.
      if (globalState.get("connectorId") !== "zift") {
        this.skip();
      }
    });

    it("create a Worldpay XML connector account for auto retries", () => {
      const primaryConnector = globalState.get("connectorId");
      const createConnectorBody = Cypress._.cloneDeep(
        fixtures.createConnectorBody
      );

      // The default connector label cannot be reused within the same profile.
      createConnectorBody.connector_label = "worldpayxml_US_auto_retry";

      // Select Worldpay XML while creating the account so this command loads
      // Worldpay XML credentials rather than the primary Zift credentials.
      globalState.set("connectorId", "worldpayxml");
      globalState.set("secondaryConnector", "worldpayxml");

      cy.createConnectorCallTest(
        "payment_processor",
        createConnectorBody,
        payment_methods_enabled,
        globalState,
        "profile",
        "merchantConnectorSecondary"
      ).then(() => {
        expect(
          globalState.get("merchantConnectorSecondaryId"),
          "Worldpay XML merchant connector ID"
        ).to.be.a("string").and.not.be.empty;
        globalState.set("connectorId", primaryConnector);
      });
    });

    it("enable one auto retry on the business profile", () => {
      cy.UpdateBusinessProfileTest(
        {
          is_auto_retries_enabled: true,
          max_auto_retries_enabled: 1,
        },
        false,
        false,
        false,
        false,
        false,
        globalState
      );

      globalState.set("max_auto_retries_enabled", 1);
    });

    it("create a save-card payment intent for auto retry", () => {
      const intentData = getSaveCardPaymentData(getPaymentIntentData("zift"));
      intentData.Request.amount = ZIFT_AUTO_RETRY_FAILURE_AMOUNT;

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        intentData,
        "no_three_ds",
        "automatic",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );
    });

    it("retry a failed Zift payment through Worldpay XML and save the card", () => {
      const paymentData = getSaveCardPaymentData(
        getAutoRetryPaymentData("zift")
      );

      cy.confirmCallAutoRetryTest(
        Cypress._.cloneDeep(fixtures.confirmBody),
        paymentData,
        true,
        globalState,
        {
          integrationTypeHeader: "server",
          expectedCustomerId: globalState.get("globalCustomerId"),
          expectedIntentStatus: "succeeded",
        }
      );
    });

    it("verify the successful Worldpay XML retry and its saved card", () => {
      const expectedCard =
        getAutoRetryPaymentData("zift").Request.payment_method_data.card;

      cy.retrievePaymentCallTest({
        globalState,
        autoretries: true,
        attempt: 2,
        expectedIntentStatus: "succeeded",
        expectedConnectorOverride: "worldpayxml",
        expectedMerchantConnectorIdOverride: globalState.get(
          "merchantConnectorSecondaryId"
        ),
        expectedAttemptConnectors: ["zift", "worldpayxml"],
        expectedPaymentMethodStatus: "active",
      });

      cy.then(() => {
        const paymentMethodId = globalState.get("paymentMethodId");
        expect(
          paymentMethodId,
          "payment method ID from the successful retry"
        ).to.be.a("string").and.not.be.empty;

        // Preserve the successful payment's PM ID before the PML command
        // assigns the first listed card to the generic paymentMethodId key.
        globalState.set(
          "worldpayFallbackPaymentId",
          globalState.get("paymentID")
        );
        globalState.set("worldpayFallbackPaymentMethodId", paymentMethodId);
      });

      cy.listCustomerPaymentMethods(globalState, (paymentMethods) => {
        const paymentMethodId = globalState.get(
          "worldpayFallbackPaymentMethodId"
        );
        const savedPaymentMethod = paymentMethods.find(
          ({ id }) => id === paymentMethodId
        );

        expect(
          savedPaymentMethod,
          "saved card from the successful Worldpay XML payment"
        ).to.not.be.undefined;
        expect(
          savedPaymentMethod.customer_id,
          "saved card customer ID"
        ).to.equal(globalState.get("globalCustomerId"));

        const card = savedPaymentMethod.payment_method_data?.card;
        expect(card, "saved Worldpay XML card details").to.exist;
        expect(card?.last4_digits, "saved card last four digits").to.equal(
          expectedCard.card_number.slice(-4)
        );
        expect(card?.expiry_month, "saved card expiry month").to.equal(
          expectedCard.card_exp_month
        );
        expect(card?.expiry_year, "saved card expiry year").to.equal(
          expectedCard.card_exp_year
        );

        // On-session saves need not produce reusable connector tokens. When
        // present, their linkage must be to a Worldpay XML account — either
        // the primary (from happy path) or the secondary (from auto retry).
        if (savedPaymentMethod.connector_tokens?.length) {
          const validConnectorIds = [
            globalState.get("merchantConnectorSecondaryId"),
            globalState.get("primaryMerchantConnectorId"),
          ];
          expect(
            savedPaymentMethod.connector_tokens.some(({ connector_id }) =>
              validConnectorIds.includes(connector_id)
            ),
            "Worldpay XML connector token linkage"
          ).to.be.true;
        }
      });
    });
  });

  context("Worldpay XML - CVV validation with saved card", () => {
    before("initialize Worldpay XML prerequisites", () => {
      ensureWorldpayScenarioState();
      if (globalState.get("connectorId") === "worldpayxml") {
        // Restore primary merchantConnectorId which may have been
        // overwritten by auto retry contexts using the secondary connector.
        const primaryMcaId = globalState.get("primaryMerchantConnectorId");
        if (primaryMcaId) {
          globalState.set("merchantConnectorId", primaryMcaId);
        }
        cy.createCustomerWithReferenceId(globalState);
      }
    });

    beforeEach(function () {
      if (globalState.get("connectorId") !== "worldpayxml") {
        this.skip();
      }
    });

    it("valid CVV payment should succeed", () => {
      confirmWorldpayCardInPMSession({});
      payWithStoredWorldpaySessionToken();
    });
  });

  context("Worldpay XML - update payment intent amount", () => {
    before("initialize Worldpay XML prerequisites", () => {
      ensureWorldpayScenarioState();
      if (globalState.get("connectorId") === "worldpayxml") {
        const primaryMcaId = globalState.get("primaryMerchantConnectorId");
        if (primaryMcaId) {
          globalState.set("merchantConnectorId", primaryMcaId);
        }
        cy.createCustomerWithReferenceId(globalState);
      }
    });

    beforeEach(function () {
      if (globalState.get("connectorId") !== "worldpayxml") {
        this.skip();
      }
    });

    it("update intent with higher amount and confirm payment", () => {
      const data = getConnectorDetails("worldpayxml").card_pm.No3DSAutoCapture;
      const originalAmount = data.Request.amount || 6000;
      const updatedAmount = originalAmount + 2000;

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        getPaymentIntentData("worldpayxml"),
        "no_three_ds",
        "automatic",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );

      cy.then(() => {
        const paymentId = globalState.get("paymentID");

        cy.paymentUpdate(paymentId, { amount: updatedAmount }, globalState, {
          headerValue: "server",
          expectedStatus: 200,
        });
      });

      cy.then(() => {
        globalState.set("paymentAmount", updatedAmount);

        const updatedData = Cypress._.cloneDeep(data);
        updatedData.Request.amount = updatedAmount;

        cy.confirmNo3DsCardPaymentWithServerIntegration(
          Cypress._.cloneDeep(fixtures.confirmBody),
          updatedData,
          globalState
        );
      });

      cy.then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data,
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  context("Worldpay XML - 3DS DDC flow", () => {
    before("initialize Worldpay XML prerequisites", () => {
      ensureWorldpayScenarioState();
      if (globalState.get("connectorId") === "worldpayxml") {
        const primaryMcaId = globalState.get("primaryMerchantConnectorId");
        if (primaryMcaId) {
          globalState.set("merchantConnectorId", primaryMcaId);
        }
        cy.createCustomerWithReferenceId(globalState);
      }
    });

    beforeEach(function () {
      if (globalState.get("connectorId") !== "worldpayxml") {
        this.skip();
      }
    });

    it("complete 3DS DDC payment with OTP challenge", () => {
      const data = Cypress._.cloneDeep(
        getConnectorDetails("worldpayxml").card_pm["3DSManualCapture"]
      );

      // Use the 3DS test card
      expect(data.Request.payment_method_data.card).to.include({
        card_number: "4000000000001091",
        card_holder_name: "AUTHORIZED",
      });

      delete data.Request.setup_future_usage;
      if (data.Configs) {
        delete data.Configs.TRIGGER_SKIP;
      }

      // Override response to expect requires_customer_action from CIT
      const threeDsData = {
        ...data,
        Response: {
          status: 200,
          body: {
            status: "requires_customer_action",
          },
        },
      };

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        getPaymentIntentData("worldpayxml"),
        "three_ds",
        "automatic",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );

      // Use confirmCallTest which handles DDC next_action and stores nextActionUrl
      cy.confirmCallTest(
        Cypress._.cloneDeep(fixtures.confirmBody),
        threeDsData,
        true,
        globalState
      );

      cy.then(() => {
        const nextActionUrl = globalState.get("nextActionUrl");
        if (nextActionUrl) {
          // Server integration mode completes on integ.hyperswitch.io,
          // not example.com, so handleRedirection's return URL check
          // fails. Handle the DDC + Cardinal challenge inline instead.
          cy.visit(nextActionUrl);

          // Wait for browser to reach Cardinal after DDC redirects.
          cy.location("host", { timeout: 60000 }).should(
            "include",
            "cardinalcommerce.com"
          );

          // Cardinal loads the challenge form inside an iframe. Use
          // cy.origin since we're on a different host now.
          cy.origin(
            "https://centinelapistag.cardinalcommerce.com",
            () => {
              // Wait for the iframe to fully render its content.
              cy.get("iframe", { timeout: 30000 })
                .should("exist")
                .its("0.contentDocument.body")
                .should("not.be.empty")
                .within(() => {
                  cy.get('form[name="cardholderInput"]', {
                    timeout: 30000,
                  }).should("exist");
                  cy.get('input[name="challengeDataEntry"]')
                    .click()
                    .type("1234");
                  cy.get('input[value="SUBMIT"]').click();
                });
            }
          );

          // After OTP, Cardinal redirects back to hyperswitch server
          // which completes the payment server-side.
          cy.location("host", { timeout: 60000 }).should(
            "include",
            "hyperswitch"
          );
        }
      });

      cy.then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data: {
            Response: {
              status: 200,
              body: { status: "succeeded" },
            },
          },
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  context("Zift - saved card CVV validation", () => {
    beforeEach(function () {
      if (globalState.get("connectorId") !== "zift") {
        this.skip();
      }
    });

    it("saved card payment with valid CVV should succeed", () => {
      const paymentBody = getCustomerPmlPaymentBody();
      globalState.set("paymentAmount", paymentBody.amount);

      cy.paymentWithSavedPMCall(globalState, paymentBody, false, "server");

      cy.then(() => {
        const confirmBody = getCustomerPmlConfirmBody();
        cy.confirmWithSavedPMCall(globalState, confirmBody, false, "server");
      });

      cy.then(() => {
        const data = getConnectorDetails("zift").card_pm.No3DSAutoCapture;
        cy.retrievePaymentCallTest({
          globalState,
          data,
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  context("Nuvei - 3DS card payment", () => {
    beforeEach(function () {
      if (globalState.get("connectorId") !== "nuvei") {
        this.skip();
      }
    });

    it("complete 3DS card payment with redirection", () => {
      const data = Cypress._.cloneDeep(
        getConnectorDetails("nuvei").card_pm["3DSAutoCapture"]
      );

      // Nuvei 3DS test card
      expect(data.Request.payment_method_data.card).to.include({
        card_number: "4000027891380961",
      });

      delete data.Request.setup_future_usage;
      delete data.Request.customer_acceptance;

      const intentData = Cypress._.cloneDeep(getPaymentIntentData("nuvei"));
      intentData.Request.amount = data.Request.amount;

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        intentData,
        "three_ds",
        "automatic",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );

      cy.confirmCallTest(
        Cypress._.cloneDeep(fixtures.confirmBody),
        data,
        true,
        globalState
      );

      cy.then(() => {
        const nextActionUrl = globalState.get("nextActionUrl");
        if (nextActionUrl) {
          const expected_redirection = fixtures.confirmBody["return_url"];
          cy.handleRedirection(globalState, expected_redirection);
        }
      });

      cy.then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data: {
            Response: {
              status: 200,
              body: { status: "succeeded" },
            },
          },
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  context("auto retries from Nuvei to Worldpay XML", () => {
    beforeEach(function () {
      if (globalState.get("connectorId") !== "nuvei") {
        this.skip();
      }
    });

    it("create a Worldpay XML connector account for auto retries", () => {
      const primaryConnector = globalState.get("connectorId");
      const createConnectorBody = Cypress._.cloneDeep(
        fixtures.createConnectorBody
      );
      createConnectorBody.connector_label = "worldpayxml_US_auto_retry";

      globalState.set("connectorId", "worldpayxml");
      globalState.set("secondaryConnector", "worldpayxml");

      cy.createConnectorCallTest(
        "payment_processor",
        createConnectorBody,
        payment_methods_enabled,
        globalState,
        "profile",
        "merchantConnectorSecondary"
      ).then(() => {
        expect(
          globalState.get("merchantConnectorSecondaryId"),
          "Worldpay XML merchant connector ID"
        ).to.be.a("string").and.not.be.empty;
        globalState.set("connectorId", primaryConnector);
      });
    });

    it("enable one auto retry on the business profile", () => {
      cy.UpdateBusinessProfileTest(
        {
          is_auto_retries_enabled: true,
          max_auto_retries_enabled: 1,
        },
        false,
        false,
        false,
        false,
        false,
        globalState
      );
      globalState.set("max_auto_retries_enabled", 1);
    });

    it("create a save-card payment intent for auto retry", () => {
      const intentData = getSaveCardPaymentData(getPaymentIntentData("nuvei"));

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        intentData,
        "no_three_ds",
        "automatic",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );
    });

    it("retry a failed Nuvei payment through Worldpay XML", () => {
      const paymentData = getSaveCardPaymentData(
        getAutoRetryPaymentData("nuvei")
      );

      cy.confirmCallAutoRetryTest(
        Cypress._.cloneDeep(fixtures.confirmBody),
        paymentData,
        true,
        globalState,
        {
          integrationTypeHeader: "server",
          expectedCustomerId: globalState.get("globalCustomerId"),
          expectedIntentStatus: "succeeded",
        }
      );
    });

    it("verify the successful Worldpay XML retry", () => {
      cy.retrievePaymentCallTest({
        globalState,
        autoretries: true,
        attempt: 2,
        expectedIntentStatus: "succeeded",
        expectedConnectorOverride: "worldpayxml",
        expectedMerchantConnectorIdOverride: globalState.get(
          "merchantConnectorSecondaryId"
        ),
        expectedAttemptConnectors: ["nuvei", "worldpayxml"],
        expectedPaymentMethodStatus: "active",
      });
    });
  });

  context("auto retries from Ilixium to Worldpay XML", () => {
    beforeEach(function () {
      if (globalState.get("connectorId") !== "ilixium") {
        this.skip();
      }
    });

    it("create a Worldpay XML connector account for auto retries", () => {
      const primaryConnector = globalState.get("connectorId");
      const createConnectorBody = Cypress._.cloneDeep(
        fixtures.createConnectorBody
      );
      createConnectorBody.connector_label = "worldpayxml_US_auto_retry";

      globalState.set("connectorId", "worldpayxml");
      globalState.set("secondaryConnector", "worldpayxml");

      cy.createConnectorCallTest(
        "payment_processor",
        createConnectorBody,
        payment_methods_enabled,
        globalState,
        "profile",
        "merchantConnectorSecondary"
      ).then(() => {
        expect(
          globalState.get("merchantConnectorSecondaryId"),
          "Worldpay XML merchant connector ID"
        ).to.be.a("string").and.not.be.empty;
        globalState.set("connectorId", primaryConnector);
      });
    });

    it("enable one auto retry on the business profile", () => {
      cy.UpdateBusinessProfileTest(
        {
          is_auto_retries_enabled: true,
          max_auto_retries_enabled: 1,
        },
        false,
        false,
        false,
        false,
        false,
        globalState
      );
      globalState.set("max_auto_retries_enabled", 1);
    });

    it("create a save-card payment intent for auto retry", () => {
      const intentData = getSaveCardPaymentData(
        getPaymentIntentData("ilixium")
      );

      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        intentData,
        "no_three_ds",
        "manual",
        globalState,
        undefined,
        "server",
        globalState.get("globalCustomerId")
      );
    });

    it("retry a failed Ilixium payment through Worldpay XML", () => {
      const paymentData = getSaveCardPaymentData(
        getAutoRetryPaymentData("ilixium")
      );

      cy.confirmCallAutoRetryTest(
        Cypress._.cloneDeep(fixtures.confirmBody),
        paymentData,
        true,
        globalState,
        {
          integrationTypeHeader: "server",
          expectedCustomerId: globalState.get("globalCustomerId"),
          expectedIntentStatus: "requires_capture",
        }
      );
    });

    it("capture the retried Worldpay XML payment", () => {
      const captureData =
        getConnectorDetails("worldpayxml").card_pm.Capture;

      cy.captureCallTest(fixtures.captureBody, captureData, globalState);
    });

    it("verify the successful Worldpay XML retry after capture", () => {
      cy.retrievePaymentCallTest({
        globalState,
        autoretries: true,
        attempt: 2,
        expectedIntentStatus: "succeeded",
        expectedConnectorOverride: "worldpayxml",
        expectedMerchantConnectorIdOverride: globalState.get(
          "merchantConnectorSecondaryId"
        ),
        expectedAttemptConnectors: ["ilixium", "worldpayxml"],
        expectedPaymentMethodStatus: "active",
      });
    });
  });

  context("negative path - missing or incorrect integration type", () => {
    [undefined, "client"].forEach((header) => {
      const headerLabel = header ?? "missing";

      it(`reject payment intent with ${headerLabel} integration type`, () => {
        cy.integrationTypeChecker(fixtures.createPaymentBody, globalState, {
          expectedStatus: 422,
          header,
          merchantConfig: "server",
        });
      });
    });
  });
});
