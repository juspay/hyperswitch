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

// Error response the service is expected to return. Json deserialize errors
// carry a position suffix, so those messages are matched by substring
// (`defaultErrorHandler` does the same).
const failed = (status, code, message) => ({
  status,
  body: { error: { code, message } },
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
  PmCreateInvalidCardNumber: {
    Request: cardPm("persistent", baseCard("4242424242424241")),
    Response: failed(400, "IR_06", "card number invalid"),
  },
};

// 0021: merchant-scoped fingerprint beyond 0020 (own merchant, flag on and off).
// A card is used once per customer, so a duplicate only appears where an entry
// says so.
const fpPersistent = (number, overrides = {}) =>
  cardPm("persistent", baseCard(number, overrides));
const fpCreated = { status: 200, body: { storage_type: "persistent" } };

export const pmFingerprint = {
  // The fingerprint depends on the card number: the same number with another
  // holder name, expiry and CVC for another customer is a new payment method
  // with the same fingerprint_id.
  CardBase: {
    Request: fpPersistent("4000056655668105"),
    Response: fpCreated,
    Configs: { SAVE_AS: "fpBasePmId", FINGERPRINT_SAVE_AS: "fpBase" },
  },
  CardOtherHolderAndExpiry: {
    Request: fpPersistent("4000056655668105", {
      card_holder_name: "Other Holder",
      card_exp_month: "12",
      card_exp_year: "2031",
      card_cvc: "999",
    }),
    Response: fpCreated,
    Configs: { DIFFERENT_PM_FROM: "fpBasePmId", FINGERPRINT_SAME_AS: "fpBase" },
  },
  // A card that is saved, paid and read back.
  CardPaid: {
    Request: fpPersistent("4000056655668204"),
    Response: fpCreated,
    Configs: { SAVE_AS: "fpPaidPmId", FINGERPRINT_SAVE_AS: "fpPaid" },
  },
  // Deleted and created again: a new payment method, the same fingerprint.
  CardToDelete: {
    Request: fpPersistent("4000056655668303"),
    Response: fpCreated,
    Configs: { SAVE_AS: "fpDeletedPmId", FINGERPRINT_SAVE_AS: "fpDeleted" },
  },
  CardRecreated: {
    Request: fpPersistent("4000056655668303"),
    Response: fpCreated,
    Configs: {
      DIFFERENT_PM_FROM: "fpDeletedPmId",
      FINGERPRINT_SAME_AS: "fpDeleted",
    },
  },
  // Created while the flag is off: no fingerprint. Created again once it is
  // on, the duplicate resolves to the same payment method.
  CardWhileOff: {
    Request: fpPersistent("4000056655668402"),
    Response: { status: 200, body: { fingerprint_id: null } },
    Configs: { SAVE_AS: "fpOffPmId" },
  },
  CardWhileOffThenOn: {
    Request: fpPersistent("4000056655668402"),
    Response: { status: 200, body: {} },
    Configs: { SAME_PM_AS: "fpOffPmId" },
  },
  // A different card created once the flag is back on has a fingerprint.
  CardAfterFlagOn: {
    Request: fpPersistent("4000056655668501"),
    Response: fpCreated,
    Configs: { FINGERPRINT_SAVE_AS: "fpAfterOn" },
  },
  // The first card of this spec for another merchant: the fingerprint is
  // scoped to the merchant, so it differs.
  CardBaseOtherMerchant: {
    Request: fpPersistent("4000056655668105"),
    Response: fpCreated,
    Configs: {
      FINGERPRINT_SAVE_AS: "fpOtherMerchant",
      FINGERPRINT_DIFFERENT_FROM: "fpBase",
    },
  },
  // Reads and delete that go with them.
  GetPaidCard: {
    Response: { status: 200, body: { storage_type: "persistent" } },
    Configs: { FINGERPRINT_SAME_AS: "fpPaid" },
  },
  // With the flag off a card saved with a fingerprint reads back without it:
  // the flag decides what is returned, not what is stored.
  GetPaidCardFlagOff: {
    Response: {
      status: 200,
      body: { storage_type: "persistent", fingerprint_id: null },
    },
  },
  DeleteCard: {
    Response: { status: 200, body: {} },
    Configs: { PM_ID_KEY: "fpDeletedPmId" },
  },
};
