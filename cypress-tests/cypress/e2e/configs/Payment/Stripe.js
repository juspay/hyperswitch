import {
  cardRequiredField,
  connectorDetails as commonConnectorDetails,
  customerAcceptance,
} from "./Commons";
import { getCustomExchange, getIframeRedirectionConfig } from "./Modifiers";

const successfulNo3DSCardDetails = {
  card_number: "378282246310005",
  card_exp_month: "10",
  card_exp_year: "50",
  card_holder_name: "morino",
  card_cvc: "737",
};

const successfulThreeDSTestCardDetails = {
  card_number: "4000002500003155",
  card_exp_month: "10",
  card_exp_year: "50",
  card_holder_name: "morino",
  card_cvc: "737",
};

// The same 3DS test card for the modular payment method service, which takes a
// four digit expiry year.
const pmServiceThreeDSCardDetails = {
  ...successfulThreeDSTestCardDetails,
  card_exp_year: "2050",
};

const externalThreeDSCardDetails = {
  card_number: "4242424242424242",
  card_exp_month: "12",
  card_exp_year: "2030",
  card_holder_name: "Test User",
  card_cvc: "123",
};

const failedNo3DSCardDetails = {
  card_number: "4000000000000002",
  card_exp_month: "01",
  card_exp_year: "35",
  card_holder_name: "joseph Doe",
  card_cvc: "123",
};

const parPositiveCardDetails = {
  card_number: "4242424242424242",
  card_exp_month: "10",
  card_exp_year: "50",
  card_holder_name: "morino",
  card_cvc: "737",
};

const parAmexCardDetails = {
  card_number: "378282246310005",
  card_exp_month: "10",
  card_exp_year: "50",
  card_holder_name: "morino",
  card_cvc: "737",
};

// Cards for the modular payment method service entries below (PmService*),
// which takes a four digit expiry year.
const pmServiceCardDetails = {
  ...parPositiveCardDetails,
  card_exp_year: "2050",
};
const pmServiceMastercardDetails = {
  card_number: "5555555555554444",
  card_exp_month: "10",
  card_exp_year: "2050",
  card_holder_name: "morino",
  card_cvc: "737",
};
// Two more Stripe test cards, for specs that save several cards for one
// customer (the service resolves a repeated card number to the same payment method)
const pmServiceVisaDetails = {
  card_number: "4012888888881881",
  card_exp_month: "10",
  card_exp_year: "2050",
  card_holder_name: "morino",
  card_cvc: "737",
};
const pmServiceVisaDebitDetails = {
  card_number: "4000056655665556",
  card_exp_month: "10",
  card_exp_year: "2050",
  card_holder_name: "morino",
  card_cvc: "737",
};
// A Stripe test card with the standard modular test fields
const pmServiceCardWith = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "10",
  card_exp_year: "2050",
  card_holder_name: "morino",
  card_cvc: "737",
  ...overrides,
});
// Distinct Stripe test cards for specs that save many cards for one customer.
// The service resolves a card number to the payment method saved earlier for
// the merchant (holder name included), so no pool card is used by a spec that
// saves the same number with other fields: keep these apart from the cards
// the named PmService* entries use.
const pmServiceCardPool = [
  "4242424242424242",
  "4012888888881881",
  "4000056655665556",
  "5555555555554444",
  "4000000400000008",
  "5200828282828210",
  "5105105105105100",
  "4000002500000003",
  "4000002760000016",
  "4000004840008001",
].map((number) => pmServiceCardWith(number));
const pmServiceDuplicateCard = pmServiceCardWith("4000002080000001");
const pmServiceDuplicateBilling = {
  address: {
    line1: "1467",
    city: "San Francisco",
    country: "US",
    first_name: "Venkata",
    last_name: "Karthik",
  },
};
const pmServiceBilling = {
  address: {
    line1: "1467 Harrison Street",
    city: "San Francisco",
    state: "California",
    zip: "94122",
    country: "US",
    first_name: "Venkata",
    last_name: "Karthik",
  },
  email: "venkata.karthik@example.com",
};
const pmServiceDeclinedCardDetails = {
  ...failedNo3DSCardDetails,
  card_exp_year: "2035",
};
// What the service returns for a saved card
const pmServiceSavedCard = (details, extra = {}) => ({
  last4_digits: details.card_number.slice(-4),
  expiry_month: details.card_exp_month,
  expiry_year: details.card_exp_year,
  card_holder_name: details.card_holder_name,
  saved_to_locker: true,
  ...extra,
});
// `requestExtra` adds top level request fields (for example billing)
const pmServiceCreate = (
  storageType,
  details,
  extra = {},
  requestExtra = {}
) => ({
  Request: {
    payment_method_type: "card",
    payment_method_subtype: "credit",
    storage_type: storageType,
    payment_method_data: { card: { ...details, ...extra } },
    ...requestExtra,
  },
  Response: {
    status: 200,
    body: {
      payment_method_type: "card",
      storage_type: storageType,
      payment_method_data: { card: pmServiceSavedCard(details, extra) },
    },
  },
});
const pmServiceSessionConfirm = (details, storageType = "persistent") => ({
  Request: {
    payment_method_data: { card: details },
    payment_method_type: "card",
    payment_method_subtype: "credit",
    customer_acceptance: customerAcceptance,
  },
  Response: {
    status: 200,
    body: {
      storage_type: storageType,
      payment_method_data: { card: pmServiceSavedCard(details) },
      associated_payment_methods: [
        { payment_method_token: { type: "payment_method_session_token" } },
      ],
    },
  },
});

// Pay-then-vault: the card is created volatile at confirm whatever the session
// asked for, so only the session token is pinned in the response.
const pmServicePayThenVaultConfirm = (details, withAcceptance = false) => ({
  Request: {
    payment_method_data: { card: details },
    payment_method_type: "card",
    payment_method_subtype: "credit",
    ...(withAcceptance ? { customer_acceptance: customerAcceptance } : {}),
  },
  Response: {
    status: 200,
    body: {
      associated_payment_methods: [
        { payment_method_token: { type: "payment_method_session_token" } },
      ],
    },
  },
});

const singleUseMandateData = {
  customer_acceptance: customerAcceptance,
  mandate_type: {
    single_use: {
      amount: 8000,
      currency: "USD",
    },
  },
};

const multiUseMandateData = {
  customer_acceptance: customerAcceptance,
  mandate_type: {
    multi_use: {
      amount: 8000,
      currency: "USD",
    },
  },
};

const onlineCustomerAcceptance = {
  ...customerAcceptance,
  acceptance_type: "online",
};

const idealBaseRequest = {
  payment_method: "bank_redirect",
  payment_method_type: "ideal",
  payment_method_data: {
    bank_redirect: {
      ideal: {
        bank_name: "ing",
      },
    },
  },
  billing: {
    address: {
      line1: "1467",
      line2: "Harrison Street",
      line3: "Harrison Street",
      city: "San Fransico",
      state: "California",
      zip: "94122",
      country: "NL",
      first_name: "joseph",
      last_name: "Doe",
    },
    phone: {
      number: "9123456789",
      country_code: "+91",
    },
  },
};

const bancontactBaseRequest = {
  payment_method: "bank_redirect",
  payment_method_type: "bancontact_card",
  payment_method_data: {
    bank_redirect: {
      bancontact_card: {},
    },
  },
  billing: {
    email: "joseph.Doe@example.com",
    address: {
      line1: "1467",
      line2: "Harrison Street",
      line3: "Harrison Street",
      city: "San Fransico",
      state: "California",
      zip: "94122",
      country: "BE",
      first_name: "joseph",
      last_name: "Doe",
    },
    phone: {
      number: "9123456789",
      country_code: "+91",
    },
  },
};

const mandateSingleUseFields = {
  currency: "EUR",
  customer_acceptance: customerAcceptance,
  mandate_data: {
    ...singleUseMandateData,
    mandate_type: {
      single_use: {
        ...singleUseMandateData.mandate_type.single_use,
        currency: "EUR",
      },
    },
  },
  setup_future_usage: "off_session",
  payment_type: "new_mandate",
};

const connectorCredential = (connectorIndex) => ({
  value: `connector_${connectorIndex}`,
});

const bankDebitCredentialIndex = {
  Sepa: 5,
  Ach: 1,
  Becs: 4,
  Bacs: 3,
};

const bankDebitConnectorCredential = (paymentMethodType) =>
  connectorCredential(
    bankDebitCredentialIndex[paymentMethodType] ?? bankDebitCredentialIndex.Sepa
  );

const payment_method_data_3ds = {
  card: {
    last4: "3155",
    card_type: "CREDIT",
    card_subtype: "VISA TRADITIONAL",
    card_segment_type: "consumer",
    funding_source: "CREDIT",
    card_network: "Visa",
    card_issuer: "INTL HDQTRS CENTER OWNED",
    card_issuing_country: "UNITED STATES OF AMERICA",
    card_isin: "400000",
    card_extended_bin: null,
    card_exp_month: "10",
    card_exp_year: "50",
    card_holder_name: "morino",
    payment_checks: null,
    authentication_data: null,
    auth_code: null,
  },
  billing: null,
};

const payment_method_data_no3ds = {
  card: {
    last4: "0005",
    card_type: "CREDIT",
    card_subtype: "CORPORATE",
    card_segment_type: null,
    funding_source: null,
    card_network: "AmericanExpress",
    card_issuer: "AMERICAN EXPRESS US CARS",
    card_issuing_country: "UNITED STATES OF AMERICA",
    card_isin: "378282",
    card_extended_bin: null,
    card_exp_month: "10",
    card_exp_year: "50",
    card_holder_name: "morino",
    payment_checks: {
      cvc_check: "pass",
      address_line1_check: "pass",
      address_postal_code_check: "pass",
    },
    authentication_data: null,
    auth_code: null,
  },
  billing: null,
};

