#!/usr/bin/env python3
"""Call every operation in the v1 OpenAPI spec on two routers and compare them.

  pg     router on plain Postgres tables                 (the reference)
  mongo  same router build, all tables stored in MongoDB (through mongo_fdw, views and triggers)

Each request is sent to both in lockstep, with the same explicit ids where the API allows, and
captured ids kept per side. For every operation the harness records:

  - the HTTP status and body from each side, compared after generated values are normalised
  - the SQL statements each router sent while handling it, taken from the Postgres log
  - any database errors logged on either side

Usage: parity/harness.py            writes parity/results.json and prints a summary
"""
import base64
import collections
import datetime
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
SIDES = {"pg": {"base": "http://127.0.0.1:8093", "db": "parity_pg"},
         "mongo": {"base": "http://127.0.0.1:8094", "db": "parity_mongo"}}
SPEC = json.load(open(os.path.join(ROOT, "api-reference/v1/openapi_spec_v1.json")))
ADMIN = re.search(r'^admin_api_key = "(.*)"', open(os.path.join(ROOT, "config/development.toml")).read(), re.M).group(1)
SFX = str(int(time.time()))[-7:]
HEALTH = "/health"   # the v2 router serves it at /v2/health

CARD = {"card_number": "4242424242424242", "card_exp_month": "10", "card_exp_year": "30",
        "card_holder_name": "Parity User", "card_cvc": "123"}
BILLING = {"address": {"line1": "1 Main St", "city": "San Francisco", "state": "CA", "zip": "94107",
                       "country": "US", "first_name": "Parity", "last_name": "User"}}
PMS = [{"payment_method": "card", "payment_method_types": [
    {"payment_method_type": t, "card_networks": ["Visa", "Mastercard"], "minimum_amount": 1,
     "maximum_amount": 68607706, "recurring_enabled": True, "installment_payment_enabled": True}
    for t in ("credit", "debit")]}]


def connector(name, label):
    return {"connector_type": "payment_processor", "connector_name": name, "connector_label": label,
            "profile_id": "{PROFILE}", "connector_account_details": {"auth_type": "HeaderKey", "api_key": "test_key"},
            "test_mode": True, "disabled": False, "payment_methods_enabled": PMS}


def payment(**over):
    body = {"amount": 6540, "currency": "USD", "confirm": True, "capture_method": "automatic",
            "customer_id": "{CUST}", "email": "parity@example.com", "description": "parity payment",
            "payment_method": "card", "payment_method_type": "credit", "authentication_type": "no_three_ds",
            "return_url": "https://example.com/return", "payment_method_data": {"card": CARD},
            "billing": BILLING, "metadata": {"order_ref": "parity-1"}, "profile_id": "{PROFILE}"}
    body.update(over)
    return {k: v for k, v in body.items() if v is not None}


GSM = {"connector": "stripe_test", "flow": "Authorize", "sub_flow": "sub_flow", "code": "parity_code_" + SFX,
       "message": "parity message"}
T0, T1 = "2020-01-01T00:00:00Z", "2035-01-01T00:00:00Z"
RECENT = (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=30)).strftime("%Y-%m-%dT%H:%M:%SZ")   # the events API accepts at most 90 days back

# (operation, auth, path variables / query / body, captures)
# auth: admin | api | pk | jwt | basic | none.  "{NAME}" in any string is replaced by a captured value.
S = []
def step(op, auth, body=None, query=None, cap=None, tag=None, fn=None):
    """fn, when given, replaces the HTTP call: fn(side_name, side, env) -> (status, body)."""
    method, path = op.split(" ", 1)
    S.append(dict(method=method, path=path, auth=auth, body=body, query=query or {}, cap=cap or {}, tag=tag, fn=fn))

# --- organization, merchant, keys ---
step("POST /organization", "admin", {"organization_name": "parity_org_" + SFX}, cap={"ORG": "organization_id"})
step("GET /organization/{ORG}", "admin")
step("PUT /organization/{ORG}", "admin", {"organization_name": "parity_org_renamed_" + SFX, "platform_merchant_id": "{M}"})
step("POST /accounts", "admin", {"merchant_id": "{M}", "merchant_name": "Parity merchant", "organization_id": "{ORG}"},
     cap={"PK": "publishable_key", "PROFILE": "default_profile"})
