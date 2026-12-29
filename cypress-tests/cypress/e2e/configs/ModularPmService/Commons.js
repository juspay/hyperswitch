// Expected request/response pairs for the modular PM service specs, in the
// same shape the v1 payment connector configs use: each entry holds the
// `Request` to send and the `Response` ({ status, body }) to expect. Specs
// look an entry up and hand it to a command (`cy.pmCreateTest`), which does
// the assertions; the specs themselves assert nothing.
//
// Every card number below is unique across entries: creating the same card
// twice for the same customer resolves to the existing payment method (and
// does not echo billing back), so reusing a number would hide what an entry
// is meant to pin down.

const cardHolder = "Venkata Karthik";

const card = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "07",
  card_exp_year: "2030",
  ...overrides,
});

const cardPm = (storageType, cardData, extra = {}) => ({
  payment_method_type: "card",
  payment_method_subtype: "credit",
  storage_type: storageType,
  payment_method_data: { card: cardData },
  ...extra,
});

const fullBilling = {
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

// payment_method_subtype is not pinned: the service derives credit/debit from
// the card BIN, so it differs between test cards.
const created = (storageType, extraBody = {}, cardDetails) => ({
  status: 200,
  body: {
    payment_method_type: "card",
    storage_type: storageType,
    ...extraBody,
    // Card details as returned by the service (captured live on integ,
    // 2026-12-19); merged over any card keys the entry already pins.
    ...(cardDetails
      ? {
          payment_method_data: {
            card: { ...extraBody.payment_method_data?.card, ...cardDetails },
          },
        }
      : {}),
  },
});

// A card PM request with a field changed or removed; the number is Luhn-valid
// unless the entry is about the number itself.
const baseCard = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "01",
  card_exp_year: "2030",
  card_holder_name: cardHolder,
  card_cvc: "100",
  ...overrides,
});

