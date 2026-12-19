import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawPmCreateCall,
  rawPmGetCall,
  rawPmDeleteCall,
  rawPaymentWithTokenCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

const asVolatile = (fixture) => ({ ...fixture, storage_type: "volatile" });

// A rejection must be a real, specific error: a 4xx carrying a structured
// error body, never a 5xx and never the generic HE_00 "Something went wrong".
const expectCleanError = (response, allowedStatuses, label = "") => {
  expect(response.status, `${label} status`).to.be.oneOf(allowedStatuses);
  const error = response.body && response.body.error;
  expect(error, `${label} error body`).to.be.an("object");
  expect(error.code, `${label} error code`).to.be.a("string");
  expect(error.code, `${label} error code`).to.not.equal("HE_00");
  expect(error.message, `${label} error message`).to.be.a("string").and.not.be
    .empty;
  expect(error.message, `${label} error message`).to.not.equal(
    "Something went wrong"
  );
};

// Volatile counterparts of the persistent-only variations in 0002 / 0003 /
// 0004, plus lifecycle behaviour specific to volatile PMs (cache-backed, no
// durable record). Where the service's behaviour is not yet pinned down,
// the assertion is "clean 2xx/4xx, never 5xx" and the observed outcome is
// logged, so the first real run documents it rather than guessing.
describe("Modular Payment Method Service - Volatile storage variations", () => {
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

  const expectCreated = (response) => {
    expect(response.status, "status").to.equal(200);
    expect(response.body.storage_type, "storage_type").to.equal("volatile");
  };

  context("Billing variations", () => {
    it("Volatile card without billing details", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateNoBilling),
        globalState.get("customerId")
      ).then(expectCreated);
    });

    it("Volatile card with partial billing details", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreatePartialBilling),
        globalState.get("customerId")
      ).then(expectCreated);
    });
  });

  context("Card field variations", () => {
    it("Volatile minimal card (required fields only)", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateMinimal),
        globalState.get("customerId")
      ).then(expectCreated);
    });

    it("Volatile card without card_holder_name", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateNoCardHolderName),
        globalState.get("customerId")
      ).then(expectCreated);
    });

    it("Volatile card without CVC and cardholder name", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateNoCvcNoHolder),
        globalState.get("customerId")
      ).then(expectCreated);
    });

    it("Volatile nick_name without holder name", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateNicknameWithoutHolder),
        globalState.get("customerId")
      ).then(expectCreated);
    });

    it("Volatile cardholder name as empty string", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateEmptyHolderName),
        globalState.get("customerId")
      ).then((response) => {
        expect([200, 400, 422]).to.include(response.status);
        if (response.status !== 200) {
          expectCleanError(response, [400, 422], "empty holder name");
        }
      });
    });
  });

  context("Network tokenization", () => {
    it("Volatile card with network tokenization enabled", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateNetworkToken),
        globalState.get("customerId")
      ).then((response) => {
        // Whether tokenization is meaningful for a cache-only PM is not
        // established; require a clean outcome and log which one it is.
        expect([200, 400, 422]).to.include(response.status);
        cy.task(
          "cli_log",
          `volatile + network_tokenization -> ${response.status}`
        );
        if (response.status === 200) {
          expect(response.body.storage_type).to.equal("volatile");
        } else {
          expectCleanError(response, [400, 422], "volatile network token");
        }
      });
    });
  });

  context("Duplicate handling", () => {
    it("Same volatile card created twice for the same customer", () => {
      const customerId = globalState.get("customerId");
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateMinimal),
        customerId
      ).then((first) => {
        expectCreated(first);
        rawPmCreateCall(
          globalState,
          asVolatile(fixtures.pmCreateMinimal),
          customerId
        ).then((second) => {
          expectCreated(second);
          cy.task(
            "cli_log",
            `volatile duplicate: same pm id = ${first.body.id === second.body.id}`
          );
        });
      });
    });

    it("Persistent card then the same card as volatile", () => {
      const customerId = globalState.get("customerId");
      rawPmCreateCall(globalState, fixtures.pmCreateMinimal, customerId).then(
        (persistent) => {
          expect(persistent.status).to.equal(200);
          rawPmCreateCall(
            globalState,
            asVolatile(fixtures.pmCreateMinimal),
            customerId
          ).then((volatile) => {
            expect([200, 400, 409, 422]).to.include(volatile.status);
            if (volatile.status !== 200) {
              expectCleanError(volatile, [400, 409, 422], "persistent->volatile");
            }
            cy.task(
              "cli_log",
              `persistent->volatile duplicate: ${volatile.status}, ` +
                `storage_type=${volatile.body?.storage_type}, ` +
                `same pm id = ${persistent.body.id === volatile.body?.id}`
            );
          });
        }
      );
    });
  });

  context("Lifecycle of a volatile PM", () => {
    it("Create a volatile PM to exercise", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateVolatile),
        globalState.get("customerId")
      ).then((response) => {
        expectCreated(response);
        globalState.set("volatilePmId", response.body.id);
      });
    });

    it("Retrieve the volatile PM by id", () => {
      rawPmGetCall(globalState, globalState.get("volatilePmId")).then(
        (response) => {
          // Verified by hand: a volatile PM is retrievable by id.
          expect(response.status, "status").to.equal(200);
          expect(response.body.storage_type).to.equal("volatile");
        }
      );
    });

    it("Volatile PM in the customer's saved payment methods", () => {
      cy.request({
        method: "GET",
        url: `${globalState.get("pmServiceUrl")}/v1/customers/${globalState.get("customerId")}/saved-payment-methods`,
        headers: {
          "Content-Type": "application/json",
          "x-profile-id": globalState.get("profileId"),
          Authorization: `api-key=${globalState.get("apiKey")}`,
        },
        failOnStatusCode: false,
      }).then((response) => {
        expect(response.status, "status").to.equal(200);
        const listed = (response.body.customer_payment_methods || []).some(
          (pm) => pm.id === globalState.get("volatilePmId")
        );
        // Verified by hand: volatile PMs never appear as saved methods.
        expect(listed, "volatile PM listed as saved").to.equal(false);
      });
    });

    it("Pay with the volatile PM by pm_id", () => {
      rawPaymentWithTokenCall(
        globalState,
        fixtures.modularPmServicePaymentsCall,
        globalState.get("volatilePmId")
      ).then((response) => {
        // A volatile PM has no durable record, so it cannot be paid with by
        // pm_id (only by pm_token). Verified by hand: clean 404 HE_02.
        expectCleanError(response, [404], "volatile pay by pm_id");
        expect(response.body.error.code).to.equal("HE_02");
        expect(response.body.error.message).to.equal(
          "Payment method does not exist in our records"
        );
      });
    });

    it("Delete the volatile PM", () => {
      rawPmDeleteCall(globalState, globalState.get("volatilePmId")).then(
        (response) => {
          // Known product gap (vissues.md): a volatile PM can be retrieved
          // but DELETE answers 404 "does not exist", so it cannot be
          // deleted. Expecting the correct 200 so this keeps failing until
          // that is fixed.
          expect(response.status, "status").to.equal(200);
        }
      );
    });

    it("Retrieve the volatile PM again after delete -> clean not-found", () => {
      rawPmGetCall(globalState, globalState.get("volatilePmId")).then(
        (response) => {
          expectCleanError(response, [404], "GET after delete");
        }
      );
    });

    it("Delete the already-deleted volatile PM -> clean not-found", () => {
      rawPmDeleteCall(globalState, globalState.get("volatilePmId")).then(
        (response) => {
          expectCleanError(response, [404], "DELETE after delete");
        }
      );
    });
  });

  // Mandates and 3DS are not expected to work on a volatile (cache-only) PM;
  // what is checked here is that the service says so with a specific error
  // rather than a 5xx or a generic one — or, if it does allow it, that the
  // outcome is observed and logged.
  context("Volatile PM with mandates and 3DS", () => {
    it("Create a volatile PM for mandate / 3DS attempts", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreate3dsChallenge),
        globalState.get("customerId")
      ).then((response) => {
        expectCreated(response);
        globalState.set("volatileMandatePmId", response.body.id);
      });
    });

    it("CIT payment establishing a mandate against a volatile PM", () => {
      rawPaymentWithTokenCall(
        globalState,
        fixtures.citEstablishMandate,
        globalState.get("volatileMandatePmId")
      ).then((response) => {
        // Verified by hand: pm_id cannot address a volatile PM, so this is
        // the same clean 404 HE_02 as a plain payment.
        expectCleanError(response, [404], "volatile + mandate");
        expect(response.body.error.code).to.equal("HE_02");
      });
    });

    it("3DS payment against a volatile PM", () => {
      rawPaymentWithTokenCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          authentication_type: "three_ds",
        },
        globalState.get("volatileMandatePmId")
      ).then((response) => {
        // Verified by hand: clean 404 HE_02. (One Cypress run saw a 500
        // here that did not reproduce manually in 5 attempts — treated as
        // transient, not pinned.)
        expectCleanError(response, [404], "volatile + 3ds");
        expect(response.body.error.code).to.equal("HE_02");
      });
    });
  });

  // DEFAULT_PAYMENT_METHOD_STORE_TTL is one day, so a real expiry cannot be
  // waited out in a spec; this pins the error for a token that does not
  // resolve to any stored volatile record instead.
  context("Unknown / expired volatile token", () => {
    it("Token details for a token that does not exist -> clean not-found", () => {
      cy.request({
        method: "GET",
        url: `${globalState.get("pmServiceUrl")}/v1/payment-methods/token/token_does_not_exist_0000/details`,
        headers: {
          "Content-Type": "application/json",
          "x-profile-id": globalState.get("profileId"),
          Authorization: `api-key=${globalState.get("apiKey")}`,
        },
        failOnStatusCode: false,
      }).then((response) => {
        expectCleanError(response, [400, 404], "unknown token");
      });
    });
  });

  context("Volatile validations", () => {
    it("Volatile card with invalid card number", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateInvalidCardData.invalidCardNumber),
        globalState.get("customerId")
      ).then((response) => {
        expectCleanError(response, [400, 422], "invalid card number");
        // 4242424242424241 fails the Luhn check, which surfaces as a JSON
        // deserialize error — not the "invalid card number length" message
        // a too-short number like "1234" gets.
        expect(response.body.error.message).to.contain("card number invalid");
      });
    });

    // Known product bug (vissues.md): the volatile path skips expiry
    // validation. Persistent rejects month 13 with 400 IR_16 "Invalid Expiry
    // Month"; volatile returns 200. Kept failing on purpose.
    it("Volatile card with invalid expiry month", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateInvalidCardData.invalidExpMonth),
        globalState.get("customerId")
      ).then((response) => {
        expectCleanError(response, [400, 422], "invalid expiry month");
        expect(response.body.error.message).to.contain("Invalid Expiry Month");
      });
    });

    // Same bug: persistent rejects 01/2020 with 400 IR_16 "Invalid Expiry
    // Year"; volatile returns 200.
    it("Volatile card with expired date", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateExpiredCard),
        globalState.get("customerId")
      ).then((response) => {
        expectCleanError(response, [400, 422], "expired card");
        expect(response.body.error.message).to.contain("Invalid Expiry Year");
      });
    });

    it("Volatile with payment_method_data mismatched with type", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(
          fixtures.pmCreateInvalidEnumValues.paymentMethodDataMismatchedWithType
        ),
        globalState.get("customerId")
      ).then((response) => {
        expectCleanError(response, [400, 422], "mismatched type/data");
      });
    });

    it("Volatile with a nonexistent customer_id", () => {
      rawPmCreateCall(
        globalState,
        asVolatile(fixtures.pmCreateMinimal),
        "0a_cus_does_not_exist_0000000000000000"
      ).then((response) => {
        expectCleanError(response, [400, 404], "nonexistent customer");
        expect(response.body.error.message).to.contain(
          "Customer does not exist in our records"
        );
      });
    });
  });
});