step("GET /accounts/{M}", "admin")
step("POST /accounts/{M}", "admin", {"merchant_id": "{M}", "merchant_name": "Parity merchant renamed"})
step("POST /accounts", "admin", {"merchant_id": "{M2}", "merchant_name": "Parity throwaway"}, tag="second merchant")
step("POST /accounts/{M2}/kv", "admin", {"kv_enabled": False})
step("POST /api_keys/{M}", "admin", {"name": "parity key", "expiration": "never"}, cap={"KEY": "api_key", "KEYID": "key_id"})
step("POST /api_keys/{M}", "admin", {"name": "parity key 2", "expiration": "never"}, cap={"KEYID2": "key_id"}, tag="second key")
step("GET /api_keys/{M}/{KEYID}", "admin")
step("POST /api_keys/{M}/{KEYID}", "admin", {"name": "parity key renamed"})
step("GET /api_keys/{M}/list", "admin", query={"limit": 10})
# --- profiles ---
step("POST /account/{M}/business_profile", "api", {"profile_name": "second_" + SFX}, cap={"PROFILE2": "profile_id"})
step("GET /account/{M}/business_profile", "api")
step("GET /account/{M}/business_profile/{PROFILE}", "api")
step("POST /account/{M}/business_profile/{PROFILE2}", "api", {"profile_name": "second_renamed_" + SFX})
# --- connectors ---
step("POST /account/{M}/connectors", "api", connector("stripe_test", "parity_stripe"), cap={"MCA": "merchant_connector_id"})
step("POST /account/{M}/connectors", "api", connector("paypal_test", "parity_paypal"), cap={"MCA2": "merchant_connector_id"}, tag="second connector")
step("GET /account/{M}/connectors", "api")
step("GET /account/{M}/connectors/{MCA}", "api")
step("POST /account/{M}/connectors/{MCA}", "api", {"connector_type": "payment_processor", "status": "active", "connector_label": "parity_stripe_renamed"})
step("POST /account/{M}/connectors/{MCA}/webhook-token/rotate", "api")
step("POST /account/{M}/connectors/{MCA}/webhook-token/revoke", "api")
step("POST /account/{M}/connectors/{MCA}/webhook-token/generate", "api")
step("POST /account/{M}/webhooks/{MCA}", "api", {"event_type": {"specific_event": "payment_succeeded"}})
# --- customers ---
step("POST /customers", "api", {"customer_id": "{CUST}", "email": "parity@example.com", "name": "Parity User", "phone": "999999999", "phone_country_code": "+65", "metadata": {"tier": "gold"}})
step("POST /customers", "api", {"customer_id": "{CUST2}", "email": "parity2@example.com", "name": "Second User"}, tag="second customer")
step("GET /customers/{CUST}", "api")
step("POST /customers/{CUST}", "api", {"name": "Parity User Renamed", "description": "updated"})
step("GET /customers/list", "api", query={"limit": 10})
step("GET /v1/customers/reference/{CUST}", "api")
# --- payment methods ---
step("POST /payment_methods", "api", {"payment_method": "card", "payment_method_type": "credit", "payment_method_issuer": "Visa",
     "card": {"card_number": "4242424242424242", "card_exp_month": "11", "card_exp_year": "30", "card_holder_name": "Parity User"},
     "customer_id": "{CUST}", "metadata": {"city": "NY"}}, cap={"PM": "payment_method_id"})
step("POST /payment_methods", "api", {"payment_method": "card", "payment_method_type": "debit", "payment_method_issuer": "Mastercard",
     "card": {"card_number": "5555555555554444", "card_exp_month": "09", "card_exp_year": "31", "card_holder_name": "Parity User"},
     "customer_id": "{CUST}"}, cap={"PMB": "payment_method_id"}, tag="second saved card")