// PR #15201/#15231: card_with_no_cvc payment_method_data has no card_cvc field
// at all, so each variant is the matching existing card const with card_cvc
// stripped, rather than a new literal.
const omitCardCvc = (card) => {
  const rest = { ...card };
  delete rest.card_cvc;
  return rest;
};
const noCvcCardDetails = omitCardCvc(externalThreeDSCardDetails);
const noCvcFailCardDetails = omitCardCvc(failedNo3DSCardDetails);
const noCvc3DSCardDetails = omitCardCvc(successfulThreeDSTestCardDetails);

// CVC-check-fail test card; with card_with_no_cvc, Stripe never receives a
// CVC to check, so cvc_check must come back null instead of "fail".
const noCvcCvcCheckFailCardDetails = {
  card_number: "4000000000000101",
  card_exp_month: "12",
  card_exp_year: "2030",
  card_holder_name: "John Doe",
};

// Full nested shape for the 4000000000000101 card via card_with_no_cvc,
// captured live on integ (2026-12-08). cvc_check is null (Stripe never
// received a CVC), unlike the card_cvc path where this card yields "fail".
const payment_method_data_no_cvc_check_fail = {
  card: {
    last4: "0101",
    card_type: "CREDIT",
    card_subtype: "VISA TRADITIONAL",
    card_segment_type: "consumer",
    funding_source: "CREDIT",
    card_network: "Visa",
    card_issuer: "INTL HDQTRS CENTER OWNED",
    card_issuing_country: "UNITED STATES OF AMERICA",
    card_isin: "400000",
    card_extended_bin: null,
    card_exp_month: "12",
    card_exp_year: "2030",
    card_holder_name: "John Doe",
    payment_checks: {
      cvc_check: null,
      address_line1_check: "pass",
      address_postal_code_check: "pass",
    },
    authentication_data: null,
    auth_code: null,
  },
  billing: null,
};

// payment_method_data for noCvcCardDetails (externalThreeDSCardDetails minus
// card_cvc), captured live on integ (2026-12-08). cvc_check is null since no
// CVC was sent at all. Shared by NoCVCAutoCapture and NoCVCManualCapture -
// the connector response is identical regardless of capture_method.
const payment_method_data_no_cvc = {
  card: {
    last4: "4242",
    card_type: "CREDIT",
    card_subtype: null,
    card_segment_type: null,
    funding_source: null,
    card_network: "Visa",
    card_issuer: "STRIPE PAYMENTS UK LIMITED",
    card_issuing_country: "UNITEDKINGDOM",
    card_isin: "424242",
    card_extended_bin: null,
    card_exp_month: "12",
    card_exp_year: "2030",
    card_holder_name: "Test User",
    payment_checks: {
      cvc_check: null,
      address_line1_check: "pass",
      address_postal_code_check: "pass",
    },
    authentication_data: null,
    auth_code: null,
  },
  billing: null,
};

const requiredFields = {
  payment_methods: [
    {
      payment_method: "card",
      payment_method_types: [
        {
          payment_method_type: "credit",
          card_networks: [
            {
              eligible_connectors: ["stripe"],
            },
          ],
          required_fields: cardRequiredField,
        },
      ],
    },
  ],
};

