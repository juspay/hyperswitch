#!/usr/bin/env python3
"""Feature flows that the spec-wide run could only reach as errors, sent to both routers in step.

Covers declined payments, 3DS and wallet redirects (completed through the dummy connector's own pages),
cancelling a payment, refunds, payouts, disputes, mandates, and the dashboard's filtered lists, which are
the queries that join tables. Disputes and mandates cannot be produced by the dummy connector, so those
rows are seeded by SQL on both sides and then read through the API; such steps are tagged "seeded".

Everything runs under the dashboard user's own merchant, so the same data is reachable with the API key
and with the login token.

Usage: parity/features.py        writes parity/features.json
"""
import importlib.util
import os
import re
import subprocess
import sys
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("harness", os.path.join(HERE, "harness.py"))
h = importlib.util.module_from_spec(spec)
spec.loader.exec_module(h)
h.S.clear()
step, SFX, T0, T1 = h.step, h.SFX, h.T0, h.T1
ADMIN_HEADERS = {"Authorization": "admin-api-key=" + h.ADMIN, "api-key": h.ADMIN}


def seed_env(name, side, env):
    """A fresh dashboard user, and so a fresh merchant, on each side for every run, so both sides start
    from the same state. Returns its login token, an API key and the default profile."""
    import json
    base = side["base"]
    user = {"email": f"features_{SFX}@example.com", "password": h.test_user()["password"]}
    _, signup = h.http(base, "POST", "/user/signup", {}, user)
    _, final = h.http(base, "GET", "/user/2fa/terminate?skip_two_factor_auth=true", {"Authorization": "Bearer " + signup["token"]}, None)
    _, me = h.http(base, "GET", "/user", {"Authorization": "Bearer " + final["token"]}, None)
    env["JWT"], env["JM"] = final["token"], me["merchant_id"]
    jm = env["JM"]
    _, acct = h.http(base, "GET", f"/accounts/{jm}", ADMIN_HEADERS, None)
    _, key = h.http(base, "POST", f"/api_keys/{jm}", ADMIN_HEADERS, {"name": "features " + SFX, "expiration": "never"})
    return {"JWT": env["JWT"], "JM": jm, "M": jm, "KEY": key["api_key"], "PROFILE": acct["default_profile"], "ORGID": acct.get("organization_id", ""),
            "CUST": "cus_feat_" + SFX, "PORT": base.rsplit(":", 1)[1]}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None


def get(url):
    try:
        r = urllib.request.build_opener(NoRedirect).open(urllib.request.Request(url), timeout=60)
        return r.status, dict(r.headers), r.read().decode(errors="replace")
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read().decode(errors="replace")


def complete_redirect(var):
    """Do what the shopper's browser does: open the redirect page, approve on the dummy connector's
    page, and follow the connector's redirect back into the router."""
    def run(name, side, env):
        st, _, html = get(env.get(var, ""))
        m = re.search(r"dummy-connector/authorize/([\w-]+)", html)
        if not m:
            return st, {"stage": "redirect page", "found_connector_page": False}
        st, hd, _ = get(f"http://localhost:{env['PORT']}/dummy-connector/complete/{m.group(1)}?confirm=true")
        back = hd.get("location") or hd.get("Location") or ""
        if not back:
            return st, {"stage": "connector approval", "redirected": False}
        st, hd, _ = get(back)
        final = hd.get("location") or hd.get("Location") or ""
        return st, {"stage": "back in the router", "final_status": (re.search(r"[?&]status=(\w+)", final) or [None, None])[1],
                    "returned_to_merchant_url": final.split("?")[0]}
    return run


def sql(statements):
    """Run SQL on this side's database, with {NAME} replaced from this side's captured values."""
    def run(name, side, env):
        text = h.fill(statements, env)
        r = subprocess.run([os.path.join(os.path.dirname(HERE), "psql.sh"), "-c", text], env=dict(os.environ, PGDATABASE=side["db"]), capture_output=True, text=True)
        return (200, {"seeded": True}) if r.returncode == 0 else (500, {"seeded": False, "error": r.stderr.strip()[:300]})
    return run


