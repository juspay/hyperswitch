// Expected requests and responses for the merchant use case suite
// (spec/ModularPmServiceMerchants), in the same shape as the other configs: each
// entry holds the `Request` to send and the `Response` ({ status, body }) to
// expect. The specs pick an entry and hand it to a command; the commands assert.
//
// Every card number is used once, so a duplicate create never hides what an
// entry is meant to pin down.

const cardHolder = "Venkata Karthik";

const card = (number, overrides = {}) => ({
  card_number: number,
  card_exp_month: "01",
  card_exp_year: "2030",
  card_holder_name: cardHolder,
  card_cvc: "100",
  ...overrides,
});

// A persistent card for the customer, with the card block the service returns.
const savedCard = (number, saveAs) => ({
  Request: {
    payment_method_type: "card",
    payment_method_subtype: "credit",
    storage_type: "persistent",
    payment_method_data: { card: card(number) },
  },
  Response: {
    status: 200,
    body: {
      payment_method_type: "card",
      storage_type: "persistent",
      payment_method_data: {
        card: {
          last4_digits: number.slice(-4),
          expiry_month: "01",
          expiry_year: "2030",
          card_holder_name: cardHolder,
          card_network: "Visa",
          card_isin: "400005",
          saved_to_locker: true,
        },
      },
    },
  },
  Configs: { SAVE_AS: saveAs },
});

// Saved cards, one per use case or step.
export const merchantCards = {
  // Checkout with a saved card: list, eligibility, pay, set default, delete.
  CheckoutCard: savedCard("4000056655675001", "checkoutPmId"),
  // Returning customer: a card, updated and paid, then a second card.
  ReturningCardA: savedCard("4000056655675019", "returningPmIdA"),
  ReturningCardB: savedCard("4000056655675027", "returningPmIdB"),
  // Read-heavy access: one card, paid once, read many times.
  ReadHeavyCard: savedCard("4000056655675035", "readHeavyPmId"),
  // Refunds: one card for the partial refunds of a payment, one for a full refund.
  RefundPartialCard: savedCard("4000056655675043", "refundPartialPmId"),
  RefundFullCard: savedCard("4000056655675050", "refundFullPmId"),
};

export const merchantCardDelete = {
  CheckoutCard: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "checkoutPmId" },
  },
};

// Merchant account reads: the connector list and the SDK payment methods list.
export const merchantAccount = {
  ConnectorList: {
    Response: {
      status: 200,
      body: { count: 1, connector_type: "payment_processor" },
    },
  },
  PaymentMethodsList: {
    Response: {
      status: 200,
      body: { currency: "USD", payment_methods: ["card"] },
    },
  },
};
