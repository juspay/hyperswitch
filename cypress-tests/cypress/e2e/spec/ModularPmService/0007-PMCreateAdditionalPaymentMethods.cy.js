import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { rawPmCreateCall } from "../../../utils/modularPmServiceRaw";

let globalState;

// Every case here was run by hand against integ.hyperswitch.io first (see
// vtracker.md "Volatile storage — non-card method classification"); the
// assertions pin exactly what the server returned, so a change in either
// direction fails the test instead of passing silently.
//
// `PaymentMethodCreateData` (crates/api_models/src/payment_methods.rs) only
// has card, proxy_card, bank_debit, wallet and bank_redirect — the v1-style
// method families (UPI, crypto, voucher, gift card, pay later, ...) are not
// storable through this service at all.
describe("Modular Payment Method Service - PM Create: additional payment method types", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
        specShouldSkip = true;
        return;
      }
    });
  });

  beforeEach(function () {
    if (specShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  const withStorage = (fixture, storageType) => ({
    ...fixture,
    storage_type: storageType,
  });

  // Fixture-only helper keys must not be sent to the server.
  const wireBody = ({ variant, expectedMessage, ...body }) => body;

  const create = (fixture, storageType) =>
    rawPmCreateCall(
      globalState,
      withStorage(wireBody(fixture), storageType),
      globalState.get("customerId")
    );

  const supported = fixtures.pmCreateAdditionalMethods.supported;

  // [label, fixture key, volatile allowed?]
  const supportedCases = [
    ["Bank Debit - ACH", "bankDebitAch", true],
    ["Bank Redirect - Bancontact Card", "bankRedirectBancontactCard", false],
    ["Proxy Card", "proxyCard", false],
    ["Wallet - PayPal", "walletPaypal", false],
  ];

  context("Persistent storage - supported method families", () => {
    supportedCases.forEach(([label, key]) => {
      it(`Create a persistent ${label} payment method`, () => {
        create(supported[key], "persistent").then((response) => {
          expect(response.status, "status").to.equal(200);
          expect(response.body.payment_method_type, "type").to.equal(
            supported[key].payment_method_type
          );
          expect(response.body.payment_method_subtype, "subtype").to.equal(
            supported[key].payment_method_subtype
          );
          expect(response.body.storage_type, "storage_type").to.equal(
            "persistent"
          );
        });
      });
    });
  });

  context("Volatile storage - only some families allow it", () => {
    supportedCases.forEach(([label, key, volatileAllowed]) => {
      if (volatileAllowed) {
        it(`Create a volatile ${label} payment method`, () => {
          create(supported[key], "volatile").then((response) => {
            expect(response.status, "status").to.equal(200);
            expect(response.body.storage_type, "storage_type").to.equal(
              "volatile"
            );
          });
        });
      } else {
        it(`Volatile ${label} is rejected (persistent-only family)`, () => {
          create(supported[key], "volatile").then((response) => {
            expect(response.status, "status").to.equal(422);
            expect(response.body.error.code, "code").to.equal("IR_29");
            expect(response.body.error.message, "message").to.match(
              /cannot be created as volatile/
            );
          });
        });
      }
    });
  });

  context("Unsupported payment_method_data variants", () => {
    Object.entries(fixtures.pmCreateAdditionalMethods.unsupportedVariants).forEach(
      ([key, fixture]) => {
        ["persistent", "volatile"].forEach((storageType) => {
          it(`${key} (${storageType}) is rejected - "${fixture.variant}" is not a payment_method_data variant`, () => {
            create(fixture, storageType).then((response) => {
              expect(response.status, "status").to.equal(400);
              expect(response.body.error.code, "code").to.equal("IR_06");
              expect(response.body.error.message, "message").to.contain(
                `unknown variant \`${fixture.variant}\``
              );
              expect(response.body.error.message, "message").to.contain(
                "`card`, `proxy_card`, `bank_debit`, `wallet`, `bank_redirect`"
              );
            });
          });
        });
      }
    );

    it("bank_redirect with the ideal subtype is rejected - only bancontact_card exists", () => {
      const fixture =
        fixtures.pmCreateAdditionalMethods.unsupportedSubtypes
          .bankRedirectIdeal;
      create(fixture, "persistent").then((response) => {
        expect(response.status, "status").to.equal(400);
        expect(response.body.error.code, "code").to.equal("IR_06");
        expect(response.body.error.message, "message").to.contain(
          "unknown variant `ideal`, expected `bancontact_card`"
        );
      });
    });
  });

  // Needs a Google Pay resource / Apple Pay certificate on the profile. The
  // test merchant has neither, so what is pinned is the clean rejection.
  context("Wallets without merchant configuration", () => {
    Object.entries(fixtures.pmCreateAdditionalMethods.unconfiguredWallets).forEach(
      ([key, fixture]) => {
        it(`${key} is rejected with a clear configuration error`, () => {
          create(fixture, "persistent").then((response) => {
            expect(response.status, "status").to.equal(422);
            expect(response.body.error.code, "code").to.equal("IR_06");
            expect(response.body.error.message, "message").to.contain(
              fixture.expectedMessage
            );
          });
        });
      }
    );
  });
});