def card(number):
    return {"card": dict(h.CARD, card_number=number)}


WALLET = {"payment_method": "wallet", "payment_method_types": [{"payment_method_type": "paypal", "minimum_amount": 1, "maximum_amount": 68607706, "recurring_enabled": True, "installment_payment_enabled": True}]}
PAYOUT = {"amount": 1000, "currency": "USD", "customer_id": "{CUST}", "payout_type": "card", "confirm": False,
          "payout_method_data": {"card": {"card_number": "4242424242424242", "expiry_month": "10", "expiry_year": "2030", "card_holder_name": "Feature User"}},
          "billing": h.BILLING, "entity_type": "Individual", "description": "feature payout", "profile_id": "{PROFILE}"}

# --- setup ---
step("POST /account/{M}/connectors", "api", dict(h.connector("stripe_test", "feat_" + SFX), payment_methods_enabled=h.PMS + [WALLET]), cap={"MCA": "merchant_connector_id"})
step("POST /customers", "api", {"customer_id": "{CUST}", "email": "feature@example.com", "name": "Feature User"})
# --- payments in every state the dummy connector can produce ---
step("POST /payments", "api", h.payment(), cap={"PAY1": "payment_id"}, tag="succeeded")
step("POST /payments", "api", h.payment(amount=9900, currency="EUR"), cap={"PAY2": "payment_id"}, tag="succeeded, second")
step("POST /payments", "api", h.payment(payment_method_data=card("4000000000009987")), cap={"PAYD": "payment_id"}, tag="declined card")
step("GET /payments/{PAYD}", "api", query={"expand_attempts": "true"}, tag="declined card, retrieve")
step("POST /payments", "api", h.payment(authentication_type="three_ds", payment_method_data=card("4000003800000446")), cap={"PAY3DS": "payment_id", "R3DS": "next_action.redirect_to_url"}, tag="3DS, awaiting customer")
step("GET /redirect", "none", fn=complete_redirect("R3DS"), tag="3DS, customer approves")
step("GET /payments/{PAY3DS}", "api", tag="3DS, after approval")
step("POST /payments", "api", h.payment(payment_method="wallet", payment_method_type="paypal", payment_method_data={"wallet": {"paypal_redirect": {}}}), cap={"PAYW": "payment_id", "RW": "next_action.redirect_to_url"}, tag="wallet, awaiting customer")
step("GET /redirect", "none", fn=complete_redirect("RW"), tag="wallet, customer approves")
step("GET /payments/{PAYW}", "api", tag="wallet, after approval")
step("POST /payments", "api", h.payment(confirm=False, payment_method=None, payment_method_type=None, payment_method_data=None), cap={"PAYC": "payment_id"}, tag="created, to cancel")
step("POST /payments/{PAYC}/cancel", "api", {"cancellation_reason": "requested_by_customer"}, tag="cancel")
step("GET /payments/{PAYC}", "api", tag="cancelled, retrieve")
# --- refunds: partial, then the rest, then one too many ---
step("POST /refunds", "api", {"payment_id": "{PAY1}", "amount": 1000, "reason": "partial"}, cap={"REF1": "refund_id"}, tag="partial refund")
step("POST /refunds", "api", {"payment_id": "{PAY1}", "amount": 5540, "reason": "remainder"}, cap={"REF2": "refund_id"}, tag="refund of the remainder")
step("POST /refunds", "api", {"payment_id": "{PAY1}", "amount": 1, "reason": "over"}, tag="refund beyond the amount")
step("GET /refunds/{REF2}", "api")
# --- payouts (created and listed; fulfilling one needs a real payout connector) ---
step("POST /payouts/create", "api", PAYOUT, cap={"PO1": "payout_id"}, tag="create")
step("POST /payouts/create", "api", dict(PAYOUT, amount=2500, currency="EUR"), cap={"PO2": "payout_id"}, tag="create, second")
step("GET /payouts/{PO1}", "api")
step("PUT /payouts/{PO1}", "api", {"description": "updated payout", "payout_id": "{PO1}"})
step("POST /payouts/{PO2}/cancel", "api", {"payout_id": "{PO2}"})
step("POST /payouts/{PO1}/confirm", "api", {"payout_id": "{PO1}"}, tag="confirm, no payout connector")
step("GET /payouts/list", "api", query={"limit": 10}, tag="list, joins three tables")
step("POST /payouts/list", "api", {"limit": 10, "currency": ["USD", "EUR"]}, tag="filtered list, joins")
step("POST /payouts/filter", "api", {"start_time": T0, "end_time": T1})
# --- disputes: rows seeded by SQL, then read through the API ---
step("SQL /seed/disputes", "none", fn=sql("""
    DELETE FROM dispute WHERE dispute_id IN ('dp_feat_a_{SFX}', 'dp_feat_b_{SFX}');
    INSERT INTO dispute (dispute_id, amount, currency, dispute_stage, dispute_status, payment_id, attempt_id, merchant_id, connector_status, connector_dispute_id,
                         connector_reason, connector_reason_code, challenge_required_by, connector_created_at, created_at, modified_at, connector, evidence,
                         profile_id, merchant_connector_id, dispute_amount, organization_id, dispute_currency, processor_merchant_id)
    VALUES ('dp_feat_a_{SFX}', '6540', 'USD', 'dispute', 'dispute_opened', '{PAY1}', '{PAY1}_1', '{M}', 'needs_response', 'cd_feat_a_{SFX}',
            'fraudulent', 'F01', '2027-01-15 00:00:00', '2026-12-19 08:00:00', '2026-12-20 09:00:00.111111', '2026-12-20 09:00:00.111111', 'stripe_test', '{}',
            '{PROFILE}', '{MCA}', 6540, '{ORGID}', 'USD', '{M}'),
           ('dp_feat_b_{SFX}', '9900', 'EUR', 'pre_arbitration', 'dispute_won', '{PAY2}', '{PAY2}_1', '{M}', 'won', 'cd_feat_b_{SFX}',
            'product_not_received', 'P02', NULL, '2026-12-18 08:00:00', '2026-12-20 09:05:00.222222', '2026-12-20 09:05:00.222222', 'stripe_test', '{"shipping_tracking_number": "TRACK123"}',
            '{PROFILE}', '{MCA}', 9900, '{ORGID}', 'EUR', '{M}');""".replace("{SFX}", SFX)), tag="seeded: two disputes")
