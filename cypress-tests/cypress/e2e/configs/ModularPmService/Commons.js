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
  // 0031: a saved card used for the update, default and eligibility checks.
  PmCreateUsagePattern: {
    Request: cardPm("persistent", baseCard("4000056655674004")),
    Response: { status: 200, body: { storage_type: "persistent" } },
  },
};

export const pmGet = {
  // After the update-saved-payment-method call in 0031 (holder name and nick name
  // from the pm update fixture).
  PmGetAfterUpdate: {
    Response: {
      status: 200,
      body: {
        payment_method_data: {
          card: { card_holder_name: "Gaurav Rawat", nick_name: "Primary Card" },
        },
      },
    },
  },
};

export const pmSavedList = {
  // How many cards the player has saved.
  PmSavedListOne: { Response: { status: 200 }, Configs: { EXPECT_COUNT: 1 } },
};

const player = {
  name: cardHolder,
  email: "venkata.karthik@example.com",
  phone: "999999999",
  phone_country_code: "+65",
};

export const pmCustomer = {
  // 0031: a customer looked up by id and by reference id.
  PmCustomerUsagePattern: {
    Request: player,
    Response: { status: 200, body: {} },
    Configs: { REFERENCE_ID_KEY: "usageReferenceId" },
  },
  PmCustomerRetrieveById: { Response: { status: 200, body: {} } },
  PmCustomerRetrieveByReference: {
    Response: { status: 200, body: {} },
    Configs: { BY_REFERENCE_KEY: "usageReferenceId" },
  },
  PmCustomerRetrieveUnknownId: {
    Response: { status: [400, 404], body: {} },
    Configs: { CUSTOMER_ID: "12_cus_00000000000000000000000000000000" },
  },
  PmCustomerRetrieveUnknownReference: {
    Response: { status: [400, 404], body: {} },
    Configs: { REFERENCE_ID: "no_such_reference_id_0000" },
  },
};

// 0031: the payment the eligibility check runs against, and the check itself.
export const pmEligibility = {
  Intent: {
    Request: {
      amount: 6500,
      currency: "USD",
      confirm: false,
      payment_method: undefined,
      session_expiry: 900,
    },
    Response: { status: 200, body: { status: "requires_payment_method" } },
    Configs: {},
  },
  SavedCardAllowed: {
    Request: { payment_method_type: "card" },
    Response: { status: 200, body: {} },
  },
};
