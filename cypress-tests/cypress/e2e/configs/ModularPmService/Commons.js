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

// 0030: card field edge cases saved and then paid, and bad CVCs at confirm.
// Cards are ones the connector is known to accept; each is used once per
// customer, with only the field under test changed.
const edgeCard = (number, last4, overrides = {}, returned = {}) => ({
  Request: cardPm(
    "persistent",
    baseCard(number, { card_holder_name: cardHolder, ...overrides })
  ),
  Response: created("persistent", {}, { last4_digits: last4, ...returned }),
});

const currentMonth = String(new Date().getMonth() + 1).padStart(2, "0");

// What a saved card is confirmed with: the CVC in card_token (none at all when
// `cvc` is null) and the outcome expected.
const cvcAtConfirm = (cvc, response) => ({
  Request: {
    payment_method_data:
      cvc === null ? undefined : { card_token: { card_cvc: cvc } },
  },
  Response: response,
});

const connectorRejectedCvc = {
  status: 200,
  body: { status: "failed", error_code: "1019" },
};

export const pmCardFields = {
  // A one-digit month is accepted at create (EX-06 in 0016); it must also pay.
  EdgeMonthOne: edgeCard("4000056655665556", "5556", { card_exp_month: "1" }),
  // Accents in the holder name must survive the save and the payment.
  EdgeHolderAccents: edgeCard(
    "4000056655670101",
    "0101",
    { card_holder_name: "José Ñúñez" },
    { card_holder_name: "José Ñúñez" }
  ),
  // A card that expires this month is still valid today.
  EdgeCurrentMonthExpiry: edgeCard("5555555555554444", "4444", {
    card_exp_month: currentMonth,
    card_exp_year: String(new Date().getFullYear()),
  }),
  // A CVC the router rejects on a raw card (PV-01..03) sent at confirm of a
  // saved card.
  // The router does not check the format of a saved card's CVC at confirm: the
  // payment is created and the connector (Nuvei, error 1019) rejects it, so the
  // answer is a 200 whose payment has failed.
  ConfirmCvcTwoDigits: cvcAtConfirm("12", connectorRejectedCvc),
  ConfirmCvcFiveDigits: cvcAtConfirm("12345", connectorRejectedCvc),
  ConfirmCvcLetters: cvcAtConfirm("abc", connectorRejectedCvc),
  // A card not paid before, for the case where the CVC is not read.
  EdgeCvcNotRead: edgeCard("4000056655669608", "9608"),
};

// 0016: card field validation. Every request is the same card with one field
// changed; `rejected` entries are 400s, the others are accepted at create.
// `anyOf` entries are not pinned by the service's contract (a 200 or a 400),
// so only a 5xx fails them.
const rejected = { status: 400, body: {} };
const fieldCard = (card = {}) => ({
  card_number: "4242424242424242",
  card_exp_month: "01",
  card_exp_year: "30",
  card_holder_name: "Joseph Doe",
  card_cvc: "100",
  ...card,
});
// A payment with the raw card, confirmed in the same call.
const fieldPayment = (card, response, removed) => {
  const body = fieldCard(card);
  if (removed) {
    delete body[removed];
  }
  return {
    Request: {
      ...mitPayment,
      return_url: "https://hyperswitch.io",
      billing: fullBilling,
      browser_info: browserInfo,
      payment_method_data: { card: body },
    },
    Response: response,
  };
};

export const pmCardValidation = {
  // --- raw card in a payment (confirm: true) ---
  PaymentCvcTwoDigits: fieldPayment({ card_cvc: "12" }, rejected),
  PaymentMonthThirteen: fieldPayment({ card_exp_month: "13" }, rejected),
  PaymentLuhnFailure: fieldPayment(
    { card_number: "4111111111111112" },
    rejected
  ),
};