step("GET /payment_methods/{PM}", "api")
step("POST /payment_methods/{PM}/update", "api", {"card": {"card_exp_month": "12", "card_exp_year": "31", "card_holder_name": "Parity Updated"}})
step("GET /customers/{CUST}/payment_methods", "api")
step("POST /customers/{CUST}/payment_methods/{PMB}/default", "api")
step("GET /account/payment_methods", "api")
# --- payments ---
step("POST /payments", "api", payment(), cap={"PAY1": "payment_id", "CS1": "client_secret"}, tag="automatic capture, confirmed")
step("GET /payments/{PAY1}", "api", query={"expand_attempts": "true"})
step("POST /payments", "api", payment(confirm=False, payment_method=None, payment_method_type=None, payment_method_data=None), cap={"PAY2": "payment_id", "CS2": "client_secret"}, tag="created, not confirmed")
step("POST /payments/{PAY2}", "api", {"amount": 7654})
step("GET /payments/{PAY2}/client", "pk", query={"client_secret": "{CS2}"})
step("GET /customers/payment_methods", "pk", query={"client_secret": "{CS2}"})
step("POST /payments/session_tokens", "pk", {"payment_id": "{PAY2}", "client_secret": "{CS2}", "wallets": []})
step("POST /payments/{PAY2}/post_session_tokens", "pk", {"client_secret": "{CS2}", "payment_method_type": "paypal", "payment_method": "wallet"})
step("POST /payments/{PAY2}/eligibility", "pk", {"client_secret": "{CS2}", "payment_method_type": "card", "payment_token": "token_missing"})
step("POST /payments/{PAY2}/eligibility_check", "pk", {"client_secret": "{CS2}", "payment_method_type": "card", "payment_token": "token_missing"})
step("POST /payments/{PAY2}/3ds/authentication", "pk", {"client_secret": "{CS2}", "device_channel": "BRW", "threeds_method_comp_ind": "Y"})
step("POST /payments/{PAY2}/complete_authorize", "pk", {"client_secret": "{CS2}"})
step("POST /payments/{PAY2}/confirm", "api", {"payment_method": "card", "payment_method_type": "credit", "payment_method_data": {"card": CARD}})
step("POST /payments", "api", payment(capture_method="manual"), cap={"PAY3": "payment_id"}, tag="manual capture")
step("POST /payments/{PAY3}/incremental_authorization", "api", {"amount": 8000, "reason": "added items"})
step("POST /payments/{PAY3}/extend_authorization", "api")
step("POST /payments/{PAY3}/capture", "api", {"amount_to_capture": 6540})
step("POST /payments", "api", payment(capture_method="manual"), cap={"PAY4": "payment_id"}, tag="manual capture, to cancel")
step("POST /payments/{PAY4}/cancel", "api", {"cancellation_reason": "requested_by_customer"})
step("POST /payments/{PAY1}/update_metadata", "api", {"metadata": {"order_ref": "parity-updated"}})
step("POST /payments/{PAY1}/cancel_post_capture", "api", {"cancellation_reason": "requested_by_customer"})
step("GET /payments/{PAY1}/cancel_post_capture", "api")
step("POST /payments", "api", payment(confirm=False, payment_method=None, payment_method_type=None, payment_method_data=None, payment_link=True), cap={"PAY5": "payment_id", "PLINK": "payment_link.payment_link_id"}, tag="with payment link")
step("GET /payment_link/{PLINK}", "api")
step("POST /payment_link/list", "api", {})
step("POST /payment_link/profile/list", "api", {})
step("POST /payments", "api", payment(setup_future_usage="off_session", customer_acceptance={"acceptance_type": "offline", "accepted_at": "2026-12-01T10:00:00.000Z"}), cap={"PAY6": "payment_id", "MANDATE": "mandate_id"}, tag="with future usage")
step("GET /payments/list", "api", query={"limit": 10})
step("GET /payments/list", "api", query={"limit": 10, "customer_id": "{CUST}"}, tag="filtered by customer")
# --- mandates ---
step("GET /customers/{CUST}/mandates", "api")
step("GET /mandates/{MANDATE}", "api")
step("POST /mandates/revoke/{MANDATE}", "api")
# --- refunds ---
step("POST /refunds", "api", {"payment_id": "{PAY1}", "amount": 1000, "reason": "parity refund", "refund_type": "instant"}, cap={"REF": "refund_id"})
step("GET /refunds/{REF}", "api")
step("POST /refunds/{REF}", "api", {"reason": "paid by mistake", "metadata": {"udf1": "value"}})
step("POST /refunds/list", "api", {"limit": 10})
# --- disputes (none exist: lists and aggregates are exercised, single-dispute calls return not found) ---
step("GET /disputes/list", "api", query={"limit": 10})
step("GET /disputes/profile/list", "api", query={"limit": 10})
step("GET /disputes/filter", "api")
step("GET /disputes/profile/filter", "api")
step("GET /disputes/aggregate", "api", query={"start_time": T0})
step("GET /disputes/profile/aggregate", "api", query={"start_time": T0})
step("GET /disputes/dp_missing", "api", tag="/disputes/{dispute_id}")
step("POST /disputes/accept/dp_missing", "api", tag="/disputes/accept/{dispute_id}")
step("POST /disputes/evidence", "api", {"dispute_id": "dp_missing", "customer_name": "Parity"})
step("PUT /disputes/evidence", "api", {"dispute_id": "dp_missing", "evidence_type": "cancellation_policy"})
step("GET /disputes/evidence/dp_missing", "api", tag="/disputes/evidence/{dispute_id}")
# --- blocklist ---
step("POST /blocklist", "api", {"type": "card_bin", "data": "424242"})
step("GET /blocklist", "api", query={"data_kind": "card_bin"})
step("GET /blocklist/count", "api", query={"data_kind": "card_bin"})
step("GET /blocklist/lookup", "api", query={"data": "424242"})
step("POST /blocklist/toggle", "api", query={"status": "true"})
step("POST /blocklist/clone", "api", {"target_profile_ids": ["{PROFILE2}"]})
step("POST /blocklist/export", "api", {})
step("POST /blocklist/batch", "api", {})
step("GET /blocklist/batch", "api", query={"limit": 10})
step("GET /blocklist/batch/job_missing", "api", tag="/blocklist/batch/{job_id}")
# --- routing ---
step("POST /routing", "api", {"name": "parity priority", "description": "parity", "profile_id": "{PROFILE}",
     "algorithm": {"type": "priority", "data": [{"connector": "stripe_test", "merchant_connector_id": "{MCA}"}]}}, cap={"ROUTING": "id"})
