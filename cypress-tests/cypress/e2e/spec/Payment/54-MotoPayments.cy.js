import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;
let originalCustomerId;

describe("MOTO card payment flow", () => {
  before("seed global state", function () {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      originalCustomerId = globalState.get("customerId");

      if (
        utils.shouldIncludeConnector(
          globalState.get("connectorId"),
          utils.CONNECTOR_LISTS.INCLUDE.MOTO_PAYMENTS
        )
      ) {
        this.skip();
      }
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  after("restore customerId", () => {
    globalState.set("customerId", originalCustomerId);
    cy.task("setGlobalState", globalState.data);
  });

  it("Create and confirm telephone order card payment", () => {
    const connectorData = getConnectorDetails(
      globalState.get("connectorId")
    )["card_pm"]["No3DSAutoCapture"];
    const data = {
      ...connectorData,
      Request: {
        ...connectorData.Request,
        payment_channel: "telephone_order",
      },
    };

    cy.createConfirmPaymentTest(
      fixtures.createConfirmPaymentBody,
      data,
      "no_three_ds",
      "automatic",
      globalState
    );
  });

  it("Create and confirm mail order card payment", () => {
    const connectorData = getConnectorDetails(
      globalState.get("connectorId")
    )["card_pm"]["No3DSAutoCapture"];
    const data = {
      ...connectorData,
      Request: {
        ...connectorData.Request,
        payment_channel: "mail_order",
      },
    };

    cy.createConfirmPaymentTest(
      fixtures.createConfirmPaymentBody,
      data,
      "no_three_ds",
      "automatic",
      globalState
    );
  });

  it("Create and confirm ecommerce card payment", () => {
    const connectorData = getConnectorDetails(
      globalState.get("connectorId")
    )["card_pm"]["No3DSAutoCapture"];
    const data = {
      ...connectorData,
      Request: {
        ...connectorData.Request,
        payment_channel: "ecommerce",
      },
    };

    cy.createConfirmPaymentTest(
      fixtures.createConfirmPaymentBody,
      data,
      "no_three_ds",
      "automatic",
      globalState
    );
  });

  it("Create and confirm card payment without a payment channel", () => {
    const connectorData = getConnectorDetails(
      globalState.get("connectorId")
    )["card_pm"]["No3DSAutoCapture"];
    const data = {
      ...connectorData,
      Request: { ...connectorData.Request },
    };
    delete data.Request.payment_channel;

    cy.createConfirmPaymentTest(
      fixtures.createConfirmPaymentBody,
      data,
      "no_three_ds",
      "automatic",
      globalState
    );
  });

  it("Create and confirm zero-amount setup mandate with telephone order channel", () => {
    const connectorDetails = getConnectorDetails(
      globalState.get("connectorId")
    )["card_pm"];
    const paymentIntentData = connectorDetails["ZeroAuthPaymentIntent"];
    const confirmData = {
      ...connectorDetails["ZeroAuthConfirmPayment"],
      Request: {
        ...connectorDetails["ZeroAuthConfirmPayment"].Request,
        payment_channel: "telephone_order",
      },
    };

    cy.createPaymentIntentTest(
      fixtures.createPaymentBody,
      paymentIntentData,
      "no_three_ds",
      "automatic",
      globalState
    );
    cy.confirmCallTest(fixtures.confirmBody, confirmData, true, globalState);
  });

  context("Merchant-initiated payment precedence", () => {
    let shouldContinue = true;

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
    });

    it("Create CIT with telephone order channel", () => {
      const connectorData = getConnectorDetails(
        globalState.get("connectorId")
      )["card_pm"]["PaymentMethodIdMandateNo3DSAutoCapture"];
      const data = {
        ...connectorData,
        Request: {
          ...connectorData.Request,
          payment_channel: "telephone_order",
        },
      };

      cy.citForMandatesCallTest(
        fixtures.citConfirmBody,
        data,
        true,
        "automatic",
        "new_mandate",
        globalState
      );

      shouldContinue = utils.should_continue_further(data);
    });

    it("Confirm MIT with PMID and telephone order channel", () => {
      const connectorData = getConnectorDetails(
        globalState.get("connectorId")
      )["card_pm"]["MITAutoCapture"];
      const data = {
        ...connectorData,
        Request: {
          ...connectorData.Request,
          payment_channel: "telephone_order",
        },
      };

      cy.mitUsingPMId(
        fixtures.pmIdConfirmBody,
        data,
        true,
        "automatic",
        globalState
      );
    });
  });
});