export const connectorDetails = {
  multi_credential_config: {
    specName: ["connectorAgnosticNTID"],
    value: "connector_2",
  },
  card_pm: {
    ...getIframeRedirectionConfig({
      cardDetails: successfulThreeDSTestCardDetails,
    }),
    // Commons' ExternalSurchargeConfirm/ExternalSurchargeManualConfirm default to a
    // generic no-3DS success card (4111111111111111) that isn't this connector's own
    // designated no-3DS success card; use its own card instead. mergeConnectorDetails
    // only fills in a key when it's entirely absent from the connector's own card_pm,
    // so these must be complete objects, not partial overrides.
    ExternalSurchargeConfirm: {
      ExpectSurcharge: { surcharge_percentage: 3 },
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulNo3DSCardDetails },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ExternalSurchargeManualConfirm: {
      ExpectSurcharge: { surcharge_percentage: 3 },
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulNo3DSCardDetails },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    PaymentIntent: {
      Request: {
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          setup_future_usage: "on_session",
        },
      },
    },
    PaymentIntentOffSession: {
      Configs: {
        CONNECTOR_CREDENTIAL: {
          specName: ["connectorAgnosticNTID"],
          value: "connector_2",
        },
      },
      Request: {
        currency: "USD",
        customer_acceptance: null,
        amount: 6000,
        authentication_type: "no_three_ds",
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          setup_future_usage: "off_session",
        },
      },
    },
    SessionToken: {
      Response: {
        status: 200,
        body: {
          session_token: [
            {
              wallet_name: "apple_pay",
              connector: "stripe",
            },
            {
              wallet_name: "google_pay",
              connector: "stripe",
            },
          ],
        },
      },
    },
    PaymentIntentWithShippingCost: {
      Request: {
        currency: "USD",
        shipping_cost: 50,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          shipping_cost: 50,
          amount: 6000,
        },
      },
    },
    PaymentConfirmWithShippingCost: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          shipping_cost: 50,
          amount_received: 6050,
          amount: 6000,
          net_amount: 6050,
        },
      },
    },
    // Modular payment method service: save the 3DS test card in the service, or
    // confirm a payment method session with it, before paying with 3DS (spec
    // 16-ThreeDSManualCapture).
    // Modular payment method service entries: the connector's own test cards
    // for the PM create, payment method session and payment specs.
    // The service keeps the holder and nick name of the first save of a card
    // number on the merchant, so this card is not saved by any other spec.
    PmServiceCard: pmServiceCreate(
      "persistent",
      pmServiceCardWith("4000008260000000"),
      { nick_name: "primary" }
    ),
    PmServiceCardVolatile: pmServiceCreate("volatile", pmServiceCardDetails),
    PmServiceCardNoCvc: (() => {
      const entry = pmServiceCreate("persistent", pmServiceCardDetails);
      delete entry.Request.payment_method_data.card.card_cvc;
      return entry;
    })(),
    // Required card fields only: no holder name, no nick name
    PmServiceCardMinimal: (() => {
      const required = pmServiceCardWith("4000000000000077");
      delete required.card_holder_name;
      const entry = pmServiceCreate("persistent", required);
      entry.Response.body.billing = null;
      entry.Response.body.payment_method_data.card.card_holder_name = null;
      return entry;
    })(),
    PmServiceMastercardVolatileGuest: {
      ...pmServiceCreate("volatile", pmServiceMastercardDetails),
      Configs: { NO_CUSTOMER: true },
    },
    // Saved cards with a billing, one per payment (a card is paid once)
    PmServiceBillingCardA: pmServiceCreate(
      "persistent",
      pmServiceCardDetails,
      {},
      { billing: pmServiceBilling }
    ),
    PmServiceBillingCardB: pmServiceCreate(
      "persistent",
      pmServiceMastercardDetails,
      {},
      { billing: pmServiceBilling }
    ),
    PmServiceBillingCardC: pmServiceCreate(
      "persistent",
      pmServiceVisaDetails,
      {},
      { billing: pmServiceBilling }
    ),
    PmServiceBillingCardD: pmServiceCreate(
      "persistent",
      pmServiceVisaDebitDetails,
      {},
      { billing: pmServiceBilling }
    ),
    // PM create field variations (spec 59), one card each so a card is not
    // resolved to a payment method saved earlier for the customer
    PmServiceCardNoBilling: (() => {
      const entry = pmServiceCreate(
        "persistent",
        pmServiceCardWith("6011111111111117")
      );
      entry.Response.body.billing = null;
      return entry;
    })(),
    PmServiceCardPartialBilling: (() => {
      const partialBilling = {
        address: { city: "San Francisco", country: "US" },
      };
      const entry = pmServiceCreate(
        "persistent",
        pmServiceCardWith("6011000990139424"),
        {},
        { billing: partialBilling }
      );
      entry.Response.body.billing = {
        address: { ...partialBilling.address, line1: null, zip: null },
      };
      return entry;
    })(),
    PmServiceCardNetworkTokenization: pmServiceCreate(
      "persistent",
      pmServiceCardWith("6011981111111113"),
      { nick_name: "nt-card" },
      { network_tokenization: { enable: "Enable" } }
    ),
    PmServiceCardNoHolderName: (() => {
      const details = pmServiceCardWith("3566002020360505");
      delete details.card_holder_name;
      const entry = pmServiceCreate("persistent", details);
      entry.Response.body.payment_method_data.card.card_holder_name = null;
      return entry;
    })(),
    PmServiceCardNoCvcNoHolderName: (() => {
      const details = pmServiceCardWith("378282246310005");
      delete details.card_holder_name;
      delete details.card_cvc;
      const entry = pmServiceCreate("persistent", details);
      entry.Response.body.payment_method_data.card.card_holder_name = null;
      return entry;
    })(),
    PmServiceCardNickNameWithoutHolderName: (() => {
      const details = pmServiceCardWith("4000003920000003");
      delete details.card_holder_name;
      const entry = pmServiceCreate("persistent", details, {
        nick_name: "primary",
      });
      entry.Response.body.payment_method_data.card.card_holder_name = null;
      return entry;
    })(),
    PmServiceCardEmptyHolderName: pmServiceCreate(
      "persistent",
      pmServiceCardWith("3056930009020004", { card_holder_name: "" })
    ),
    // Payment method session confirm and off-session MIT (spec 63)
    PmServiceMitSource: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4000005780000007")),
      Configs: { SAVE_AS: "mitPaymentMethodId" },
    },
    PmServiceMitSourceToDelete: {
      ...pmServiceCreate("persistent", pmServiceMastercardDetails),
      Configs: { SAVE_AS: "deletedMitPaymentMethodId" },
    },
    PmServiceOtherCustomersPm: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4000007520000008")),
      Configs: { SAVE_AS: "otherCustomersPmId" },
    },
    // No customer_acceptance: the card is kept as volatile
    PmServiceMastercardSessionConfirmWithoutAcceptance: (() => {
      const entry = pmServiceSessionConfirm(
        pmServiceMastercardDetails,
        "volatile"
      );
      delete entry.Request.customer_acceptance;
      return entry;
    })(),
    // Paying with a saved non-card payment method by its id as the payment token
    // (spec 64). What happens depends on the connector's payment methods: Stripe
    // takes a saved ACH debit to the connector, which fails it (seen on integ,
    // 2026-12-30: payment_method_invalid_parameter_testmode; an earlier run got
    // parameter_missing for the missing account holder name), and has no
    // Bancontact route configured here.
    PmServicePaymentWithAchToken: {
      Request: {
        amount: 200,
        currency: "USD",
        confirm: true,
        capture_method: "automatic",
        authentication_type: "no_three_ds",
        billing: pmServiceBilling,
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          payment_method: "bank_debit",
          error_code: "payment_method_invalid_parameter_testmode",
        },
      },
      Configs: { PAYMENT_TOKEN_KEY: "achPayablePaymentMethodId" },
    },
    // Responses that differ from the generic modular entries, for specs that keep
    // the request of the shared entry and take the response from the connector.
    //
    // Spec 48 (MIT with limited card data, flag on): the request gets past the
    // flag check and the router refuses it, because Stripe has no card-only MIT
    // (seen on integ, 2026-12-30). The generic entry expects a 501 from a
    // connector that is asked and answers "not implemented".
    PmServiceMitLimitedCardEnabled: {
      Response: {
        status: 400,
        body: {
          error: {
            code: "IR_19",
            message: "Payment method type not supported",
          },
        },
      },
    },
    // Spec 15: a zero-auth CIT without billing, without browser_info or without
    // setup_future_usage. Stripe sets the card up without them (the legacy
    // zero-auth requests above send none of the three and succeed), so these
    // are accepted. The generic entries expect the rejections of a connector
    // that requires the fields.
    PmServiceZeroAuthFieldOptional: {
      Response: {
        status: 200,
        body: { status: "succeeded", amount: 0 },
      },
    },
    PmServicePaymentWithBancontactToken: {
      Request: {
        amount: 200,
        currency: "USD",
        confirm: true,
        capture_method: "automatic",
        authentication_type: "no_three_ds",
        billing: pmServiceBilling,
      },
      Response: {
        status: 400,
        body: {
          error: {
            code: "IR_39",
            message:
              "No eligible connector was found for the current payment method configuration",
          },
        },
      },
      Configs: { PAYMENT_TOKEN_KEY: "bancontactPayablePaymentMethodId" },
    },
    // Pay-then-vault promotion and vault-then-pay (spec 65), each on its own card
    // because the spec saves them all for one customer.
    PmServicePayThenVaultWithAcceptance: pmServicePayThenVaultConfirm(
      pmServiceCardPool[0],
      true
    ),
    PmServicePayThenVaultWithoutAcceptance: pmServicePayThenVaultConfirm(
      pmServiceCardPool[1]
    ),
    PmServicePayThenVaultAcceptanceOnSessionOnly: pmServicePayThenVaultConfirm(
      pmServiceCardPool[2],
      true
    ),
    PmServicePayThenVaultAcceptanceOnPaymentOnly: pmServicePayThenVaultConfirm(
      pmServiceCardPool[3]
    ),
    PmServicePayThenVaultForManualCapture: pmServicePayThenVaultConfirm(
      pmServiceCardPool[4]
    ),
    PmServicePayThenVaultRestored: pmServicePayThenVaultConfirm(
      pmServiceCardPool[5],
      true
    ),
    PmServiceVaultThenPayWithAcceptance: pmServiceSessionConfirm(
      pmServiceCardPool[6]
    ),
    PmServiceVaultThenPayWithoutAcceptance: (() => {
      const entry = pmServiceSessionConfirm(pmServiceCardPool[7], "volatile");
      delete entry.Request.customer_acceptance;
      return entry;
    })(),
    // Duplicate card handling (spec 61): one card, and one customer, through the
    // whole chain; the entries pass payment method ids on through global state.
    // The chain changes the holder and nick name saved for the card, so no other
    // spec saves this card.
    PmServiceDuplicateFirst: {
      ...pmServiceCreate("persistent", pmServiceDuplicateCard),
      Configs: { SAVE_AS: "duplicatePmId" },
    },
    PmServiceDuplicateSame: {
      ...pmServiceCreate("persistent", pmServiceDuplicateCard),
      Configs: { SAME_PM_AS: "duplicatePmId" },
    },
    PmServiceDuplicateWithoutCvc: (() => {
      const details = { ...pmServiceDuplicateCard };
      delete details.card_cvc;
      return {
        ...pmServiceCreate("persistent", details),
        Configs: { SAME_PM_AS: "duplicatePmId" },
      };
    })(),
    // A changed holder name and nick name on a duplicate create keep the PM id
    // and replace the saved ones.
    PmServiceDuplicateUpdatedHolderAndNickName: {
      ...pmServiceCreate("persistent", pmServiceDuplicateCard, {
        card_holder_name: "Updated Holder",
        nick_name: "updated-nickname",
      }),
      Configs: { SAME_PM_AS: "duplicatePmId" },
    },
    // Billing sent on a duplicate-create resolve is not echoed back, and the
    // nick name saved by the update above is kept.
    PmServiceDuplicateWithBilling: (() => {
      const entry = pmServiceCreate(
        "persistent",
        pmServiceDuplicateCard,
        {},
        { billing: pmServiceDuplicateBilling }
      );
      entry.Response.body.billing = null;
      entry.Response.body.payment_method_data.card.nick_name =
        "updated-nickname";
      return { ...entry, Configs: { SAME_PM_AS: "duplicatePmId" } };
    })(),
    // Once the payment method was paid with it is active, so a duplicate create
    // resolves to it unchanged: the holder name is not updated and the response
    // echoes the billing sent with this request without storing it.
    PmServiceDuplicateAfterPayment: (() => {
      const entry = pmServiceCreate(
        "persistent",
        pmServiceDuplicateCard,
        { card_holder_name: "Post Payment Holder" },
        { billing: pmServiceDuplicateBilling }
      );
      entry.Response.body.billing = pmServiceDuplicateBilling;
      entry.Response.body.payment_method_data.card = {
        last4_digits: pmServiceDuplicateCard.card_number.slice(-4),
        card_holder_name: pmServiceDuplicateCard.card_holder_name,
      };
      return { ...entry, Configs: { SAME_PM_AS: "duplicatePmId" } };
    })(),
    PmServiceDuplicateDistinctCard: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4000002460000001")),
      Configs: { DIFFERENT_PM_FROM: "duplicatePmId" },
    },
    // After a soft delete, the same card yields a fresh payment method
    PmServiceDuplicateRecreatedAfterDelete: {
      ...pmServiceCreate("persistent", pmServiceDuplicateCard),
      Configs: { DIFFERENT_PM_FROM: "duplicatePmId", SAVE_AS: "recreatedPmId" },
    },
    PmServiceDuplicateResolvesToRecreated: {
      ...pmServiceCreate("persistent", pmServiceDuplicateCard),
      Configs: { SAME_PM_AS: "recreatedPmId" },
    },
    PmServiceDuplicateRecreatedAgain: {
      ...pmServiceCreate("persistent", pmServiceDuplicateCard),
      Configs: { DIFFERENT_PM_FROM: "recreatedPmId", SAVE_AS: "recreatedPmId" },
    },
    PmServiceDuplicateOtherCustomer: {
      ...pmServiceCreate("persistent", pmServiceDuplicateCard),
      Configs: { DIFFERENT_PM_FROM: "recreatedPmId" },
    },
    // PM create request variations that are still paid (spec 60). The service
    // stores the expiry as sent, so the two that send an odd expiry use cards
    // no other spec saves.
    PmServiceCardTwoDigitExpiryYear: pmServiceCreate(
      "persistent",
      pmServiceCardWith("6200000000000005", { card_exp_year: "30" })
    ),
    PmServiceCardSubtypeOmitted: (() => {
      const entry = pmServiceCreate(
        "persistent",
        pmServiceCardWith("2223003122003222")
      );
      delete entry.Request.payment_method_subtype;
      return entry;
    })(),
    PmServiceCardSubtypeDebit: (() => {
      const entry = pmServiceCreate(
        "persistent",
        pmServiceCardWith("4000002760000016")
      );
      entry.Request.payment_method_subtype = "debit";
      return entry;
    })(),
    PmServiceCardFourDigitCvc: pmServiceCreate(
      "persistent",
      pmServiceCardWith("371449635398431", { card_cvc: "1234" })
    ),
    PmServiceCardNumberWithSpaces: (() => {
      const entry = pmServiceCreate(
        "persistent",
        pmServiceCardWith("4242424242424242")
      );
      entry.Request.payment_method_data.card.card_number =
        "4242 4242 4242 4242";
      return entry;
    })(),
    PmServiceCardExpiryMonthSingleDigit: pmServiceCreate(
      "persistent",
      pmServiceCardWith("36227206271667", { card_exp_month: "1" })
    ),
    // Stripe accepts a payment whose billing is partial or missing, unlike a
    // connector that needs a full address (spec 59 billing grid)
    PmServiceRequiresFullBilling: false,
    // Distinct cards for the saved card billing grid (spec 59)
    PmServiceCardPool: pmServiceCardPool,
    // Spec 72: one saved card per override scope. The credit scope and the
    // debit scopes need debit cards (Visa and Mastercard debit); the on session
    // scenario reuses the Mastercard debit card, whose earlier credit scope
    // payment stored nothing for it.
    PmServiceOverrideWalletScope: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4242424242424242")),
      Configs: { SAVE_AS: "overrideWalletPmId" },
    },
    PmServiceOverrideCreditScope: {
      ...pmServiceCreate("persistent", pmServiceCardWith("5200828282828210")),
      Configs: { SAVE_AS: "overrideCreditPmId" },
    },
    PmServiceOverrideDebitScope: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4000056655665556")),
      Configs: { SAVE_AS: "overrideDebitPmId" },
    },
    PmServiceOverrideExplicitOnSession: {
      ...pmServiceCreate("persistent", pmServiceCardWith("5200828282828210")),
      Configs: { SAVE_AS: "overrideOnSessionPmId" },
    },
    PmServiceOverridePaidBeforeOverride: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4012888888881881")),
      Configs: { SAVE_AS: "overrideLatePmId" },
    },
    // Spec 71: saved Visa cards that are paid once, then reused off session
    PmServiceMitOverrideOff: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4242424242424242")),
      Configs: { SAVE_AS: "mitOverrideOffPmId" },
    },
    PmServiceMitOverrideOn: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4000056655665556")),
      Configs: { SAVE_AS: "mitOverrideOnPmId" },
    },
    PmServiceMitOverrideRestored: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4012888888881881")),
      Configs: { SAVE_AS: "mitOverrideRestoredPmId" },
    },
    // Spec 70: a fingerprinted card that is saved, paid and read back
    PmServiceFingerprintPaidCard: {
      ...pmServiceCreate("persistent", pmServiceCardWith("4000007020000003")),
      Configs: { SAVE_AS: "fpPaidPmId", FINGERPRINT_SAVE_AS: "fpPaid" },
    },
    // Spec 68: billing (full / partial / none) crossed with storage. A
    // persistent entry carries customer_acceptance, a volatile one does not.
    PmServiceMatrixBillingFullPersistent: pmServicePayThenVaultConfirm(
      pmServiceCardWith("4000006160000005", {
        billing: {
          address: {
            line1: "1027 Sunset Dr",
            city: "Toronto",
            state: "ON",
            zip: "M5H2N2",
            country: "CA",
            first_name: "Joseph",
            last_name: "Doe",
          },
        },
      }),
      true
    ),
    PmServiceMatrixBillingPartialPersistent: pmServicePayThenVaultConfirm(
      pmServiceCardWith("4000004420000006", {
        billing: { address: { country: "CA", zip: "M5H2N2" } },
      }),
      true
    ),
    PmServiceMatrixBillingNonePersistent: pmServicePayThenVaultConfirm(
      pmServiceCardWith("4000002030000002"),
      true
    ),
    PmServiceMatrixBillingFullVolatile: pmServicePayThenVaultConfirm(
      pmServiceCardWith("4000003480000005", {
        billing: {
          address: {
            line1: "1027 Sunset Dr",
            city: "Toronto",
            state: "ON",
            zip: "M5H2N2",
            country: "CA",
            first_name: "Joseph",
            last_name: "Doe",
          },
        },
      })
    ),
    PmServiceMatrixBillingPartialVolatile: pmServicePayThenVaultConfirm(
      pmServiceCardWith("4000003000000030", {
        billing: { address: { country: "CA", zip: "M5H2N2" } },
      })
    ),
    PmServiceMatrixBillingNoneVolatile: pmServicePayThenVaultConfirm(
      pmServiceCardWith("4000003440000004")
    ),
    // Spec 67: the player's second saved card (Singapore Visa)
    // (volatile at session confirm: the deposit's consent promotes it)
    PmServicePlayerSecondCard: pmServiceSessionConfirm(
      pmServiceCardWith("4000007020000003"),
      "volatile"
    ),
    // Spec 66: volatile cards that are paid. Each number is saved by this
    // spec only, so the service returns the holder, nick name and expiry sent.
    PmServiceVolatileLifecycle: {
      ...pmServiceCreate("volatile", pmServiceCardWith("4000003720000278")),
      Configs: { SAVE_AS: "volatileLifecyclePmId" },
    },
    PmServiceVolatileMandate: {
      ...pmServiceCreate("volatile", pmServiceCardWith("4000003800000008")),
      Configs: { SAVE_AS: "volatileMandatePmId" },
    },
    PmServiceVolatileHolderAndNickName: pmServiceCreate(
      "volatile",
      pmServiceCardWith("4000005280000002"),
      { nick_name: "my card" }
    ),
    PmServiceVolatileDebitSubtype: pmServiceCreate(
      "volatile",
      pmServiceCardWith("4000007240000007"),
      {},
      { payment_method_subtype: "debit" }
    ),
    PmServiceVolatileForSecondPayment: {
      ...pmServiceCreate("volatile", pmServiceCardWith("4000000560000004")),
      Configs: { SAVE_AS: "volatileTwicePmId" },
    },
    PmServiceVolatileNoCvcForPayment: (() => {
      const entry = pmServiceCreate(
        "volatile",
        pmServiceCardWith("4000007560000009")
      );
      delete entry.Request.payment_method_data.card.card_cvc;
      return { ...entry, Configs: { SAVE_AS: "volatileNoCvcPmId" } };
    })(),
    PmServiceSessionConfirm: pmServiceSessionConfirm(pmServiceCardDetails),
    PmServiceSessionConfirmVolatile: pmServiceSessionConfirm(
      pmServiceCardDetails,
      "volatile"
    ),
    PmServiceMastercard: pmServiceCreate(
      "persistent",
      pmServiceMastercardDetails
    ),
    PmServiceMastercardVolatile: pmServiceCreate(
      "volatile",
      pmServiceMastercardDetails
    ),
    PmServiceMastercardSessionConfirm: pmServiceSessionConfirm(
      pmServiceMastercardDetails
    ),
    // saves fine; the connector declines when it is paid
    PmServiceDeclinedCard: pmServiceCreate(
      "persistent",
      pmServiceDeclinedCardDetails
    ),
    PmServiceThreeDSCard: {
      Request: {
        payment_method_type: "card",
        payment_method_subtype: "credit",
        storage_type: "persistent",
        payment_method_data: {
          card: {
            ...pmServiceThreeDSCardDetails,
            nick_name: "3ds-challenge-card",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          payment_method_type: "card",
          storage_type: "persistent",
          payment_method_data: {
            card: {
              last4_digits: "3155",
              expiry_month: "10",
              expiry_year: "2050",
              card_holder_name: "morino",
              nick_name: "3ds-challenge-card",
              saved_to_locker: true,
            },
          },
        },
      },
    },
    PmServiceThreeDSSessionConfirm: {
      Request: {
        payment_method_data: { card: pmServiceThreeDSCardDetails },
        payment_method_type: "card",
        payment_method_subtype: "credit",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          storage_type: "persistent",
          payment_method_data: {
            card: {
              last4_digits: "3155",
              expiry_month: "10",
              expiry_year: "2050",
              card_holder_name: "morino",
              saved_to_locker: true,
            },
          },
          associated_payment_methods: [
            { payment_method_token: { type: "payment_method_session_token" } },
          ],
        },
      },
    },
    "3DSManualCapture": {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
          setup_future_usage: "on_session",
          payment_method_data: payment_method_data_3ds,
        },
      },
    },

    "3DSAutoCapture": {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
          setup_future_usage: "on_session",
          payment_method_data: payment_method_data_3ds,
        },
      },
    },
    No3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
          payment_method: "card",
          attempt_count: 1,
          payment_method_data: payment_method_data_no3ds,
        },
      },
    },
    No3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method: "card",
          attempt_count: 1,
          payment_method_data: payment_method_data_no3ds,
        },
      },
    },
    // PR #15201/#15231: card_with_no_cvc support. Verified live on integ
    // (2026-12-08): succeeded, and the CVC-check-fail card (4000000000000101)
    // comes back with cvc_check null instead of fail, proving Stripe never
    // received a CVC.
    NoCVCAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: noCvcCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method_data: payment_method_data_no_cvc,
        },
      },
    },
    NoCVCManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: noCvcCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
          payment_method_data: payment_method_data_no_cvc,
        },
      },
    },
    NoCVCCapture: {
      Request: {
        amount_to_capture: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          amount: 6000,
          amount_capturable: 0,
          amount_received: 6000,
        },
      },
    },
    NoCVCCvcCheckFailAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: noCvcCvcCheckFailCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method_data: payment_method_data_no_cvc_check_fail,
        },
      },
    },
    NoCVCFailPayment: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: noCvcFailCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "card_declined",
          error_message:
            "message - Your card was declined., decline_code - generic_decline",
        },
      },
    },
    NoCVC3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: noCvc3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    // card_cvc is ignored outright when payment_method_data uses
    // card_with_no_cvc - verified live, Stripe never receives it.
    NoCVCExtraCvcFieldIgnored: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: {
            ...noCvcCardDetails,
            card_cvc: "999",
          },
        },
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    NoCVCSaveCardUseAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: noCvcCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    NoCVCZeroAuthMandate: {
      Request: {
        amount: 0,
        payment_method: "card",
        payment_method_data: {
          card_with_no_cvc: noCvcCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        setup_future_usage: "off_session",
        payment_type: "setup_mandate",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    PARPositiveNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: parPositiveCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_account_reference: "dynamic_par",
        },
      },
    },
    PARNegativeNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: parAmexCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          // Stripe now returns a payment_account_reference for Amex cards as
          // well (connector-side behaviour change), so this scenario also
          // verifies that the PAR is populated.
          payment_account_reference: "dynamic_par",
        },
      },
    },
    L2L3Data: {
      // Stripe L2/L3 data: Level 2 (tax/shipping) and Level 3 (line items) for payment processing
      // Amount must equal sum of order_details excluding shipping_cost
      Request: {
        currency: "USD",
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        // amount must equal sum of order_details line items only (excluding shipping_cost)
        amount: 6000,
        order_tax_amount: null,
        shipping_cost: 1000,
        shipping: {
          address: {
            city: "SANTA MARIA",
            country: "US",
            line1: "ewwe",
            line2: "wer",
            zip: "123342",
            state: "we",
            first_name: "were",
            last_name: "wer",
            // Merchant origin for tax/shipping calculation; null when not location-dependent
            origin_zip: null,
          },
        },
        merchant_order_reference_id: "stripe-l2l3-order-reference",
        // Single item design prevents amount_details accumulation during test retries
        order_details: [
          {
            product_name: "Test Product Bundle",
            quantity: 1,
            amount: 6000,
            requires_shipping: true,
          },
        ],
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          // Confirm endpoint returns only status; L2/L3 data verified via retrieve response
          status: "succeeded",
        },
      },
    },
    L2L3DataRetrieve: {
      Request: {},
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          shipping_cost: 1000,
          merchant_order_reference_id: "stripe-l2l3-order-reference",
          order_details: [
            {
              product_name: "Test Product Bundle",
              quantity: 1,
              amount: 6000,
              requires_shipping: true,
            },
          ],
          shipping: {
            address: {
              line1: "ewwe",
              line2: "wer",
              city: "SANTA MARIA",
              state: "we",
              zip: "123342",
              country: "US",
              first_name: "were",
              last_name: "wer",
            },
          },
        },
      },
    },
    No3DSFailPayment: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: failedNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "card_declined",
          error_message:
            "message - Your card was declined., decline_code - generic_decline",
        },
      },
    },
    Capture: {
      Request: {
        amount_to_capture: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          amount: 6000,
          amount_capturable: 0,
          amount_received: 6000,
        },
      },
    },
    PartialCapture: {
      Request: {
        amount_to_capture: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "partially_captured",
          amount: 6000,
          amount_capturable: 0,
          amount_received: 2000,
        },
      },
    },
    Void: {
      Request: {},
      Response: {
        status: 200,
        body: {
          status: "cancelled",
        },
      },
    },
    Refund: {
      Request: {
        amount: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    manualPaymentRefund: {
      Request: {
        amount: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    manualPaymentPartialRefund: {
      Request: {
        amount: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    PartialRefund: {
      Request: {
        amount: 2000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SyncRefund: {
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SyncRefundScheduled: {
      Response: {
        status: 200,
        body: {
          status: "pending",
        },
      },
    },
    // IncrementalAuth: { // commenting out due to credentials issue
    //   Request: {
    //     amount: 8000,
    //   },
    //   Response: {
    //     status: 200,
    //     body: {
    //       status: "requires_capture",
    //       amount: 8000,
    //       amount_capturable: 8000,
    //       amount_received: null,
    //       incremental_authorizations: [
    //         {
    //           amount: 8000,
    //           previously_authorized_amount: 6000,
    //           status: "requires_capture",
    //         },
    //       ],
    //     },
    //   },
    // },
    MandateSingleUse3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: singleUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    MandateSingleUse3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: singleUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    MandateSingleUseNo3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: singleUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    MandateSingleUseNo3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: singleUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MandateMultiUseNo3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    MandateMultiUseNo3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MandateMultiUse3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MandateMultiUse3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: multiUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    MITAutoCapture: getCustomExchange({
      Configs: {
        CONNECTOR_CREDENTIAL: {
          specName: ["connectorAgnosticNTID"],
          value: "connector_2",
        },
      },
      ...commonConnectorDetails.card_pm.MITAutoCapture,
    }),
    MITAutoCaptureWithCustomerAcceptance: getCustomExchange({
      Configs: {
        CONNECTOR_CREDENTIAL: {
          specName: ["connectorAgnosticNTID"],
          value: "connector_2",
        },
      },
      ...commonConnectorDetails.card_pm.MITAutoCaptureWithCustomerAcceptance,
    }),
    // MIT payment with `error_on_requires_action` passed through
    // connector_metadata. With a no-3DS saved card the payment succeeds
    // normally; the flag only changes behaviour when the card would
    // otherwise return `requires_action` (fail outright instead).
    MITAutoCaptureWithErrorOnRequiresAction: {
      Request: {
        amount: 6000,
        connector_metadata: {
          stripe: {
            error_on_requires_action: true,
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
      // the MIT carries no billing, so the retrieve has none to check
      Configs: {
        skipBillingAssertion: true,
      },
    },
    MITManualCapture: {
      Request: { amount: 6000 },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    ZeroAuthMandate: {
      Request: {
        amount: 0,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: singleUseMandateData,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ZeroAuthPaymentIntent: {
      Request: {
        amount: 0,
        setup_future_usage: "off_session",
        currency: "USD",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          setup_future_usage: "off_session",
        },
      },
    },
    ZeroAuthConfirmPayment: {
      Request: {
        amount: 0,
        payment_type: "setup_mandate",
        payment_method: "card",
        payment_method_type: "credit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          setup_future_usage: "off_session",
        },
      },
    },
    SaveCardUseNo3DSAutoCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        setup_future_usage: "on_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUseNo3DSManualCapture: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        setup_future_usage: "on_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    PaymentMethodIdMandateNo3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUseNo3DSAutoCaptureOffSession: {
      Configs: {
        CONNECTOR_CREDENTIAL: {
          specName: ["connectorAgnosticNTID"],
          value: "connector_2",
        },
      },
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardUse3DSAutoCaptureOffSession: {
      Configs: {
        CONNECTOR_CREDENTIAL: {
          specName: ["connectorAgnosticNTID"],
          value: "connector_2",
        },
      },
      Request: {
        payment_method: "card",
        payment_method_type: "debit",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    SaveCardUseNo3DSManualCaptureOffSession: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    SaveCardConfirmAutoCaptureOffSession: {
      Configs: {
        CONNECTOR_CREDENTIAL: {
          specName: ["connectorAgnosticNTID"],
          value: "connector_2",
        },
      },
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    SaveCardConfirmManualCaptureOffSession: {
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    SaveCardConfirmAutoCaptureOffSessionWithoutBilling: {
      Request: {
        setup_future_usage: "off_session",
        billing: null,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    PaymentMethodIdMandateNo3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
        },
      },
    },
    PaymentMethodIdMandate3DSAutoCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        currency: "USD",
        mandate_data: null,
        authentication_type: "three_ds",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    PaymentMethodIdMandate3DSManualCapture: {
      Request: {
        amount: 6000,
        payment_method: "card",
        payment_method_data: {
          card: successfulThreeDSTestCardDetails,
        },
        mandate_data: null,
        authentication_type: "three_ds",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    ManualRetryPaymentDisabled: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 400,
        body: {
          type: "invalid_request",
          message:
            "You cannot confirm this payment because it has status failed, you can enable `manual_retry` in profile to try this payment again",
          code: "IR_16",
        },
      },
    },
    ManualRetryPaymentEnabled: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          payment_method: "card",
          attempt_count: 2,
        },
      },
    },
    ManualRetryPaymentCutoffExpired: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 400,
        body: {
          type: "invalid_request",
          message:
            "You cannot confirm this payment using `manual_retry` because the allowed duration has expired",
          code: "IR_16",
        },
      },
    },
    PollConfig: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: {
            card_number: "4000000000003220",
            card_exp_month: "10",
            card_exp_year: "27",
            card_holder_name: "John Doe",
            card_cvc: "737",
          },
        },
        authentication_type: "three_ds",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
          authentication_type: "three_ds",
        },
      },
    },
    PollConfigNotFound: {
      Response: {
        status: 404,
        body: {
          error: {
            type: "invalid_request",
            message: "Poll does not exist in our records",
            code: "HE_02",
          },
        },
      },
    },
    PollConfigInvalidPollId: {
      Response: {
        status: 404,
        body: {
          error: {
            type: "invalid_request",
            message: "Poll does not exist in our records",
            code: "HE_02",
          },
        },
      },
    },
    PollConfigUnauthorized: {
      Response: {
        status: 401,
        body: {
          error: {
            type: "invalid_request",
            message: "API key not provided or invalid API key used",
            code: "IR_01",
          },
        },
      },
    },
    external_three_ds: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: externalThreeDSCardDetails,
        },
        authentication_type: "three_ds",
        request_external_three_ds_authentication: true,
        three_ds_data: {
          authentication_cryptogram: {
            cavv: {
              authentication_cryptogram: "3q2+78r+ur7erb7vyv66vv////8=",
            },
          },
          ds_trans_id: "c4e59ceb-a382-4d6a-bc87-385d591fa09d",
          version: "2.1.0",
          eci: "05",
          transaction_status: "Y",
          exemption_indicator: "low_value",
        },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          authentication_type: "three_ds",
        },
      },
    },
    PaymentIntentWithBillingDescriptor: {
      Request: {
        currency: "USD",
        amount: 6540,
        authentication_type: "no_three_ds",
        capture_method: "automatic",
        billing_descriptor: {
          statement_descriptor: "QA-BillingDesc",
          statement_descriptor_suffix: "SUFFIX1",
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    PaymentConfirmWithBillingDescriptor: {
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulNo3DSCardDetails },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    RequiresCVVPaymentIntent: {
      Request: {
        currency: "USD",
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    RequiresCVVOnSession: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        customer_acceptance: customerAcceptance,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    RequiresCVVOffSessionMandate: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
        setup_future_usage: "off_session",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    RequiresCVVListPMOnSession: {
      Response: { status: 200, body: { requires_cvv: true } },
    },
    RequiresCVVListPMOffSession: {
      Response: { status: 200, body: { requires_cvv: false } },
    },
    RequiresCVVFalsePaymentIntent: {
      Request: {
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    RequiresCVVFalseSavedCardWithoutCVV: {
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    RequiresCVVSavedCardWithCVV: {
      Request: {
        card_cvc: "737",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    RequiresCVVSavedCardWithoutCVV: {
      Request: {
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    RequiresCVVInvalidCVVShort: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: {
            card_number: "4242424242424242",
            card_exp_month: "12",
            card_exp_year: "2030",
            card_holder_name: "Test User",
            card_cvc: "12",
          },
        },
        currency: "USD",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            code: "IR_16",
            message: "Invalid card_cvc length",
          },
        },
      },
    },
    RequiresCVVInvalidCVVLong: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: {
            card_number: "4242424242424242",
            card_exp_month: "12",
            card_exp_year: "2030",
            card_holder_name: "Test User",
            card_cvc: "12345",
          },
        },
        currency: "USD",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            code: "IR_16",
            message: "Invalid card_cvc length",
          },
        },
      },
    },
    RequiresCVVInvalidCVVNonNumeric: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: {
            card_number: "4242424242424242",
            card_exp_month: "12",
            card_exp_year: "2030",
            card_holder_name: "Test User",
            card_cvc: "abc",
          },
        },
        currency: "USD",
        customer_acceptance: customerAcceptance,
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            code: "IR_07",
            message: "Invalid value provided: card_cvc",
          },
        },
      },
    },
    PartnerMerchantIdentifier: {
      Request: {
        currency: "USD",
        customer_acceptance: null,
        setup_future_usage: "on_session",
        billing: {
          address: {
            line1: "1467",
            line2: "Harrison Street",
            line3: "Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "joseph",
            last_name: "Doe",
          },
        },
        partner_merchant_identifier_details: {
          partner_details: {
            name: "TestPartner",
            version: "1.0.0",
            integrator: "TestIntegrator123",
          },
          merchant_details: {
            name: "TestMerchantApp",
            version: "2.0.0",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
          partner_merchant_identifier_details: {
            partner_details: {
              name: "TestPartner",
              version: "1.0.0",
              integrator: "TestIntegrator123",
            },
            merchant_details: {
              name: "TestMerchantApp",
              version: "2.0.0",
            },
          },
        },
      },
    },
    PartnerMerchantIdentifierConfirm: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    // Stripe-specific connector_metadata flag: with a no-3DS card the payment
    // succeeds normally regardless of this flag, since it only changes
    // behaviour when the card would otherwise return `requires_action`.
    ConnectorTestingData: {
      Request: {
        currency: "USD",
        connector_metadata: {
          stripe: {
            error_on_requires_action: true,
          },
        },
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    ConnectorTestingDataConfirm: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        connector_metadata: {
          stripe: {
            error_on_requires_action: true,
          },
        },
        customer_acceptance: null,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    ClientSessionInvalidConfirm:
      commonConnectorDetails.card_pm.ClientSessionInvalidConfirm,
    PaymentIntentWithFeatureMetadata: {
      Request: {
        currency: "USD",
        amount: 6540,
        feature_metadata: {
          search_tags: ["qa-test", "feature-metadata-test", "automated"],
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    PaymentWithFeatureMetadata: {
      Request: {
        currency: "USD",
        amount: 6540,
        feature_metadata: {
          search_tags: ["qa-test", "feature-metadata-test"],
        },
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        customer_acceptance: null,
        setup_future_usage: "on_session",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    // Stripe doesn't mandate payment_method_data.billing for a standard
    // (non-mandate) card payment, so the payment succeeds whether or not
    // use_billing_as_payment_method_billing is enabled.
    UseBillingAsPaymentMethodBilling: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    UseBillingAsPaymentMethodBillingDisabled: {
      Request: {
        payment_method: "card",
        payment_method_data: {
          card: successfulNo3DSCardDetails,
        },
        currency: "USD",
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    },
    BlockImplicitCustomerCreationAllowed: {
      Request: {
        currency: "USD",
        amount: 6500,
        email: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    },
    BlockImplicitCustomerCreationBlocked: {
      Request: {
        currency: "USD",
        amount: 6500,
        email: null,
      },
      Response: {
        status: 404,
        body: {
          error: {
            type: "invalid_request",
            code: "HE_02",
            message: "Customer does not exist in our records",
          },
        },
      },
    },
  },
  bank_transfer_pm: {
    Ach: {
      Request: {
        amount: 333,
        payment_method: "bank_transfer",
        payment_method_type: "ach",
        billing: {
          address: {
            zip: "560095",
            country: "US",
            first_name: "akshakaya N",
            last_name: "sss",
            line1: "Fasdf",
            line2: "Fasdf",
            city: "Fasdf",
          },
          email: "johndoe@mail.com",
        },
        payment_method_data: {
          bank_transfer: {
            ach_bank_transfer: {},
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
  },
  bank_redirect_pm: {
    Ideal: {
      Request: {
        ...idealBaseRequest,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      MandateSingleUseAutoCapture: {
        Request: {
          amount: 6540,
          ...idealBaseRequest,
          billing: {
            ...idealBaseRequest.billing,
            email: "joseph.Doe@example.com",
          },
          ...mandateSingleUseFields,
        },
        Response: {
          status: 200,
          body: {
            status: "requires_customer_action",
          },
        },
      },
    },
    Giropay: {
      Request: {
        payment_method: "bank_redirect",
        payment_method_type: "giropay",
        payment_method_data: {
          bank_redirect: {
            giropay: {},
          },
        },
        billing: {
          address: {
            line1: "1467",
            line2: "Harrison Street",
            line3: "Harrison Street",
            city: "San Fransico",
            state: "California",
            zip: "94122",
            country: "DE",
            first_name: "joseph",
            last_name: "Doe",
          },
          phone: {
            number: "9123456789",
            country_code: "+91",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "payment_method_not_available",
          error_message:
            "Giropay is deprecated and can no longer be used for payment acceptance. Please refer to https://docs.stripe.com/payments/giropay",
        },
      },
    },
    Eps: {
      Request: {
        payment_method: "bank_redirect",
        payment_method_type: "eps",
        payment_method_data: {
          bank_redirect: {
            eps: {
              bank_name: "bank_austria",
            },
          },
        },
        billing: {
          address: {
            line1: "1467",
            line2: "Harrison Street",
            line3: "Harrison Street",
            city: "San Fransico",
            state: "California",
            zip: "94122",
            country: "AT",
            first_name: "joseph",
            last_name: "Doe",
          },
          phone: {
            number: "9123456789",
            country_code: "+91",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    Blik: {
      Request: {
        payment_method: "bank_redirect",
        payment_method_type: "blik",
        payment_method_data: {
          bank_redirect: {
            blik: {
              blik_code: "777987",
            },
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    Przelewy24: {
      Request: {
        payment_method: "bank_redirect",
        payment_method_type: "przelewy24",
        payment_method_data: {
          bank_redirect: {
            przelewy24: {
              bank_name: "citi",
              billing_details: {
                email: "guest@juspay.in",
              },
            },
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    BancontactCard: {
      MandateSingleUse: {
        Request: {
          ...bancontactBaseRequest,
          ...mandateSingleUseFields,
        },
        Response: {
          status: 200,
          body: {
            status: "requires_customer_action",
          },
        },
      },
      MandateSingleUseAutoCapture: {
        Request: {
          amount: 6540,
          ...bancontactBaseRequest,
          ...mandateSingleUseFields,
        },
        Response: {
          status: 200,
          body: {
            status: "requires_customer_action",
          },
        },
      },
    },
  },
  pay_later_pm: {
    AutoCapture: getCustomExchange({
      Request: {
        currency: "USD",
        capture_method: "automatic",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    }),
    ManualCapture: getCustomExchange({
      Request: {
        currency: "USD",
        capture_method: "manual",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    }),
    Klarna: getCustomExchange({
      Request: {
        payment_method: "pay_later",
        payment_method_type: "klarna",
        payment_experience: "redirect_to_url",
        payment_method_data: {
          pay_later: {
            klarna_redirect: {
              billing_email: "customer@email.com",
              billing_country: "US",
            },
          },
        },
        billing: {
          email: "customer@email.com",
          address: {
            line1: "1467 Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "Mock",
            last_name: "Mock",
          },
        },
        order_details: [
          {
            product_name: "Test Product",
            quantity: 1,
            amount: 6000,
          },
        ],
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    }),
    Affirm: getCustomExchange({
      Request: {
        payment_method: "pay_later",
        payment_method_type: "affirm",
        payment_experience: "redirect_to_url",
        payment_method_data: {
          pay_later: {
            affirm_redirect: {},
          },
        },
        billing: {
          email: "customer@email.com",
          address: {
            line1: "1467 Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "Mock",
            last_name: "Mock",
          },
        },
        order_details: [
          {
            product_name: "Test Product",
            quantity: 1,
            amount: 6000,
          },
        ],
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    }),
    Capture: getCustomExchange({
      Request: {
        amount_to_capture: 6000,
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
        },
      },
    }),
    ConfirmWithoutPmData: getCustomExchange({
      Request: {
        payment_method: undefined,
        payment_method_type: undefined,
        payment_experience: undefined,
        payment_method_data: undefined,
        order_details: undefined,
      },
      Response: {
        status: 400,
        body: {
          error: {
            type: "invalid_request",
            code: "IR_06",
          },
        },
      },
    }),
    AfterpayClearpayAutoCapture: getCustomExchange({
      Request: {
        currency: "USD",
        capture_method: "automatic",
        billing: {
          address: {
            line1: "1467 Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "Mock",
            last_name: "Mock",
          },
          email: "customer@email.com",
        },
        shipping: {
          address: {
            line1: "1467 Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "Mock",
            last_name: "Mock",
          },
        },
        order_details: [
          {
            product_name: "Test Product",
            quantity: 1,
            amount: 6000,
          },
        ],
      },
      Response: {
        status: 200,
        body: {
          status: "requires_payment_method",
        },
      },
    }),
    AfterpayClearpay: getCustomExchange({
      Request: {
        payment_method: "pay_later",
        payment_method_type: "afterpay_clearpay",
        payment_experience: "redirect_to_url",
        payment_method_data: {
          pay_later: {
            afterpay_clearpay_redirect: {},
          },
        },
        currency: "USD",
        billing: {
          address: {
            line1: "1467 Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "Mock",
            last_name: "Mock",
          },
          email: "customer@email.com",
        },
        shipping: {
          address: {
            line1: "1467 Harrison Street",
            city: "San Francisco",
            state: "California",
            zip: "94122",
            country: "US",
            first_name: "Mock",
            last_name: "Mock",
          },
        },
        order_details: [
          {
            product_name: "Test Product",
            quantity: 1,
            amount: 6000,
          },
        ],
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    }),
  },
  bank_debit_pm: {
    PaymentIntent: (paymentMethodType) => {
      const currencyMap = { Sepa: "EUR", Ach: "USD", Becs: "AUD", Bacs: "GBP" };
      return {
        Configs: {
          CONNECTOR_CREDENTIAL: bankDebitConnectorCredential(paymentMethodType),
          ...(paymentMethodType === "Bacs" ? { TRIGGER_SKIP: true } : {}),
        },
        Request: {
          currency: currencyMap[paymentMethodType] || "USD",
        },
        Response: {
          status: 200,
          body: {
            status: "requires_payment_method",
          },
        },
      };
    },
    Sepa: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Sepa"),
      },
      Request: {
        payment_method: "bank_debit",
        payment_method_type: "sepa",
        payment_method_data: {
          bank_debit: {
            sepa_bank_debit: {
              iban: "DE89370400440532013000",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        billing: {
          address: {
            first_name: "Test",
            last_name: "Account",
            country: "FR",
          },
          email: "test@example.com",
        },
        mandate_data: {
          customer_acceptance: onlineCustomerAcceptance,
          mandate_type: {
            multi_use: {
              amount: 1000,
              currency: "EUR",
              start_date: "2025-04-21T00:00:00Z",
              end_date: "2028-05-21T00:00:00Z",
              metadata: {
                frequency: "13",
              },
            },
          },
        },
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    Becs: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Becs"),
      },
      Request: {
        currency: "AUD",
        payment_method: "bank_debit",
        payment_method_type: "becs",
        payment_method_data: {
          bank_debit: {
            becs_bank_debit: {
              bsb_number: "000000",
              account_number: "000123456",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        billing: {
          address: {
            first_name: "Test",
            last_name: "Account",
            country: "AU",
            line1: "123 Test St",
            zip: "2000",
          },
          email: "test@example.com",
        },
        mandate_data: {
          customer_acceptance: onlineCustomerAcceptance,
          mandate_type: {
            multi_use: {
              amount: 1000,
              currency: "AUD",
              start_date: "2025-04-21T00:00:00Z",
              end_date: "2028-05-21T00:00:00Z",
              metadata: {
                frequency: "13",
              },
            },
          },
        },
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    Ach: {
      Configs: {
        LOCAL_VAULT_REQUIRED: true,
      },
      Request: {
        payment_method: "bank_debit",
        payment_method_type: "ach",
        payment_method_data: {
          bank_debit: {
            ach_bank_debit: {
              account_number: "000123456789",
              routing_number: "110000000",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        billing: {
          address: {
            country: "US",
            first_name: "Test",
            last_name: "Account",
          },
          email: "test@example.com",
        },
        mandate_data: {
          customer_acceptance: onlineCustomerAcceptance,
          mandate_type: {
            multi_use: {
              amount: 6000,
              currency: "USD",
            },
          },
        },
        setup_future_usage: "off_session",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    Bacs: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Bacs"),
      },
      Request: {
        payment_method: "bank_debit",
        payment_method_type: "bacs",
        payment_method_data: {
          bank_debit: {
            bacs_bank_debit: {
              account_number: "00012345",
              sort_code: "108800",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        billing: {
          address: {
            line1: "1 Oxford Street",
            city: "London",
            zip: "SW1A 1AA",
            country: "GB",
            first_name: "Test",
            last_name: "Account",
          },
          email: "test@example.com",
        },
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MandateSingleUseAch: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Ach"),
        LOCAL_VAULT_REQUIRED: true,
      },
      Request: {
        amount: 6540,
        payment_method: "bank_debit",
        payment_method_type: "ach",
        currency: "USD",
        payment_method_data: {
          bank_debit: {
            ach_bank_debit: {
              account_number: "000123456789",
              routing_number: "110000000",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        mandate_data: {
          customer_acceptance: onlineCustomerAcceptance,
          mandate_type: {
            multi_use: {
              amount: 8000,
              currency: "USD",
            },
          },
        },
        setup_future_usage: "off_session",
        billing: {
          address: {
            country: "US",
            first_name: "Test",
            last_name: "Account",
          },
          email: "test@example.com",
        },
        payment_type: "new_mandate",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
    },
    MandateSingleUseBacs: {
      Configs: {
        TRIGGER_SKIP: true,
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Bacs"),
      },
      Request: {
        amount: 6540,
        payment_method: "bank_debit",
        payment_method_type: "bacs",
        currency: "GBP",
        payment_method_data: {
          bank_debit: {
            bacs_bank_debit: {
              account_number: "00012345",
              sort_code: "108800",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        mandate_data: {
          customer_acceptance: onlineCustomerAcceptance,
          mandate_type: {
            multi_use: {
              amount: 1000,
              currency: "GBP",
            },
          },
        },
        setup_future_usage: "off_session",
        billing: {
          address: {
            line1: "1 Oxford Street",
            city: "London",
            zip: "SW1A 1AA",
            country: "GB",
            first_name: "Test",
            last_name: "Account",
          },
          email: "test@example.com",
        },
        payment_type: "new_mandate",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MandateSingleUseSepa: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Sepa"),
      },
      Request: {
        amount: 6540,
        payment_method: "bank_debit",
        payment_method_type: "sepa",
        currency: "EUR",
        payment_method_data: {
          bank_debit: {
            sepa_bank_debit: {
              iban: "DE89370400440532013000",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        mandate_data: {
          customer_acceptance: onlineCustomerAcceptance,
          mandate_type: {
            multi_use: {
              amount: 8000,
              currency: "EUR",
              start_date: "2025-04-21T00:00:00Z",
              end_date: "2028-05-21T00:00:00Z",
              metadata: {
                frequency: "13",
              },
            },
          },
        },
        setup_future_usage: "off_session",
        billing: {
          address: {
            first_name: "Test",
            last_name: "Account",
            country: "FR",
          },
          email: "test@example.com",
        },
        payment_type: "new_mandate",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MandateSingleUseBecs: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Becs"),
      },
      Request: {
        amount: 6540,
        payment_method: "bank_debit",
        payment_method_type: "becs",
        currency: "AUD",
        payment_method_data: {
          bank_debit: {
            becs_bank_debit: {
              bsb_number: "000000",
              account_number: "000123456",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        mandate_data: {
          customer_acceptance: onlineCustomerAcceptance,
          mandate_type: {
            multi_use: {
              amount: 8000,
              currency: "AUD",
              start_date: "2025-04-21T00:00:00Z",
              end_date: "2028-05-21T00:00:00Z",
              metadata: {
                frequency: "13",
              },
            },
          },
        },
        setup_future_usage: "off_session",
        billing: {
          address: {
            first_name: "Test",
            last_name: "Account",
            country: "AU",
            line1: "123 Test St",
            zip: "2000",
          },
          email: "test@example.com",
        },
        payment_type: "new_mandate",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MITAutoCaptureSepa: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Sepa"),
      },
      Request: {
        amount: 6540,
        off_session: true,
        confirm: true,
        currency: "EUR",
        payment_method: "bank_debit",
        payment_method_type: "sepa",
        payment_method_data: {
          bank_debit: {
            sepa_bank_debit: {
              iban: "DE89370400440532013000",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        billing: {
          address: {
            first_name: "Test",
            last_name: "Account",
            country: "FR",
          },
          email: "test@example.com",
        },
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MITAutoCaptureBecs: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Becs"),
      },
      Request: {
        amount: 6540,
        off_session: true,
        confirm: true,
        currency: "AUD",
        payment_method: "bank_debit",
        payment_method_type: "becs",
        payment_method_data: {
          bank_debit: {
            becs_bank_debit: {
              bsb_number: "000000",
              account_number: "000123456",
              bank_account_holder_name: "Test Account",
            },
          },
        },
        billing: {
          address: {
            first_name: "Test",
            last_name: "Account",
            country: "AU",
            line1: "123 Test St",
            zip: "2000",
          },
          email: "test@example.com",
        },
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MITAutoCaptureAch: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Ach"),
      },
      Request: {
        amount: 6540,
        off_session: true,
        confirm: true,
        currency: "USD",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
    MITAutoCaptureBacs: {
      Configs: {
        CONNECTOR_CREDENTIAL: bankDebitConnectorCredential("Bacs"),
      },
      Request: {
        amount: 6540,
        off_session: true,
        confirm: true,
        currency: "GBP",
      },
      Response: {
        status: 200,
        body: {
          status: "processing",
        },
      },
    },
  },
  auth_service_eligibility: {
    // Storage flag does not affect authentication outcome — both enabled and
    // disabled flows produce the same 3DS challenge. Distinction is only
    // observable via Redis, which cannot be asserted through the API layer.
    EligibilityStorageEnabled: getCustomExchange({
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulThreeDSTestCardDetails },
        currency: "USD",
        amount: 6500,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
          authentication_type: "three_ds",
        },
      },
    }),
    // Storage flag does not affect authentication outcome — both enabled and
    // disabled flows produce the same 3DS challenge. Distinction is only
    // observable via Redis, which cannot be asserted through the API layer.
    EligibilityStorageDisabled: getCustomExchange({
      Request: {
        payment_method: "card",
        payment_method_data: { card: successfulThreeDSTestCardDetails },
        currency: "USD",
        amount: 6500,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
          authentication_type: "three_ds",
        },
      },
    }),
  },
  vault_tokenization: {
    // The should_disable_vault_tokenization flag is toggled via
    // cy.setConfigs() in the spec's before hook — it is NOT part of the
    // payment request body. Both disabled (flag=true) and enabled
    // (flag=false) states produce the same API-observable outcome
    // (status=succeeded, authentication_type=three_ds), so both test
    // cases share a single exchange definition.
    VaultTokenization: getCustomExchange({
      Request: {
        payment_method: "card",
        payment_method_data: { card: externalThreeDSCardDetails },
        currency: "USD",
        amount: 6500,
        authentication_type: "three_ds",
        request_external_three_ds_authentication: true,
        three_ds_data: {
          authentication_cryptogram: {
            cavv: {
              authentication_cryptogram: "3q2+78r+ur7erb7vyv66vv////8=",
            },
          },
          ds_trans_id: "c4e59ceb-a382-4d6a-bc87-385d591fa09d",
          version: "2.1.0",
          eci: "05",
          transaction_status: "Y",
          exemption_indicator: "low_value",
        },
      },
      Response: {
        status: 200,
        body: {
          status: "succeeded",
          authentication_type: "three_ds",
        },
      },
    }),
  },
  pm_list: {
    PmListResponse: {
      PmListNull: {
        payment_methods: [],
      },
      pmListDynamicFieldWithoutBilling: requiredFields,
      pmListDynamicFieldWithBilling: requiredFields,
      pmListDynamicFieldWithNames: requiredFields,
      pmListDynamicFieldWithEmail: requiredFields,
    },
  },
  webhook: {
    TransactionIdConfig: {
      // Defines how to locate and parse the payment reference ID from connector-specific webhook payloads
      path: "data.object.id",
      // Type of payment reference ID
      type: "string",
    },
    RefundIdConfig: {
      // Stripe refund webhooks use data.object.id as the connector refund reference
      path: "data.object.id",
      type: "string",
    },
  },
  wallet_pm: {
    PaymentIntent: (walletType, overrideCurrency) => {
      const currencyMap = {
        AliPay: "USD",
        AmazonPay: "USD",
        Cashapp: "USD",
        RevolutPay: "EUR",
        WeChatPay: "USD",
      };
      return {
        Request: {
          currency: overrideCurrency || currencyMap[walletType] || "USD",
          amount: 1000,
        },
        Response: {
          status: 200,
          body: {
            status: "requires_payment_method",
          },
        },
      };
    },
    PaymentIntentMandate: (walletType, overrideCurrency) => {
      const currencyMap = {
        AmazonPay: "USD",
        Cashapp: "USD",
        RevolutPay: "EUR",
      };
      return {
        Request: {
          currency: overrideCurrency || currencyMap[walletType] || "USD",
          amount: 1000,
          setup_future_usage: "off_session",
        },
        Response: {
          status: 200,
          body: {
            status: "requires_payment_method",
          },
        },
      };
    },
    AliPay: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "ali_pay",
        payment_method_data: {
          wallet: {
            ali_pay_redirect: {},
          },
        },
        billing: {
          address: {
            country: "CN",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
      },
    },
    AmazonPay: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "amazon_pay",
        payment_method_data: {
          wallet: {
            amazon_pay_redirect: {},
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
      },
    },
    AmazonPayMandate: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "amazon_pay",
        payment_method_data: {
          wallet: {
            amazon_pay_redirect: {},
          },
        },
        mandate_data: {
          customer_acceptance: {
            acceptance_type: "offline",
            accepted_at: "1963-05-03T04:07:52.723Z",
            online: {
              ip_address: "in sit",
              user_agent: "amet irure esse sunt",
            },
          },
          mandate_type: {
            single_use: {
              amount: 1000,
              currency: "USD",
            },
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
      },
    },
    Cashapp: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "cashapp",
        payment_method_data: {
          wallet: {
            cashapp_qr: {},
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
      },
    },
    CashappMandate: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "cashapp",
        payment_method_data: {
          wallet: {
            cashapp_qr: {},
          },
        },
        mandate_data: {
          customer_acceptance: {
            acceptance_type: "offline",
            accepted_at: "1963-05-03T04:07:52.723Z",
            online: {
              ip_address: "in sit",
              user_agent: "amet irure esse sunt",
            },
          },
          mandate_type: {
            single_use: {
              amount: 1000,
              currency: "USD",
            },
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
      },
    },
    RevolutPay: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "revolut_pay",
        payment_method_data: {
          wallet: {
            revolut_pay: {},
          },
        },
        mandate_data: null,
        setup_future_usage: null,
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
        TRIGGER_SKIP: true,
      },
    },
    RevolutPayMandate: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "revolut_pay",
        payment_method_data: {
          wallet: {
            revolut_pay: {},
          },
        },
        mandate_data: {
          customer_acceptance: {
            acceptance_type: "offline",
            accepted_at: "1963-05-03T04:07:52.723Z",
            online: {
              ip_address: "in sit",
              user_agent: "amet irure esse sunt",
            },
          },
          mandate_type: {
            single_use: {
              amount: 1000,
              currency: "EUR",
            },
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
        TRIGGER_SKIP: true,
      },
    },
    WeChatPay: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "we_chat_pay",
        payment_method_data: {
          wallet: {
            we_chat_pay_qr: {},
          },
        },
        mandate_data: null,
        setup_future_usage: null,
        billing: {
          address: {
            country: "CN",
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "requires_customer_action",
        },
      },
      Configs: {
        skipBillingAssertion: true,
      },
    },
    AliPayInvalidCurrency: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "ali_pay",
        payment_method_data: {
          wallet: {
            ali_pay_redirect: {},
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "payment_method_not_available",
          error_message:
            "AliPay is not available in the selected region/currency",
        },
      },
    },
    AmazonPayInvalidCurrency: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "amazon_pay",
        payment_method_data: {
          wallet: {
            amazon_pay_redirect: {},
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "payment_method_not_available",
          error_message:
            "AmazonPay is not available in the selected region/currency",
        },
      },
    },
    CashappInvalidCurrency: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "cashapp",
        payment_method_data: {
          wallet: {
            cashapp_qr: {},
          },
        },
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "payment_method_not_available",
          error_message:
            "Cashapp is not available in the selected region/currency",
        },
      },
    },
    RevolutPayInvalidCurrency: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "revolut_pay",
        payment_method_data: {
          wallet: {
            revolut_pay: {},
          },
        },
        mandate_data: null,
        setup_future_usage: null,
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "payment_method_not_available",
          error_message:
            "RevolutPay is not available in the selected region/currency",
        },
      },
    },
    WeChatPayInvalidCurrency: {
      Request: {
        payment_method: "wallet",
        payment_method_type: "we_chat_pay",
        payment_method_data: {
          wallet: {
            we_chat_pay_qr: {},
          },
        },
        mandate_data: null,
        setup_future_usage: null,
      },
      Response: {
        status: 200,
        body: {
          status: "failed",
          error_code: "payment_method_not_available",
          error_message:
            "WeChatPay is not available in the selected region/currency",
        },
      },
    },
  },
  webhook_config: {
    // WebhookConfig: webhook_username and webhook_password are masked
    // placeholders — not real credentials. They are safe to use in any
    // connector config as placeholder webhook auth data.
    Create: getCustomExchange({
      Request: {
        webhook_details: {
          webhook_version: "2024.01",
          webhook_username: "<WEBHOOK_USERNAME>",
          webhook_password: "<WEBHOOK_PASSWORD>",
          webhook_url: "https://example.com/webhook",
          payment_created_enabled: true,
          payment_succeeded_enabled: true,
          payment_failed_enabled: false,
          refund_created_enabled: true,
          refund_succeeded_enabled: true,
        },
      },
      Response: {
        status: 200,
        body: {
          webhook_details: {
            payment_failed_enabled: false,
            payment_succeeded_enabled: true,
            payment_created_enabled: true,
            refund_created_enabled: true,
            refund_succeeded_enabled: true,
          },
        },
      },
    }),
    Update: getCustomExchange({
      Request: {
        webhook_details: {
          webhook_version: "2024.01",
          webhook_username: "<WEBHOOK_USERNAME_UPDATED>",
          webhook_password: "<WEBHOOK_PASSWORD_UPDATED>",
          webhook_url: "https://example.com/webhook_updated",
          payment_created_enabled: true,
          payment_succeeded_enabled: true,
          payment_failed_enabled: true,
          refund_created_enabled: true,
          refund_succeeded_enabled: true,
          dispute_created_enabled: true,
        },
      },
      Response: {
        status: 200,
        body: {
          webhook_details: {
            payment_failed_enabled: true,
            payment_succeeded_enabled: true,
            payment_created_enabled: true,
            refund_created_enabled: true,
            refund_succeeded_enabled: true,
            dispute_created_enabled: true,
          },
        },
      },
    }),
  },
  Dispute: {
    AcceptDispute: {
      Response: {
        status: 200,
        body: {
          dispute_status: "dispute_accepted",
        },
      },
    },
  },
};