step("GET /routing", "api", query={"limit": 10})
step("GET /routing/{ROUTING}", "api")
step("POST /routing/{ROUTING}/activate", "api", {})
step("GET /routing/active", "api")
step("POST /routing/deactivate", "api", {"profile_id": "{PROFILE}"})
step("GET /routing/default", "api")
step("POST /routing/default", "api", [{"connector": "stripe_test", "merchant_connector_id": "{MCA}"}, {"connector": "paypal_test", "merchant_connector_id": "{MCA2}"}])
step("GET /routing/default/profile", "api")
step("POST /routing/default/profile/{PROFILE}", "api", [{"connector": "stripe_test", "merchant_connector_id": "{MCA}"}, {"connector": "paypal_test", "merchant_connector_id": "{MCA2}"}])
for kind in ("success_based", "elimination"):
    step("POST /account/{M}/business_profile/{PROFILE}/dynamic_routing/%s/toggle" % kind, "api", query={"enable": "metrics"})
    step("POST /account/{M}/business_profile/{PROFILE}/dynamic_routing/%s/create" % kind, "api", {"decision_engine_configs": {}}, query={"enable": "metrics"})
step("POST /account/{M}/business_profile/{PROFILE}/dynamic_routing/contracts/toggle", "api", {}, query={"enable": "metrics"})
step("POST /three_ds_decision/execute", "api", {"routing_id": "{ROUTING}", "payment": {"amount": 100, "currency": "USD"}})
# --- gsm, card issuers ---
step("POST /gsm", "admin", dict(GSM, status="Failure", decision="retry", step_up_possible=False, clear_pan_possible=False))
step("POST /gsm/get", "admin", GSM)
step("POST /gsm/update", "admin", dict(GSM, status="Success"))
step("POST /card_issuers", "admin", {"issuer_name": "Parity Bank " + SFX}, cap={"ISSUER": "id"})
step("GET /card_issuers", "api")
step("PUT /card_issuers/{ISSUER}", "admin", {"issuer_name": "Parity Bank Renamed " + SFX})
# --- payouts (no payout connector is configured locally) ---
step("POST /payouts/create", "api", {"amount": 1000, "currency": "USD", "customer_id": "{CUST}", "payout_type": "card", "confirm": False,
     "payout_method_data": {"card": {"card_number": "4242424242424242", "expiry_month": "10", "expiry_year": "2030", "card_holder_name": "Parity User"}},
     "billing": BILLING, "entity_type": "Individual", "description": "parity payout", "profile_id": "{PROFILE}"}, cap={"PAYOUT": "payout_id"})
