#!/usr/bin/env python3
"""The v2 API on two v2 routers: plain Postgres and all tables in MongoDB. Sends every /v2 operation
in the v2 OpenAPI spec to both in step and compares them, the same way harness.py does for v1.
Usage: parity/v2.py        writes parity/v2.json
"""
import importlib.util, json, os
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(HERE))
spec = importlib.util.spec_from_file_location("harness", os.path.join(HERE, "harness.py")); h = importlib.util.module_from_spec(spec); spec.loader.exec_module(h)
h.S.clear()
h.SIDES.clear(); h.SIDES.update({"pg": {"base": "http://127.0.0.1:8095", "db": "parity_v2_pg"}, "mongo": {"base": "http://127.0.0.1:8096", "db": "parity_v2_mongo"}})
h.SPEC = json.load(open(os.path.join(ROOT, "api-reference/v2/openapi_spec_v2.json")))
h.HEALTH = "/v2/health"
h.jwt_for = lambda base: ("", "")          # the v2 run uses the admin key and API keys only
SFX = h.SFX
A = {"Authorization": "admin-api-key=" + h.ADMIN}
def admin(**extra): return dict(A, **extra)
ORG = {"X-Organization-Id": "{ORG}"}; MER = {"X-Merchant-Id": "{M}"}; PRO = {"X-Profile-Id": "{PROFILE}"}
API = {"Authorization": "api-key={KEY}", "X-Profile-Id": "{PROFILE}"}
def client(secret): return {"Authorization": "publishable-key={PK},client-secret={%s}" % secret, "X-Profile-Id": "{PROFILE}"}
step = h.step
CARD = {"card_number": "4242424242424242", "card_exp_month": "10", "card_exp_year": "2030", "card_holder_name": "Parity User", "card_cvc": "123"}
PMS = [{"payment_method_type": "card", "payment_method_subtypes": [{"payment_method_subtype": t, "card_networks": ["Visa", "Mastercard"], "minimum_amount": 1, "maximum_amount": 68607706, "recurring_enabled": True, "installment_payment_enabled": True} for t in ("credit", "debit")]}]
def connector(name, label):
    return {"connector_type": "payment_processor", "connector_name": name, "connector_label": label, "profile_id": "{PROFILE}",
            "connector_account_details": {"auth_type": "HeaderKey", "api_key": "test_key"}, "payment_methods_enabled": PMS}
AMOUNT = {"currency": "USD", "order_amount": 6540}
PAYBODY = {"amount_details": AMOUNT, "customer_id": "{CUST}", "payment_method_type": "card", "payment_method_subtype": "credit", "payment_method_data": {"card": CARD},
           "return_url": "https://example.com/return", "billing": {"address": {"first_name": "Parity", "last_name": "User", "line1": "1 Main St", "city": "San Francisco", "state": "CA", "zip": "94107", "country": "US"}, "email": "parity@example.com"}}

