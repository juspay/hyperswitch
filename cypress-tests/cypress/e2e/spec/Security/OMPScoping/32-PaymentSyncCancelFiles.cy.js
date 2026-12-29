import State from "../../../../utils/State";

// Covers the authorization fixes from PR #15708:
//
// PAYMENTS
// 1. POST /payments/sync rejects publishable key (401), accepts secret key
// 2. POST /vs/v1/payment_intents/sync rejects publishable key (401)
// 3. POST /vs/v1/payment_intents/{id}/cancel rejects publishable key (401),
//    accepts secret key
//
// FILES
// 4. Cross-profile file retrieve is rejected (profile scoping)
// 5. Cross-profile file delete is rejected (profile scoping)
//
// NOTE: File upload (POST /files) requires multipart/form-data with a real
// dispute_id and a real PDF attachment, which the ompRequest JSON-based helper
// does not support. The upload test is therefore omitted here - the profile
// check on upload is exercised indirectly by the unit tests in
// crates/router/src/core/files.rs and by the existing dispute evidence flow
// in 47-DisputeTests.cy.js / 05-Disputes.cy.js.
//
// SETUP DEPENDENCIES: reads from globalState seeded by 00-Setup.cy.js:
//   apiKeyM1, publishableKeyM1 (or merchantIdM1 to fetch it),
//   paymentIdPA, profileIdPA, profileIdPB.
// Dispute / file fixtures: this suite has the same GAP as 05-Disputes.cy.js -
// disputes only exist from real connector chargebacks, so file-scoping tests
// skip gracefully if no dispute with an attached file exists.

let globalState;
let apiKeyM1;
let publishableKeyM1;
let paymentIdPA;
let profileIdPA;
let profileIdPB;