step("GET /payouts/{PAYOUT}", "api")
step("PUT /payouts/{PAYOUT}", "api", {"amount": 1200})
step("POST /payouts/{PAYOUT}/confirm", "api", {})
step("POST /payouts/{PAYOUT}/fulfill", "api", {"payout_id": "{PAYOUT}"})
step("POST /payouts/{PAYOUT}/accept", "api", {})
step("POST /payouts/{PAYOUT}/reject", "api", {})
step("POST /payouts/{PAYOUT}/cancel", "api", {"payout_id": "{PAYOUT}"})
step("GET /payouts/list", "api", query={"limit": 10})
step("POST /payouts/list", "api", {"limit": 10})
step("POST /payouts/filter", "api", {"start_time": T0, "end_time": T1})
# --- authentication, relay, acquirers, offers, poll, telephone orders ---
step("POST /authentication", "api", {"amount": 100, "currency": "USD", "profile_id": "{PROFILE}"}, cap={"AUTHN": "authentication_id", "ACS": "client_secret"})
step("POST /authentication/{AUTHN}/eligibility", "api", {"payment_method": "card", "payment_method_data": {"card": CARD}})
step("POST /authentication/{AUTHN}/authenticate", "api", {"client_secret": "{ACS}", "device_channel": "BRW", "threeds_method_comp_ind": "Y"})
step("POST /authentication/{AUTHN}/sync", "api", {"client_secret": "{ACS}"})
step("POST /authentication/{AUTHN}/enabled_authn_methods_token", "api", {"client_secret": "{ACS}"})
step("POST /authentication/{AUTHN}/eligibility-check", "pk", {"client_secret": "{ACS}", "eligibility_check_data": {}})
step("GET /authentication/{AUTHN}/eligibility-check", "api")
step("POST /authentication/{AUTHN}/redirect", "none", {})
step("POST /relay", "api", {"connector_id": "{MCA}", "connector_resource_id": "resource_missing", "type": "refund", "data": {"refund": {"amount": 6540, "currency": "USD"}}}, cap={"RELAY": "id"})
step("GET /relay/{RELAY}", "api")
step("POST /profile_acquirers", "api", {"acquirer_assigned_merchant_id": "M123456789", "merchant_name": "Parity", "network": "Visa", "acquirer_bin": "456789", "acquirer_fraud_rate": 0.01, "merchant_country_code": "US", "profile_id": "{PROFILE}"}, cap={"ACQ": "profile_acquirer_id"})
step("POST /profile_acquirers/{PROFILE}/{ACQ}", "api", {"merchant_name": "Parity Renamed"})
step("POST /offer_engine/offers/list", "api", {"offer_payment_info": {"currency": "USD"}})
step("GET /poll/status/poll_missing", "pk", tag="/poll/status/{poll_id}")
step("POST /telephone_order/{M}/provider", "basic", {"method": "charge", "transaction_id": "txn_parity", "amount": "1.00", "currency_code": "USD"}, tag="/telephone_order/{merchant_id}/{provider}")
# --- subscriptions (need a billing connector that is not configured locally) ---
SUB = {"customer_id": "{CUST}", "item_price_id": "standard-plan-USD-Monthly", "payment_details": {"authentication_type": "no_three_ds", "capture_method": "automatic", "return_url": "https://example.com"}}
step("POST /subscriptions/create", "api", SUB, cap={"SUB": "id"})
step("POST /subscriptions", "api", SUB)
step("GET /subscriptions/{SUB}", "api")
step("POST /subscriptions/{SUB}/confirm", "api", {"payment_details": {"payment_method": "card", "payment_method_type": "credit", "payment_method_data": {"card": CARD}}})
step("PUT /subscriptions/{SUB}/update", "api", {"item_price_id": "plan-b", "plan_id": "plan-b"})
step("POST /subscriptions/{SUB}/pause", "api", {"pause_option": "immediately"})
step("POST /subscriptions/{SUB}/resume", "api", {"resume_option": "immediately"})
step("POST /subscriptions/{SUB}/cancel", "api", {"cancel_option": "immediately"})
step("GET /subscriptions/items", "api", query={"item_type": "plan", "limit": 5})
step("GET /subscriptions/estimate", "api", query={"plan_id": "standard-plan-USD-Monthly", "item_price_id": "standard-plan-USD-Monthly"})
# --- events and platform (dashboard login) ---
step("POST /events/{JM}", "jwt", {"limit": 5, "created_after": RECENT, "created_before": T1}, tag="/events/{merchant_id}")
step("POST /events/profile/list", "jwt", {"limit": 5, "created_after": RECENT, "created_before": T1})
step("GET /events/{JM}/evt_missing/attempts", "jwt", tag="/events/{merchant_id}/{event_id}/attempts")
step("POST /events/{JM}/evt_missing/retry", "jwt", tag="/events/{merchant_id}/{event_id}/retry")
step("POST /user/create_platform", "jwt", {"organization_name": "parity_platform_" + SFX})
# --- deletes, last ---
step("DELETE /disputes/evidence", "api", {"dispute_id": "dp_missing", "evidence_type": "cancellation_policy"})
step("DELETE /blocklist", "api", {"type": "card_bin", "data": "424242"})
step("POST /gsm/delete", "admin", GSM)
step("DELETE /card_issuers/{ISSUER}", "admin")
step("DELETE /payment_methods/{PM}", "api")
step("DELETE /customers/{CUST2}", "api")
step("DELETE /api_keys/{M}/{KEYID2}", "admin")
step("DELETE /account/{M}/connectors/{MCA2}", "admin")
step("DELETE /account/{M}/business_profile/{PROFILE2}", "admin")
step("DELETE /accounts/{M2}", "admin")


