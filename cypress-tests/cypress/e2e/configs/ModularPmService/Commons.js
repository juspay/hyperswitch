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

const cardPm = (storageType, cardData, extra = {}) => ({
  payment_method_type: "card",
  payment_method_subtype: "credit",
  storage_type: storageType,
  payment_method_data: { card: cardData },
  ...extra,
});

// payment_method_subtype is not pinned: the service derives credit/debit from
// the card BIN, so it differs between test cards.
const created = (storageType, extraBody = {}) => ({
  status: 200,
  body: {
    payment_method_type: "card",
    storage_type: storageType,
    ...extraBody,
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

const mitPayment = {
  amount: 200,
  currency: "USD",
  confirm: true,
  capture_method: "automatic",
  authentication_type: "no_three_ds",
  payment_method: "card",
};

export const pmCreate = {
  // Source payment method for the mandate-establishing payment in spec 0008.
  PmCreateMandateSource: {
    Request: cardPm("persistent", baseCard("4000000000000085")),
    Response: created("persistent"),
    Configs: { SAVE_AS: "mandatePaymentMethodId" },
  },
};

export const pmPayment = {
  // A plain on_session payment against the saved payment method, carrying
  // mandate_data; recurring_details is only for later MITs on the mandate.
  PmPaymentCitEstablishMandate: {
    Request: {
      ...mitPayment,
      setup_future_usage: "off_session",
      payment_method_data: { card_token: { card_cvc: "100" } },
      mandate_data: {
        customer_acceptance: {
          acceptance_type: "offline",
          accepted_at: "1963-05-03T04:07:52.723Z",
          online: { ip_address: "127.0.0.1", user_agent: "cypress-test" },
        },
        mandate_type: { single_use: { amount: 200, currency: "USD" } },
      },
    },
    Response: { status: 200, body: { status: "succeeded" } },
    Configs: { PAYMENT_TOKEN_KEY: "mandatePaymentMethodId" },
  },
};

export const pmMandate = {
  PmMandateActive: {
    Response: { status: 200, body: { status: "active" } },
  },
};