# --- organization, merchant, profile, keys ---
step("POST /v2/organizations", A, {"organization_name": "v2org_" + SFX}, cap={"ORG": "id"})
step("GET /v2/organizations/{ORG}", A)
step("PUT /v2/organizations/{ORG}", A, {"organization_name": "v2org_renamed_" + SFX, "platform_merchant_id": "none"})
step("POST /v2/merchant-accounts", admin(**ORG), {"merchant_name": "Parity v2 " + SFX, "merchant_details": {"primary_contact_person": "Parity User", "primary_email": "parity@example.com"}}, cap={"M": "id", "PK": "publishable_key"})
step("GET /v2/merchant-accounts/{M}", A)
step("PUT /v2/merchant-accounts/{M}", A, {"merchant_details": {"primary_contact_person": "Renamed User", "primary_email": "parity@example.com"}})
step("GET /v2/organizations/{ORG}/merchant-accounts", A)
step("POST /v2/profiles", admin(**MER), {"profile_name": "v2profile_" + SFX}, cap={"PROFILE": "id"})
step("GET /v2/profiles/{PROFILE}", admin(**MER))
step("PUT /v2/profiles/{PROFILE}", admin(**MER), {"profile_name": "v2profile_renamed_" + SFX})
step("GET /v2/merchant-accounts/{M}/profiles", A)
step("POST /v2/api-keys", admin(**MER), {"name": "v2 key", "expiration": "never"}, cap={"KEY": "api_key", "KEYID": "key_id"})
step("POST /v2/api-keys", admin(**MER), {"name": "v2 key 2", "expiration": "never"}, cap={"KEYID2": "key_id"}, tag="second key")
step("GET /v2/api-keys/list", admin(**MER), query={"limit": 10})
step("GET /v2/api-keys/{KEYID}", admin(**MER))
step("PUT /v2/api-keys/{KEYID}", admin(**MER), {"name": "v2 key renamed"})
# --- connectors ---
step("POST /v2/connector-accounts", admin(**MER, **PRO), connector("stripe_test", "v2_stripe"), cap={"MCA": "id"})
step("POST /v2/connector-accounts", admin(**MER, **PRO), connector("paypal_test", "v2_paypal"), cap={"MCA2": "id"}, tag="second connector")
step("GET /v2/connector-accounts/{MCA}", admin(**MER, **PRO))
step("PUT /v2/connector-accounts/{MCA}", admin(**MER), {"connector_type": "payment_processor", "status": "active", "merchant_id": "{M}", "connector_label": "v2_stripe_renamed"})
step("GET /v2/profiles/{PROFILE}/connector-accounts", admin(**MER, **PRO))
# --- customers ---
step("POST /v2/customers", API, {"name": "Parity User", "email": "parity@example.com", "merchant_reference_id": "cref_" + SFX, "phone": "999999999", "phone_country_code": "+65"}, cap={"CUST": "id"})
step("POST /v2/customers", API, {"name": "Second User", "email": "parity2@example.com", "merchant_reference_id": "cref2_" + SFX}, cap={"CUST2": "id"}, tag="second customer")
step("GET /v2/customers/{CUST}", API)
step("PUT /v2/customers/{CUST}", API, {"name": "Parity Renamed", "email": "parity@example.com"})
step("GET /v2/customers/list", API, query={"limit": 10})
step("GET /v2/customers/reference/cref_" + SFX, API)
# --- payments ---
step("POST /v2/payments/create-intent", API, {"amount_details": AMOUNT, "customer_id": "{CUST}", "description": "v2 intent"}, cap={"PAY": "id", "CS": "client_secret"})
step("GET /v2/payments/{PAY}/get-intent", API)
step("PUT /v2/payments/{PAY}/update-intent", API, {"amount_details": {"currency": "USD", "order_amount": 7654}})
step("GET /v2/payments/{PAY}/payment-methods", client("CS"))
step("POST /v2/payments/{PAY}/eligibility/check-balance-and-apply-pm-data", client("CS"), {"payment_methods": []})
step("POST /v2/payments/{PAY}/create-external-sdk-tokens", client("CS"), {})
step("POST /v2/payments/{PAY}/confirm-intent", client("CS"), {"payment_method_type": "card", "payment_method_subtype": "credit", "payment_method_data": {"card": CARD}})
step("GET /v2/payments/{PAY}", API, query={"force_sync": "true"})
step("POST /v2/payments", API, PAYBODY, cap={"PAYB": "id"}, tag="create and confirm")
step("GET /v2/payments/{PAYB}", API, query={"force_sync": "false"}, tag="retrieve")
step("GET /v2/payments/list", API, query={"limit": 10})
step("GET /v2/payments/list", API, query={"limit": 10, "customer_id": "{CUST}", "currency": "USD", "connector": "stripe_test"}, tag="filtered")
# --- refunds ---
step("POST /v2/refunds", API, {"payment_id": "{PAYB}", "merchant_reference_id": "ref_" + SFX, "amount": 654, "refund_type": "instant"}, cap={"REF": "id"})
step("GET /v2/refunds/{REF}", API)
step("PUT /v2/refunds/{REF}/update-metadata", API, {"reason": "paid by mistake", "metadata": {"k": "v"}})
step("POST /v2/refunds/list", API, {"limit": 10})
# --- saved payment methods ---
PM = {"payment_method_type": "card", "payment_method_subtype": "credit", "customer_id": "{CUST}", "storage_type": "persistent", "payment_method_data": {"card": CARD}}
step("POST /v2/payment-methods", API, PM, cap={"PM": "id"})
step("GET /v2/payment-methods/{PM}", API)
step("PUT /v2/payment-methods/{PM}/update-saved-payment-method", API, {"payment_method_data": {"card": {"card_holder_name": "Parity Updated"}}})
step("GET /v2/customers/{CUST}/saved-payment-methods", API)
step("GET /v2/payment-methods/{PM}/check-network-token-status", API)
step("POST /v2/payment-methods/create-intent", API, {"customer_id": "{CUST}"}, cap={"PMI": "id"})
step("POST /v2/payment-methods/{PMI}/confirm-intent", API, {"payment_method_type": "card", "payment_method_subtype": "credit", "payment_method_data": {"card": CARD}})
step("GET /v2/payment-methods/token/token_missing/details", API, tag="/v2/payment-methods/token/{token}/details")
# --- payment method sessions ---
step("POST /v2/payment-method-sessions", API, {"customer_id": "{CUST}", "storage_type": "persistent"}, cap={"PMS": "id", "PMSCS": "client_secret"})
step("GET /v2/payment-method-sessions/{PMS}", API)
step("GET /v2/payment-method-sessions/{PMS}/list-payment-methods", client("PMSCS"))
step("POST /v2/payment-method-sessions/{PMS}/confirm", client("PMSCS"), {"payment_method_type": "card", "payment_method_subtype": "credit", "payment_method_data": {"card": CARD}})
step("PUT /v2/payment-method-sessions/{PMS}/update-saved-payment-method", client("PMSCS"), {"payment_method_data": {"card": {"card_holder_name": "Session Updated"}}, "payment_method_token": "token_missing"})
step("DELETE /v2/payment-method-sessions/{PMS}", client("PMSCS"), {"payment_method_token": "token_missing"})
# --- routing ---
step("POST /v2/routing-algorithms", API, {"name": "v2 priority", "description": "parity", "profile_id": "{PROFILE}", "algorithm": {"type": "priority", "data": [{"connector": "stripe_test", "merchant_connector_id": "{MCA}"}]}}, cap={"RA": "id"})
step("GET /v2/routing-algorithms/{RA}", API)
step("PATCH /v2/profiles/{PROFILE}/activate-routing-algorithm", API, {"routing_algorithm_id": "{RA}"})
step("GET /v2/profiles/{PROFILE}/routing-algorithm", API, query={"limit": 10})
step("PATCH /v2/profiles/{PROFILE}/deactivate-routing-algorithm", API)
step("GET /v2/profiles/{PROFILE}/fallback-routing", API)
step("PATCH /v2/profiles/{PROFILE}/fallback-routing", API, [{"connector": "stripe_test", "merchant_connector_id": "{MCA}"}, {"connector": "paypal_test", "merchant_connector_id": "{MCA2}"}])
# --- tokenization, proxy, revenue recovery ---
step("POST /v2/tokenize", API, {"customer_id": "{CUST}", "token_request": {"payment_method_data": {"card": {"card_holder_name": "test name"}}}}, cap={"TOK": "id"})
step("DELETE /v2/tokenize/{TOK}", API, {"customer_id": "{CUST}", "session_id": "{PMS}"})
step("POST /v2/proxy", API, {"destination_url": "https://api.example.com/payments", "headers": {"Content-Type": "application/json"}, "method": "POST", "request_body": {"amount": 6540}, "token": "{PM}", "token_type": "payment_method_id"})
step("POST /v2/recovery", API, {"amount_details": AMOUNT, "merchant_reference_id": "rec_" + SFX, "transaction_status": "failure", "payment_method_type": "card", "payment_method_sub_type": "credit",
     "transaction_created_at": "2026-12-01T10:00:00.000Z", "connector_customer_id": "cc_1", "billing_started_at": "2026-12-01T10:00:00.000Z", "connector_transaction_id": "ct_1"})
step("POST /v2/recovery/rec_" + SFX + "/cancel", API, tag="/v2/recovery/{merchant_reference_id}/cancel")
step("GET /v2/process-trackers/revenue-recovery-workflow/rr_missing", API, tag="/v2/process-trackers/revenue-recovery-workflow/{id}")
# --- deletes, last ---
step("DELETE /v2/payment-methods/{PM}", API)
step("DELETE /v2/customers/{CUST2}", API)
step("DELETE /v2/api-keys/{KEYID2}", admin(**MER))
step("DELETE /v2/connector-accounts/{MCA2}", admin(**MER, **PRO))

if __name__ == "__main__":
    h.main(steps=list(h.S), out="v2.json")
    print("wrote parity/v2.json")