# ---------------------------------------------------------------------------------------------
def http(base, method, path, headers, body):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(base + path, method=method, data=data, headers={"Content-Type": "application/json", **headers})
    try:
        r = urllib.request.urlopen(req, timeout=60)
        raw, status = r.read(), r.status
    except urllib.error.HTTPError as e:
        raw, status = e.read(), e.code
    except Exception as e:  # connection refused, timeout
        return 0, {"harness_error": str(e)[:200]}
    try:
        return status, json.loads(raw) if raw else None
    except Exception:
        return status, {"non_json": raw[:300].decode(errors="replace")}


def test_user():
    """Login details for the local dashboard test user. Generated on first use and kept out of git."""
    path = os.path.join(HERE, "test-user.json")
    if not os.path.exists(path):
        import secrets
        json.dump({"email": "parity.user@example.com", "password": "Pp1!" + secrets.token_urlsafe(12)}, open(path, "w"))
    return json.load(open(path))


def jwt_for(base):
    user = test_user()
    for path in ("/user/signin", "/user/signup"):
        st, b = http(base, "POST", path, {}, user)
        if st == 200 and isinstance(b, dict) and b.get("token"):
            st2, b2 = http(base, "GET", "/user/2fa/terminate?skip_two_factor_auth=true", {"Authorization": "Bearer " + b["token"]}, None)
            if st2 == 200 and b2.get("token"):
                st3, me = http(base, "GET", "/user", {"Authorization": "Bearer " + b2["token"]}, None)
                return b2["token"], (me or {}).get("merchant_id", "") if isinstance(me, dict) else ""
    return "", ""


def fill(value, env):
    if isinstance(value, str):
        return re.sub(r"\{([A-Z0-9_]+)\}", lambda m: str(env.get(m.group(1), "MISSING_" + m.group(1))), value)
    if isinstance(value, dict):
        return {k: fill(v, env) for k, v in value.items()}
    if isinstance(value, list):
        return [fill(v, env) for v in value]
    return value


def dig(obj, path):
    for part in path.split("."):
        obj = obj.get(part) if isinstance(obj, dict) else None
    return obj


def spec_template(method, concrete):
    """The spec path this request belongs to."""
    hits = [t for t, item in SPEC["paths"].items()
            if method.lower() in item and re.fullmatch(re.sub(r"\{[^/]+\}", "[^/]+", t), concrete)]
    return min(hits, key=lambda t: t.count("{")) if hits else None   # the most literal match wins


