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

const sessionBilling = {
  address: { first_name: "Venkata", last_name: "Karthik" },
  email: "example@example.com",
};

const sessionCreated = (storageType, keepAlive, extraBody = {}) => ({
  status: 200,
  body: {
    storage_type: storageType,
    keep_alive: keepAlive,
    billing: { address: sessionBilling.address, email: sessionBilling.email },
    ...extraBody,
  },
});

export const pmSession = {
  PmSessionPersistent: {
    Request: {
      billing: sessionBilling,
      storage_type: "persistent",
      keep_alive: true,
    },
    Response: sessionCreated("persistent", true),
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

const player = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
};

export const pmCustomer = {
  PmCustomerCardValidation: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "cardValidationReferenceId" },
  },
};

const currentMonth = String(new Date().getMonth() + 1).padStart(2, "0");

// 0016: card field validation. Every request is the same card with one field
// changed; `rejected` entries are 400s, the others are accepted at create.
// `anyOf` entries are not pinned by the service's contract (a 200 or a 400),
// so only a 5xx fails them.
const rejected = { status: 400, body: {} };
const accepted = { status: 200, body: {} };
const anyOf = (...statuses) => ({ status: statuses, body: {} });
const fieldCard = (card = {}) => ({
  card_number: "4242424242424242",
  card_exp_month: "01",
  card_exp_year: "30",
  card_holder_name: "Joseph Doe",
  card_cvc: "100",
  ...card,
});
const fieldPm = (card, response, top = {}) => ({
  Request: {
    payment_method_type: "card",
    payment_method_subtype: "credit",
    storage_type: "persistent",
    payment_method_data: { card: fieldCard(card) },
    ...top,
  },
  Response: response,
});
const fieldConfirm = (card) => ({
  Request: {
    payment_method_type: "card",
    payment_method_subtype: "credit",
    payment_method_data: { card: fieldCard(card) },
  },
  Response: rejected,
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
const cardNumberAsJsonNumber = fieldPm({}, rejected);
// Last month, as the month and year a card can carry.
const lastMonth = new Date(
  new Date().getFullYear(),
  new Date().getMonth() - 1,
  1
);
const previousMonth = String(lastMonth.getMonth() + 1).padStart(2, "0");
const previousYear = String(lastMonth.getFullYear());

export const pmCardValidation = {
  // --- card number ---
  CardNumberSevenDigits: fieldPm({ card_number: "4111111" }, rejected),
  CardNumberTwentyDigits: fieldPm(
    { card_number: "41111111111111111111" },
    rejected
  ),
  CardNumberLetters: fieldPm({ card_number: "4111abcd11111111" }, rejected),
  CardNumberHyphens: fieldPm({ card_number: "4111-1111-1111-1111" }, rejected),
  CardNumberEmpty: fieldPm({ card_number: "" }, rejected),
  CardNumberSpaces: fieldPm({ card_number: "4242 4242 4242 4242" }, accepted),
  CardNumberNineteenDigits: fieldPm(
    { card_number: "4000000000000000006" },
    accepted
  ),
  // The sandbox 3DS test card fails Luhn and is accepted outside production.
  CardNumberSandbox3ds: fieldPm({ card_number: "9000100111111111" }, accepted),
  CardNumberEightDigits: fieldPm({ card_number: "41111113" }, accepted),
  CardNumberAllZeros: fieldPm({ card_number: "0000000000000000" }, accepted),
  CardNumberAmexFourDigitCvc: fieldPm(
    { card_number: "378282246310005", card_cvc: "1234" },
    accepted
  ),
  // The number as a JSON number, not a string.
  CardNumberJsonNumber: {
    ...cardNumberAsJsonNumber,
    Configs: {
      RAW_BODY: JSON.stringify(cardNumberAsJsonNumber.Request).replace(
        '"4242424242424242"',
        "4242424242424242"
      ),
      NO_CUSTOMER: true,
    },
  },
  // --- expiry ---
  ExpiryMonthDoubleZero: fieldPm({ card_exp_month: "00" }, rejected),
  ExpiryMonthZero: fieldPm({ card_exp_month: "0" }, rejected),
  ExpiryMonthNegative: fieldPm({ card_exp_month: "-1" }, rejected),
  ExpiryMonthLetters: fieldPm({ card_exp_month: "ab" }, rejected),
  ExpiryMonthEmpty: fieldPm({ card_exp_month: "" }, rejected),
  ExpiryMonthSingleDigit: fieldPm({ card_exp_month: "1" }, accepted),
  ExpiryPreviousMonth: fieldPm(
    { card_exp_month: previousMonth, card_exp_year: previousYear },
    rejected
  ),
  ExpiryYearEmpty: fieldPm({ card_exp_year: "" }, rejected),
  ExpiryYearThreeDigits: fieldPm({ card_exp_year: "203" }, rejected),
  ExpiryYearOneDigit: fieldPm({ card_exp_year: "9" }, rejected),
  ExpiryYearLastYear: fieldPm({ card_exp_year: "2024" }, rejected),
  ExpiryYearFourDigits: fieldPm({ card_exp_year: "2030" }, accepted),
  ExpiryYearFarFuture: fieldPm({ card_exp_year: "2099" }, accepted),
  // --- CVC at create ---
  CvcTwoDigits: fieldPm({ card_cvc: "12" }, rejected),
  CvcFiveDigits: fieldPm({ card_cvc: "12345" }, rejected),
  CvcLetters: fieldPm({ card_cvc: "abc" }, rejected),
  CvcEmpty: fieldPm({ card_cvc: "" }, rejected),
  CvcFourDigitsOnVisa: fieldPm({ card_cvc: "1234" }, anyOf(200, 400)),
  // --- holder name, nick name, network, subtype ---
  HolderNameAccents: fieldPm(
    { card_holder_name: "José Ñúñez" },
    {
      status: 200,
      body: {
        payment_method_data: { card: { card_holder_name: "José Ñúñez" } },
      },
    }
  ),
  HolderNameThreeHundredCharacters: fieldPm(
    { card_holder_name: "A".repeat(300) },
    anyOf(200, 400)
  ),
  HolderNameOnlySpaces: fieldPm({ card_holder_name: "   " }, anyOf(200, 400)),
  HolderNameDigitsAndSymbols: fieldPm(
    { card_holder_name: "J0seph #1" },
    accepted
  ),
  NickNameThreeHundredCharacters: fieldPm({}, anyOf(200, 400), {
    nick_name: "N".repeat(300),
  }),
  // A declared network that does not match the BIN: rejected or re-derived.
  NetworkDoesNotMatchBin: fieldPm(
    { card_network: "AmericanExpress" },
    anyOf(200, 400)
  ),
  DebitSubtypeForCreditCard: fieldPm({}, anyOf(200, 400), {
    payment_method_subtype: "debit",
  }),
  // --- session confirm ---
  SessionConfirmLuhnFailure: fieldConfirm({ card_number: "4111111111111112" }),
  SessionConfirmMonthThirteen: fieldConfirm({ card_exp_month: "13" }),
  SessionConfirmCardNumberLetters: fieldConfirm({
    card_number: "4111abcd11111111",
  }),
  SessionConfirmCvcTwoDigits: fieldConfirm({ card_cvc: "12" }),
  // --- raw card in a payment (confirm: true) ---
  PaymentCvcTwoDigits: fieldPayment({ card_cvc: "12" }, rejected),
  PaymentCvcFiveDigits: fieldPayment({ card_cvc: "12345" }, rejected),
  PaymentCvcLetters: fieldPayment({ card_cvc: "abc" }, rejected),
  PaymentMonthThirteen: fieldPayment({ card_exp_month: "13" }, rejected),
  PaymentMonthLetters: fieldPayment({ card_exp_month: "ab" }, rejected),
  PaymentYearThreeDigits: fieldPayment({ card_exp_year: "203" }, rejected),
  PaymentLuhnFailure: fieldPayment(
    { card_number: "4111111111111112" },
    rejected
  ),
  PaymentCardNumberLetters: fieldPayment(
    { card_number: "4111abcd11111111" },
    rejected
  ),
  PaymentPreviousMonth: fieldPayment(
    { card_exp_month: previousMonth, card_exp_year: previousYear },
    rejected
  ),
  PaymentWithoutCvc: fieldPayment({}, anyOf(200, 400), "card_cvc"),
  PaymentExpiresThisMonth: fieldPayment(
    {
      card_exp_month: currentMonth,
      card_exp_year: String(new Date().getFullYear()),
    },
    accepted
  ),
};