step("GET /disputes/dp_feat_a_" + SFX, "api", tag="seeded dispute, retrieve")
step("GET /disputes/list", "api", query={"limit": 10}, tag="seeded disputes, list")
step("GET /disputes/list", "api", query={"limit": 10, "dispute_status": "dispute_won"}, tag="seeded disputes, list by status")
step("GET /disputes/profile/list", "api", query={"limit": 10}, tag="seeded disputes, profile list")
step("GET /disputes/filter", "api", tag="seeded disputes, filters")
step("GET /disputes/aggregate", "api", query={"start_time": T0}, tag="seeded disputes, count by status")
step("GET /disputes/profile/aggregate", "api", query={"start_time": T0}, tag="seeded disputes, profile count by status")
step("GET /disputes/evidence/dp_feat_b_" + SFX, "api", tag="seeded dispute, evidence")
step("POST /disputes/accept/dp_feat_a_" + SFX, "api", tag="seeded dispute, accept (calls connector)")
# --- mandates: a row seeded by SQL, pointing at a card saved through the API, then read through the API ---
step("POST /payment_methods", "api", {"payment_method": "card", "payment_method_type": "credit", "payment_method_issuer": "Visa",
     "card": {"card_number": "4242424242424242", "card_exp_month": "11", "card_exp_year": "30", "card_holder_name": "Feature User"}, "customer_id": "{CUST}"},
     cap={"PM": "payment_method_id"}, tag="saved card for the mandate")