NORMALISE = [
    (re.compile(r"\b[0-9a-z]{2,6}_[a-z]{2,8}_[0-9a-f]{32}\b"), "<id>"),        # v2 global ids, e.g. 0a_cus_<32 hex>
    (re.compile(r"\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:?\d\d)?"), "<time>"),
    (re.compile(r"\b[a-z][a-z0-9]{1,12}_[A-Za-z0-9]{16,}(_secret_[A-Za-z0-9]+)?(_\d+)?\b"), "<id>"),
    (re.compile(r"[A-Za-z0-9+/=_.-]{40,}"), "<token>"),
    (re.compile(r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"), "<uuid>"),
    (re.compile(r":809[34]\b"), ":<port>"),
]


# Fields the router fills with a fresh random value on every call. Named explicitly, so that any
# other difference in a response still shows up.
GENERATED = {"publishable_key", "payment_response_hash_key", "prefix", "secure_webhook_url", "connector_refund_id",
             "connector_transaction_id", "connector_payment_id", "sdk_authorization", "api_key", "client_secret",
             "ephemeral_key", "secret", "token", "webhook_token", "connector_response_reference_id", "reference_id"}


def flat(value, known, path="", key=""):
    out = {}
    if isinstance(value, dict):
        for k, v in value.items():
            out.update(flat(v, known, f"{path}.{k}", k))
    elif isinstance(value, list):
        for i, v in enumerate(value):
            out.update(flat(v, known, f"{path}[{i}]", key))
    else:
        s = json.dumps(value)
        if key in GENERATED and value is not None:
            s = "<generated>"
        elif isinstance(value, int) and not isinstance(value, bool) and value > 10**9 and (key.endswith("_at") or key in ("created", "modified", "expiry", "expires")):
            s = "<time>"          # a clock time in epoch seconds: the two routers are called a moment apart
        for captured, name in known:          # an id this side captured earlier, e.g. a card issuer id
            s = s.replace(captured, "<" + name + ">")
        for rx, sub in NORMALISE:
            s = rx.sub(sub, s)
        out[path or "."] = s
    return out


def compare(a, b, env_a, env_b):
    known = lambda env: sorted(((str(v), k) for k, v in env.items() if isinstance(v, str) and len(v) >= 5 and k not in ("CUST", "CUST2", "PORT")), key=lambda kv: -len(kv[0]))
    fa, fb = flat(a, known(env_a)), flat(b, known(env_b))
    diffs = [k for k in sorted(set(fa) | set(fb)) if fa.get(k) != fb.get(k)]
    order_only = bool(diffs) and sorted(fa.values()) == sorted(fb.values())
    return diffs, order_only


def shape(sql):
    if not sql.strip():
        return "-"
    verb = sql.split()[0].upper()
    tables = list(dict.fromkeys(re.findall(r'(?:FROM|INTO|UPDATE|JOIN)\s+\(?"?([a-z_]+)"?', sql)))
    up = sql.upper()
    flags = [name for name, needle in (("RETURNING", "RETURNING"), ("JOIN", " JOIN "), ("ON CONFLICT", "ON CONFLICT"),
             ("DISTINCT", "DISTINCT"), ("GROUP BY", "GROUP BY"), ("COUNT", "COUNT("), ("= ANY", "= ANY("),
             ("IS NULL", " IS NULL"), ("ORDER BY", "ORDER BY"), ("LIMIT", " LIMIT "), ("OFFSET", " OFFSET "),
             ("OR", " OR ")) if needle in up]
    return f"{verb} {'+'.join(tables) or '-'}" + (f" [{', '.join(flags)}]" if flags else "")


def main(steps=None, out="results.json", seed_env=None):
    steps = S if steps is None else steps
    for name, side in SIDES.items():
        st, _ = http(side["base"], "GET", HEALTH, {}, None)
        if st != 200:
            sys.exit(f"router '{name}' at {side['base']} is not healthy")
    env = {name: {"M": "parity_" + SFX, "M2": "parity2_" + SFX, "CUST": "cus_parity_" + SFX, "CUST2": "cus_parity2_" + SFX}
           for name in SIDES}
    for name, side in SIDES.items():
        env[name]["JWT"], env[name]["JM"] = jwt_for(side["base"])
        if seed_env:
            env[name].update(seed_env(name, side, env[name]))
    started = datetime.datetime.now(datetime.timezone.utc)
    time.sleep(1.2)
    results = []
    for n, s in enumerate(steps):
        row = dict(n=n, method=s["method"], tag=s["tag"], auth=s["auth"], sides={})
        for name, side in SIDES.items():
            e = env[name]
            path = fill(s["path"], e)
            if s["query"]:
                path += "?" + "&".join(f"{k}={urllib.request.quote(str(fill(v, e)))}" for k, v in s["query"].items())
            headers = fill(s["auth"], e) if isinstance(s["auth"], dict) else {"admin": {"Authorization": "admin-api-key=" + ADMIN, "api-key": ADMIN},
                       "api": {"api-key": e.get("KEY", ""), "X-Profile-Id": e.get("PROFILE", "")},
                       "pk": {"api-key": e.get("PK", ""), "X-Profile-Id": e.get("PROFILE", "")},
                       "jwt": {"Authorization": "Bearer " + e.get("JWT", "")},
                       "basic": {"Authorization": "Basic " + base64.b64encode((":" + e.get("KEY", "")).encode()).decode()},
                       "none": {}}[s["auth"]]
            t0 = datetime.datetime.now(datetime.timezone.utc)
            if s.get("fn"):
                status, body = s["fn"](name, side, e)
            else:
                status, body = http(side["base"], s["method"], path, headers, fill(s["body"], e) if s["body"] is not None else None)
            t1 = datetime.datetime.now(datetime.timezone.utc)
            for var, where in s["cap"].items():
                got = dig(body, where) if isinstance(body, (dict, list)) else None
                if got:
                    e[var] = got
            row["sides"][name] = dict(status=status, body=body, t0=t0.isoformat(), t1=t1.isoformat(), path=path.split("?")[0])
            time.sleep(0.12)   # let work the router does after responding land in this request's log window
        row["spec"] = spec_template(s["method"], row["sides"]["pg"]["path"]) or s["path"]
        row["diffs"], row["order_only"] = compare(row["sides"]["pg"]["body"], row["sides"]["mongo"]["body"], env["pg"], env["mongo"])
        results.append(row)
        if n % 20 == 19:
            for name, side in SIDES.items():
                if http(side["base"], "GET", HEALTH, {}, None)[0] != 200:
                    print(f"router '{name}' stopped answering after step {n}; aborting"); break
    time.sleep(2)

    # --- Postgres log: statements and errors per database, bucketed into each request's window ---
    log = subprocess.run(["docker", "logs", "--since", started.strftime("%Y-%m-%dT%H:%M:%SZ"), "mongo-fdw-poc-pg-1"],
                         capture_output=True, text=True).stderr
    events = {name: [] for name in SIDES}
    by_db = {side["db"]: name for name, side in SIDES.items()}
    last = None
    for line in log.splitlines():
        m = re.match(r"(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d+) UTC \[\d+\] db=(\w+) (LOG|ERROR|WARNING|STATEMENT|DETAIL|CONTEXT|HINT):\s+(.*)", line)
        if not m:
            continue
        ts = datetime.datetime.strptime(m.group(1), "%Y-%m-%d %H:%M:%S.%f").replace(tzinfo=datetime.timezone.utc)
        name = by_db.get(m.group(2))
        if not name:
            continue
        kind, text = m.group(3), m.group(4)
        if kind == "LOG":
            sm = re.match(r"(?:execute [^:]*|statement): (.*)", text)
            if sm and not sm.group(1).upper().startswith(("SELECT 1", "SET ", "BEGIN", "COMMIT", "ROLLBACK")) and "pg_type" not in sm.group(1):
                events[name].append((ts, "sql", sm.group(1)))
        elif kind in ("ERROR", "WARNING"):
            last = [ts, "error", text, ""]
            events[name].append(last)
        elif kind == "STATEMENT" and last is not None:
            last[3] = text
    for name in SIDES:
        starts = [datetime.datetime.fromisoformat(r["sides"][name]["t0"]) for r in results]
        for i, r in enumerate(results):
            lo, hi = starts[i], (starts[i + 1] if i + 1 < len(starts) else starts[i] + datetime.timedelta(seconds=30))
            mine = [ev for ev in events[name] if lo <= ev[0] < hi]
            r["sides"][name]["statements"] = [shape(ev[2]) for ev in mine if ev[1] == "sql"]
            r["sides"][name]["db_errors"] = [dict(error=ev[2], statement=shape(ev[3]) if ev[3] else "") for ev in mine if ev[1] == "error"]

    attempted = {(r["method"], r["spec"]) for r in results}
    missing = [f"{m.upper()} {p}" for p, item in SPEC["paths"].items() for m in item if m in ("get", "post", "put", "patch", "delete") and (m.upper(), p) not in attempted]
    json.dump(dict(run=SFX, started=started.isoformat(), results=results, not_attempted=missing), open(os.path.join(HERE, out), "w"), indent=1, default=str)
    if steps is not S:
        return results
    print(f"steps: {len(results)}  spec operations attempted: {len(attempted)} of {sum(1 for p in SPEC['paths'].values() for m in p if m in ('get','post','put','patch','delete'))}  not attempted: {len(missing)}")
    for m in missing:
        print("  not attempted:", m)


if __name__ == "__main__":
    main()
