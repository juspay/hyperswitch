#!/usr/bin/env python3
"""Analytics endpoints (raw SQL through sqlx) on both routers, for the merchant of the last features run.
Usage: parity/analytics.py        writes parity/analytics.json
"""
import importlib.util, json, os
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("harness", os.path.join(HERE, "harness.py")); h = importlib.util.module_from_spec(spec); spec.loader.exec_module(h)
h.S.clear()
RUN = json.load(open(os.path.join(HERE, "features.json")))["run"]
RANGE = {"startTime": "2026-12-01T00:00:00Z", "endTime": "2027-01-01T00:00:00Z"}

def seed_env(name, side, env):
    user = {"email": f"features_{RUN}@example.com", "password": h.test_user()["password"]}
    _, signin = h.http(side["base"], "POST", "/user/signin", {}, user)
    _, final = h.http(side["base"], "GET", "/user/2fa/terminate?skip_two_factor_auth=true", {"Authorization": "Bearer " + signin["token"]}, None)
    return {"JWT": final["token"]}

def metrics(kind, names, group=None, filters=None, granularity=None):
    body = {"timeRange": RANGE, "groupByNames": group or [], "filters": filters or {}, "source": "BATCH", "metrics": names, "delta": True}
    if granularity: body["timeSeries"] = {"granularity": granularity}
    return [body]

P = ["payment_success_rate", "payment_count", "payment_success_count", "payment_processed_amount", "avg_ticket_size", "retries_count", "connector_success_rate"]
h.step("POST /analytics/v1/metrics/payments", "jwt", metrics("payments", P), tag="payments, totals")
h.step("POST /analytics/v1/metrics/payments", "jwt", metrics("payments", P, group=["connector"]), tag="payments, by connector")
h.step("POST /analytics/v1/metrics/payments", "jwt", metrics("payments", P, group=["payment_method", "currency"]), tag="payments, by method and currency")
h.step("POST /analytics/v1/metrics/payments", "jwt", metrics("payments", P[:4], group=["status"], granularity="G_ONEDAY"), tag="payments, by status per day")
h.step("POST /analytics/v1/metrics/payments", "jwt", metrics("payments", P[:4], filters={"currency": ["USD"], "connector": ["stripe_test"]}), tag="payments, filtered")
h.step("POST /analytics/v1/filters/payments", "jwt", {"timeRange": RANGE, "groupByNames": ["connector", "payment_method", "payment_method_type", "currency", "authentication_type", "status"], "source": "BATCH"}, tag="payment filter values")
R = ["refund_success_rate", "refund_count", "refund_success_count", "refund_processed_amount"]
h.step("POST /analytics/v1/metrics/refunds", "jwt", metrics("refunds", R), tag="refunds, totals")
h.step("POST /analytics/v1/metrics/refunds", "jwt", metrics("refunds", R, group=["connector", "currency"]), tag="refunds, by connector and currency")
h.step("POST /analytics/v1/filters/refunds", "jwt", {"timeRange": RANGE, "groupByNames": ["connector", "currency", "refund_status", "refund_type"], "source": "BATCH"}, tag="refund filter values")
D = ["dispute_status_metric", "total_amount_disputed", "total_dispute_lost_amount"]
h.step("POST /analytics/v1/metrics/disputes", "jwt", metrics("disputes", D), tag="disputes, totals")
h.step("POST /analytics/v1/metrics/disputes", "jwt", metrics("disputes", D, group=["connector"]), tag="disputes, by connector")
h.step("POST /analytics/v1/filters/disputes", "jwt", {"timeRange": RANGE, "groupByNames": ["connector", "dispute_stage"], "source": "BATCH"}, tag="dispute filter values")
h.step("GET /analytics/v1/payments/info", "jwt", tag="payment metric catalogue")
if __name__ == "__main__":
    h.main(steps=list(h.S), out="analytics.json", seed_env=seed_env)