export const pmCreate = {
  PmCreateNoBilling: {
    Request: cardPm(
      "persistent",
      card("4111111111111111", {
        card_holder_name: cardHolder,
        card_cvc: "123",
      })
    ),
    Response: created(
      "persistent",
      { billing: null },
      {
        last4_digits: "1111",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "411111",
        saved_to_locker: true,
      }
    ),
  },
  PmCreatePartialBilling: {
    Request: cardPm(
      "persistent",
      card("4000056655665804", {
        card_holder_name: cardHolder,
        card_cvc: "123",
      }),
      { billing: { address: { city: "San Francisco", country: "US" } } }
    ),
    Response: created(
      "persistent",
      {
        billing: {
          address: {
            city: "San Francisco",
            country: "US",
            line1: null,
            zip: null,
          },
        },
      },
      {
        last4_digits: "5804",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNetworkTokenization: {
    Request: cardPm(
      "persistent",
      card("4000056655665523", {
        card_holder_name: cardHolder,
        card_cvc: "123",
        nick_name: "nt-card",
      }),
      { network_tokenization: { enable: "Enable" } }
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { nick_name: "nt-card" } },
      },
      {
        last4_digits: "5523",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "Venkata Karthik",
        card_network: "Visa",
        card_isin: "400005",
        nick_name: "nt-card",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoHolderName: {
    Request: cardPm(
      "persistent",
      card("4000056655665531", { card_cvc: "123" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: null } },
      },
      {
        last4_digits: "5531",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNoCvcNoHolderName: {
    Request: cardPm("persistent", card("4000056655665549")),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: null } },
      },
      {
        last4_digits: "5549",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateNickNameWithoutHolderName: {
    Request: cardPm(
      "persistent",
      card("4000000000000002", { card_cvc: "123", nick_name: "primary" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: {
          card: { card_holder_name: null, nick_name: "primary" },
        },
      },
      {
        last4_digits: "0002",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: null,
        card_network: "Visa",
        card_isin: "400000",
        nick_name: "primary",
        saved_to_locker: true,
      }
    ),
  },
  PmCreateEmptyHolderName: {
    Request: cardPm(
      "persistent",
      card("4000056655665705", { card_holder_name: "", card_cvc: "123" })
    ),
    Response: created(
      "persistent",
      {
        payment_method_data: { card: { card_holder_name: "" } },
      },
      {
        last4_digits: "5705",
        expiry_month: "07",
        expiry_year: "2030",
        card_holder_name: "",
        card_network: "Visa",
        card_isin: "400005",
        saved_to_locker: true,
      }
    ),
  },
};

const mitPayment = {
  amount: 200,
  currency: "USD",
  confirm: true,
  capture_method: "automatic",
  authentication_type: "no_three_ds",
  payment_method: "card",
};

// Payment that establishes a mandate on a saved payment method.
// The payment that establishes a mandate must carry a billing address
// (400 IR_04 "Missing required param: billing" without it).
// Some connectors require browser_info on the payment that sets up the mandate
// (400 IR_04 "Missing required param: browser_info" without it); v1's
// create-mandate-cit.json fixture carries the same block.
const browserInfo = {
  ip_address: "129.0.0.1",
  user_agent:
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
  accept_header:
    "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/apng,*/*;q=0.8",
  language: "en-US",
  color_depth: 32,
  screen_height: 1117,
  screen_width: 1728,
  time_zone: -330,
  java_enabled: true,
  java_script_enabled: true,
};

// Fields every payment on a saved card needs besides the amount and currency.
const volatilePayment = {
  ...mitPayment,
  return_url: "https://hyperswitch.io",
  billing: fullBilling,
  browser_info: browserInfo,
  payment_method_data: { card_token: { card_cvc: "100" } },
};

// 0002: the billing on the saved card by the billing on the payment. The
// payment succeeds when the billing that reaches the connector is full: the
// request's own, or the saved card's when the request has none with an address
// (the prefer-request-billing flag is off). A card is paid once.
const gridBilling = {
  full: fullBilling,
  partial: { address: { country: "CA", zip: "M5H2N2" } },
  none: undefined,
};
const gridCards = [
  "4000056655673006",
  "4000056655673014",
  "4000056655673022",
  "4000056655673030",
  "4000056655673048",
  "4000056655673055",
  "4000056655673063",
  "4000056655673071",
  "4000056655673089",
  "4000056655673097",
];
const gridEntries = (() => {
  const gridKinds = ["full", "partial", "none"];
  const entries = {};
  gridKinds.forEach((saved, i) =>
    gridKinds.forEach((onPayment, j) => {
      const number = gridCards[i * 3 + j];
      const fullAtConnector = onPayment === "full" || saved === "full";
      entries[`Saved${saved}Payment${onPayment}`] = {
        Create: {
          Request: cardPm("persistent", baseCard(number), {
            billing: gridBilling[saved],
          }),
          Response: { status: 200, body: { storage_type: "persistent" } },
        },
        Pay: {
          Request: { ...volatilePayment, billing: gridBilling[onPayment] },
          Response: fullAtConnector
            ? { status: 200, body: { status: "succeeded" } }
            : { status: [200, 400], body: {} },
          Configs: {
            PAYMENT_TOKEN_KEY: "paymentMethodId",
            ...(fullAtConnector ? {} : { NOT_SUCCEEDED: true }),
          },
        },
      };
    })
  );
  // A manual-capture payment with no billing of its own, on a card saved with a
  // full billing: the saved billing reaches the connector.
  entries.SavedfullPaymentNoneManual = {
    Create: {
      Request: cardPm("persistent", baseCard(gridCards[9]), {
        billing: gridBilling.full,
      }),
      Response: { status: 200, body: { storage_type: "persistent" } },
    },
    Pay: {
      Request: {
        ...volatilePayment,
        billing: undefined,
        capture_method: "manual",
      },
      Response: {
        status: 200,
        body: {
          status: "requires_capture",
          payment_method_data: {
            billing: { address: { city: "San Francisco" } },
          },
        },
      },
      Configs: { PAYMENT_TOKEN_KEY: "paymentMethodId" },
    },
  };
  return entries;
})();
export const pmBillingGrid = gridEntries;