import State from "../../../../utils/State";
import { OMP_ERRORS } from "../../../configs/Security/Commons";

// Covers cached profile reads and the connector-agnostic MIT toggle.
// Profile reads are cached; cached profile reads must still enforce
// merchant ownership, and the connector-agnostic MIT toggle must use the
// authenticated processor merchant for its profile lookup.
//
// Routes (verified): GET/POST /account/{account_id}/business_profile/{profile_id},
// POST .../toggle_connector_agnostic_mit - both ApiKeyAuth or JWTAuth,
// cfg #[cfg(all(feature = "olap", feature = "v1"))].
let globalState;
let apiKeyM1;
let apiKeyM2;
let merchantIdM1;
let merchantIdM2;
let profileIdPA;
let profileIdPB;
let jwtPA;
let adminApiKey;

describe("OMP Scoping - Business Profile", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      apiKeyM1 = globalState.get("apiKeyM1");
      apiKeyM2 = globalState.get("apiKeyM2");
      merchantIdM1 = globalState.get("merchantIdM1");
      merchantIdM2 = globalState.get("merchantIdM2");
      profileIdPA = globalState.get("profileIdPA");
      profileIdPB = globalState.get("profileIdPB");
      jwtPA = globalState.get("userInfoTokenPA");
      adminApiKey = globalState.get("adminApiKey");
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  function fetchProfilePB() {
    return () =>
      cy.ompRetrieveBusinessProfile(
        merchantIdM1,
        profileIdPB,
        { type: "apiKey", apiKey: apiKeyM1 },
        globalState
      );
  }

  function assertCrossProfileReadDenied(res) {
    const { status, code, message } = OMP_ERRORS.JWT_MERCHANT_MISMATCH;
    expect(res.status).to.eq(status);
    expect(res.body?.error?.code).to.eq(code);
    expect(res.body?.error?.message).to.eq(message);
    expect(res.body).to.not.have.any.keys(
      "profile_id",
      "webhook_details",
      "metadata"
    );
  }

  it("cached profile read never leaks PB through M2's route/creds", () => {
    // Warm the cache via a legitimate M1 read first.
    cy.ompRetrieveBusinessProfile(
      merchantIdM1,
      profileIdPB,
      { type: "apiKey", apiKey: apiKeyM1 },
      globalState
    ).then((warmRes) => {
      expect(warmRes.status).to.eq(200);
    });

    cy.ompRetrieveBusinessProfile(
      merchantIdM2,
      profileIdPB,
      { type: "apiKey", apiKey: apiKeyM2 },
      globalState
    ).then((res) => {
      expect(res.status).to.be.within(400, 499);
      expect(res.body?.profile_id).to.not.eq(profileIdPB);
    });
  });

  it("MIT toggle blocked cross-merchant, PB toggle unchanged", () => {
    cy.ompAssertDeniedAndUnchanged({
      fetch: fetchProfilePB(),
      negativeRequest: () =>
        cy.ompToggleConnectorAgnosticMit(
          merchantIdM2,
          profileIdPB,
          { type: "apiKey", apiKey: apiKeyM1 },
          { enabled: true },
          globalState
        ),
    });
  });

  it("update rejects cross-profile path, PB unchanged (JWT, same merchant)", function () {
    if (!jwtPA) this.skip();
    // Everything above is M1-vs-M2 (cross-merchant, API key). This is the
    // PA-vs-PB case within the SAME merchant - JWTAuthMerchantAndProfileFromRoute
    // requires the JWT's own profile to equal the path profile_id, so PA's
    // JWT must be denied here even though the account_id (M1) matches.
    // Confirmed live: this comes back as 401 IR_17 "Access forbidden,
    // invalid JWT token was used" - the SAME auth-layer rejection used for
    // a merchant_id mismatch (OMP_ERRORS.JWT_MERCHANT_MISMATCH), not the
    // separate 400 IR_16 validate_profile_id_from_auth_layer check used
    // elsewhere (Payments/MCA) - JWTAuthMerchantAndProfileFromRoute
    // apparently funnels both its merchant_id and profile_id comparisons
    // through one shared rejection path.
    cy.ompAssertDeniedAndUnchanged({
      fetch: fetchProfilePB(),
      negativeRequest: () =>
        cy.ompUpdateBusinessProfile(
          merchantIdM1,
          profileIdPB,
          { type: "jwt", token: jwtPA, profileId: profileIdPA },
          { profile_name: "Should be rejected" },
          globalState
        ),
      // Confirmed live - same generic JWT profile-mismatch path as the
      // Payments retrieve test, not specific to Business Profile.
      expectedError: OMP_ERRORS.JWT_MERCHANT_MISMATCH,
    });
  });

  it("PA can update its own business profile (JWT, positive)", function () {
    if (!jwtPA) this.skip();
    cy.ompUpdateBusinessProfile(
      merchantIdM1,
      profileIdPA,
      { type: "jwt", token: jwtPA, profileId: profileIdPA },
      { profile_name: "OMP Scoping Test PA" },
      globalState
    ).then((res) => {
      expect(res.status).to.eq(200);
    });
  });

  it("retrieve rejects cross-profile path (JWT, same merchant)", function () {
    if (!jwtPA) this.skip();
    // JWTAndEmbeddedAuth.profile_id_from_route requires the token's own
    // profile to equal the path profile_id, same as the update case above.
    cy.ompRetrieveBusinessProfile(
      merchantIdM1,
      profileIdPB,
      { type: "jwt", token: jwtPA },
      globalState
    ).then(assertCrossProfileReadDenied);
  });

  it("PA can retrieve its own business profile (JWT, positive)", function () {
    if (!jwtPA) this.skip();
    cy.ompRetrieveBusinessProfile(
      merchantIdM1,
      profileIdPA,
      { type: "jwt", token: jwtPA },
      globalState
    ).then((res) => {
      expect(res.status).to.eq(200);
      expect(res.body.profile_id).to.eq(profileIdPA);
    });
  });

  it("PA embedded token can retrieve PA but not PB", () => {
    cy.ompIssueEmbeddedToken(
      { type: "apiKey", apiKey: apiKeyM1, profileId: profileIdPA },
      globalState
    ).then((tokenRes) => {
      expect(tokenRes.status, "issue embedded token").to.eq(200);
      const embeddedAuth = { type: "jwt", token: tokenRes.body.token };

      cy.ompRetrieveBusinessProfile(
        merchantIdM1,
        profileIdPA,
        embeddedAuth,
        globalState
      ).then((res) => {
        expect(res.status).to.eq(200);
        expect(res.body.profile_id).to.eq(profileIdPA);
      });

      cy.ompRetrieveBusinessProfile(
        merchantIdM1,
        profileIdPB,
        embeddedAuth,
        globalState
      ).then(assertCrossProfileReadDenied);
    });
  });

  it("API key can retrieve PB regardless of X-Profile-Id (positive)", () => {
    // Merchant API keys are not profile-scoped, so the header must not
    // restrict which of the merchant's profiles can be read.
    cy.ompRetrieveBusinessProfile(
      merchantIdM1,
      profileIdPB,
      { type: "apiKey", apiKey: apiKeyM1, profileId: profileIdPA },
      globalState
    ).then((res) => {
      expect(res.status).to.eq(200);
      expect(res.body.profile_id).to.eq(profileIdPB);
    });
  });

  it("M1 can read and toggle PB's own profile (positive)", () => {
    cy.ompRetrieveBusinessProfile(
      merchantIdM1,
      profileIdPB,
      { type: "apiKey", apiKey: apiKeyM1 },
      globalState
    ).then((res) => {
      expect(res.status).to.eq(200);
    });

    cy.ompToggleConnectorAgnosticMit(
      merchantIdM1,
      profileIdPB,
      { type: "apiKey", apiKey: apiKeyM1 },
      { enabled: true },
      globalState
    ).then((res) => {
      expect(res.status).to.eq(200);
    });
  });

  it("retrieving a non-existent profile returns 404", () => {
    cy.ompRetrieveBusinessProfile(
      merchantIdM1,
      "pro_nonexistent_omp_test",
      { type: "apiKey", apiKey: apiKeyM1 },
      globalState
    ).then((res) => {
      expect(res.status).to.eq(404);
    });
  });

  it("invalid credential on profile read is rejected", () => {
    cy.ompRetrieveBusinessProfile(
      merchantIdM1,
      profileIdPB,
      { type: "invalid" },
      globalState
    ).then((res) => {
      expect(res.status).to.eq(401);
    });
  });

  context("Authorization over time (R6) - deleted profile", () => {
    it("a deleted profile is rejected via api-key + X-Profile-Id, not silently defaulted", () => {
      // Create a throwaway profile, delete it, then confirm the auth
      // layer itself (not just the resource lookup) correctly rejects
      // the deleted profile id rather than silently falling back to the
      // merchant's default profile or another profile.
      cy.ompCreateBusinessProfileRaw(
        merchantIdM1,
        { type: "apiKey", apiKey: apiKeyM1 },
        { profile_name: `omp_scoping_throwaway_${Date.now()}` },
        globalState
      ).then((createRes) => {
        expect(createRes.status, "throwaway profile create").to.eq(200);
        const throwawayProfileId = createRes.body?.profile_id;

        cy.ompDeleteBusinessProfile(
          merchantIdM1,
          throwawayProfileId,
          // profile_delete is &auth::AdminApiAuth ONLY (profiles.rs:380) -
          // a plain merchant api key isn't accepted at all. Confirmed
          // live: using apiKeyM1 here returned 400, not the 200 this
          // setup step needs.
          { type: "adminApiKey", apiKey: adminApiKey },
          globalState
        ).then((deleteRes) => {
          expect(deleteRes.status, "throwaway profile delete").to.eq(200);

          cy.ompRetrieveBusinessProfile(
            merchantIdM1,
            throwawayProfileId,
            { type: "apiKey", apiKey: apiKeyM1, profileId: throwawayProfileId },
            globalState
          ).then((res) => {
            expect(
              res.status,
              "a deleted profile id in X-Profile-Id must be rejected, not silently defaulted"
            ).to.be.within(400, 499);
          });
        });
      });
    });
  });
});