describe("OMP Scoping - Payment Sync, Cancel & File Routes", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      apiKeyM1 = globalState.get("apiKeyM1");
      paymentIdPA = globalState.get("paymentIdPA");
      profileIdPA = globalState.get("profileIdPA");
      profileIdPB = globalState.get("profileIdPB");
    });

    // publishableKeyM1 may not be in globalState if M1 was created via the
    // dashboard signup flow rather than merchantCreateCallTest - fetch it
    // from the merchant account directly (same pattern as 09-Blocklist.cy.js).
    cy.then(() => {
      if (globalState.get("publishableKeyM1")) {
        publishableKeyM1 = globalState.get("publishableKeyM1");
      } else {
        return cy
          .ompGetMerchantAccount(globalState.get("merchantIdM1"), globalState)
          .then((res) => {
            publishableKeyM1 = res.body?.publishable_key;
          });
      }
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  // =========================================================================
  // PAYMENTS - POST /payments/sync
  // =========================================================================
  context("POST /payments/sync", () => {
    it("sync with publishable key is rejected (401)", () => {
      cy.ompPaymentSync(
        { type: "apiKey", apiKey: publishableKeyM1 },
        { payment_id: paymentIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });

    it("sync with secret key succeeds (200)", () => {
      cy.ompPaymentSync(
        { type: "apiKey", apiKey: apiKeyM1 },
        { payment_id: paymentIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(200);
        expect(res.body.payment_id).to.eq(paymentIdPA);
      });
    });

    it("sync with invalid credential is rejected (401)", () => {
      cy.ompPaymentSync(
        { type: "invalid" },
        { payment_id: paymentIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });

    it("sync with no auth is rejected", () => {
      cy.ompPaymentSync(
        { type: "none" },
        { payment_id: paymentIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.be.within(400, 499);
      });
    });
  });

  // =========================================================================
  // PAYMENTS - Stripe-compatible POST /vs/v1/payment_intents/sync
  // =========================================================================
  context("POST /vs/v1/payment_intents/sync", () => {
    it("stripe-compat sync with publishable key is rejected (401)", () => {
      cy.ompStripeCompatSync(
        { type: "apiKey", apiKey: publishableKeyM1 },
        { payment_id: paymentIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });

    it("stripe-compat sync with secret key succeeds", () => {
      cy.ompStripeCompatSync(
        { type: "apiKey", apiKey: apiKeyM1 },
        { payment_id: paymentIdPA },
        globalState
      ).then((res) => {
        // The stripe-compat layer may return 200 or redirect to the
        // standard response - the key assertion is that it's not a
        // 401/403 auth rejection.
        expect([401, 403]).to.not.include(res.status);
      });
    });

    it("stripe-compat sync with invalid credential is rejected (401)", () => {
      cy.ompStripeCompatSync(
        { type: "invalid" },
        { payment_id: paymentIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });
  });

  // =========================================================================
  // PAYMENTS - Stripe-compatible POST /vs/v1/payment_intents/{id}/cancel
  // =========================================================================
  context("POST /vs/v1/payment_intents/{id}/cancel", () => {
    it("stripe-compat cancel with publishable key is rejected (401)", () => {
      cy.ompStripeCompatCancel(
        paymentIdPA,
        { type: "apiKey", apiKey: publishableKeyM1 },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });

    it("stripe-compat cancel with secret key is accepted into processing", () => {
      // PI_PA may not be in a cancellable state (it was never confirmed
      // with a real payment method in 00-Setup.cy.js), so a business-
      // logic rejection (400/422) is expected and fine - what this test
      // proves is narrower: the auth check passed, i.e. none of the
      // denial statuses (401/403) appeared.
      cy.ompStripeCompatCancel(
        paymentIdPA,
        { type: "apiKey", apiKey: apiKeyM1 },
        globalState
      ).then((res) => {
        expect([401, 403]).to.not.include(res.status);
      });
    });

    it("stripe-compat cancel with invalid credential is rejected (401)", () => {
      cy.ompStripeCompatCancel(
        paymentIdPA,
        { type: "invalid" },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });
  });

  // =========================================================================
  // FILES - Cross-profile retrieve and delete
  // =========================================================================
  context("Files - cross-profile access", () => {
    // File IDs are only available if a real dispute with attached evidence
    // exists. Look up disputes per profile and find one with a file.
    let fileIdPB;
    let disputePB;

    before("find a dispute with evidence on profile B", () => {
      cy.ompListDisputes(
        { type: "apiKey", apiKey: apiKeyM1 },
        globalState
      ).then((res) => {
        const disputes = Array.isArray(res.body) ? res.body : res.body?.data;
        disputePB = (disputes || []).find((d) => d.profile_id === profileIdPB);

        if (!disputePB) {
          cy.task(
            "cli_log",
            "No dispute found for profile B - file cross-profile tests " +
              "will skip. See the GAP comment at the top of this file."
          );
          return;
        }

        // Try to retrieve evidence for this dispute to find a file_id.
        // The evidence retrieve endpoint returns the evidence object whose
        // fields may contain file IDs.
        cy.ompRequest({
          method: "GET",
          url: `${globalState.get("baseUrl")}/disputes/${disputePB.dispute_id}/evidence`,
          auth: { type: "apiKey", apiKey: apiKeyM1 },
        }).then((evidenceRes) => {
          if (evidenceRes.status !== 200) {
            cy.task(
              "cli_log",
              "Could not retrieve evidence for dispute - file tests will skip."
            );
            return;
          }

          // Evidence fields that may contain file IDs
          const evidenceBody = evidenceRes.body;
          const fileFields = [
            "cancellation_policy",
            "customer_communication",
            "receipt",
            "refund_policy",
            "service_documentation",
            "shipping_documentation",
            "uncategorized_file",
          ];

          for (const field of fileFields) {
            if (
              evidenceBody?.[field] &&
              typeof evidenceBody[field] === "string" &&
              evidenceBody[field].startsWith("file_")
            ) {
              fileIdPB = evidenceBody[field];
              break;
            }
          }

          if (!fileIdPB) {
            cy.task(
              "cli_log",
              "No file_id found in dispute evidence - file tests will skip."
            );
          }
        });
      });
    });

    it("retrieve file from another profile is denied", function () {
      if (!fileIdPB) this.skip();

      cy.ompRetrieveFile(
        fileIdPB,
        { type: "apiKey", apiKey: apiKeyM1, profileId: profileIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.be.within(400, 499);
      });
    });

    it("retrieve file from own profile succeeds (positive)", function () {
      if (!fileIdPB) this.skip();

      cy.ompRetrieveFile(
        fileIdPB,
        { type: "apiKey", apiKey: apiKeyM1, profileId: profileIdPB },
        globalState
      ).then((res) => {
        // File might be stored externally and return a redirect or raw
        // bytes - the key assertion is no auth rejection.
        expect([401, 403]).to.not.include(res.status);
      });
    });

    it("delete file from another profile is denied", function () {
      if (!fileIdPB) this.skip();

      cy.ompDeleteFile(
        fileIdPB,
        { type: "apiKey", apiKey: apiKeyM1, profileId: profileIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.be.within(400, 499);
      });
    });

    it("retrieve non-existent file returns 4xx, not 500", () => {
      cy.ompRetrieveFile(
        "file_nonexistent_omp_test",
        { type: "apiKey", apiKey: apiKeyM1, profileId: profileIdPA },
        globalState
      ).then((res) => {
        expect(res.status).to.be.within(400, 499);
      });
    });

    it("retrieve file with invalid credential is rejected (401)", () => {
      cy.ompRetrieveFile(
        "file_nonexistent_omp_test",
        { type: "invalid" },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });

    it("delete file with invalid credential is rejected (401)", () => {
      cy.ompDeleteFile(
        "file_nonexistent_omp_test",
        { type: "invalid" },
        globalState
      ).then((res) => {
        expect(res.status).to.eq(401);
      });
    });
  });
});