step("SQL /seed/mandate", "none", fn=sql("""
    DELETE FROM mandate WHERE mandate_id = 'man_feat_{SFX}';
    INSERT INTO mandate (mandate_id, customer_id, merchant_id, payment_method_id, mandate_status, mandate_type, customer_accepted_at, network_transaction_id, created_at,
                         mandate_amount, mandate_currency, amount_captured, connector, connector_mandate_id, merchant_connector_id, original_payment_id)
    VALUES ('man_feat_{SFX}', '{CUST}', '{M}', '{PM}', 'active', 'multi_use', '2026-12-01 10:00:00', 'ntid_feat', '2026-12-20 09:10:00.333333',
            100000, 'USD', 6540, 'stripe_test', 'cm_feat_{SFX}', '{MCA}', '{PAY1}');""".replace("{SFX}", SFX)), tag="seeded: one mandate")
step("GET /mandates/man_feat_" + SFX, "api", tag="seeded mandate, retrieve")
step("GET /customers/{CUST}/mandates", "api", tag="seeded mandate, list by customer")
step("POST /mandates/revoke/man_feat_" + SFX, "api", tag="seeded mandate, revoke")
step("GET /mandates/man_feat_" + SFX, "api", tag="seeded mandate, after revoke")
# --- dashboard lists and aggregates: the filtered queries that join payment_intent with payment_attempt ---
FILTER = {"limit": 20, "offset": 0, "connector": ["stripe_test"], "payment_method": ["card", "wallet"], "customer_id": "{CUST}"}
step("POST /payments/list", "jwt", FILTER, tag="filtered by connector and method (join)")
step("POST /payments/list", "jwt", dict(FILTER, status=["succeeded"], currency=["USD"], amount_filter={"start_amount": 1000, "end_amount": 7000}), tag="filtered by status, currency, amount (join)")
step("POST /payments/list", "jwt", dict(FILTER, status=["failed", "cancelled", "requires_payment_method"], limit=2, offset=1, order={"on": "amount", "by": "desc"}), tag="filtered, ordered by amount, paged (join)")
step("POST /payments/list", "jwt", dict(FILTER, authentication_type=["three_ds"], payment_method_type=["credit"]), tag="filtered by authentication type (join)")
step("POST /payments/profile/list", "jwt", FILTER, tag="profile scope (join)")
step("GET /payments/v2/filter", "jwt", tag="available filters")
step("GET /payments/aggregate", "jwt", query={"start_time": T0}, tag="count by status")
step("GET /payments/list", "api", query={"limit": 20, "customer_id": "{CUST}"}, tag="plain list")
step("POST /refunds/list", "jwt", {"limit": 20, "offset": 0, "refund_status": ["success"], "connector": ["stripe_test"], "currency": ["USD"]}, tag="filtered refunds")
step("POST /refunds/list", "jwt", {"limit": 20, "offset": 0, "payment_id": "{PAY1}"}, tag="refunds of one payment")
step("GET /refunds/v2/filter", "jwt", tag="available refund filters")
step("GET /refunds/aggregate", "jwt", query={"start_time": T0}, tag="refund count by status")
step("POST /payouts/list", "jwt", {"limit": 20, "offset": 0, "currency": ["USD", "EUR"], "status": ["requires_confirmation", "cancelled", "requires_payout_method_data", "requires_creation"]}, tag="dashboard payout list (join)")

if __name__ == "__main__":
    h.main(steps=list(h.S), out="features.json", seed_env=seed_env)
    print("wrote parity/features.json")
