#!/bin/sh
# One payment flow against the POC router: merchant, API key, connector, payment, retrieve, refund, list.
# Uses the admin key from app/config/docker_compose.toml and a built-in dummy connector, so nothing leaves this machine.
# Usage: ./flow.sh <label>     responses are saved under app/run-<label>/
# BASE and CONFIG point it at a different router (see main/run-router.sh).
set -e
cd "$(dirname "$0")"
BASE="${BASE:-http://127.0.0.1:8090}"                      # the router to call
CONFIG="${CONFIG:-app/config/docker_compose.toml}"         # the config file that router was started with
ADMIN=$(sed -n 's/^admin_api_key = "\(.*\)"/\1/p' "$CONFIG")
LABEL="${1:-run}"; OUT="app/run-$LABEL"; mkdir -p "$OUT"
MID="poc_${LABEL}_$(date +%s)"

call() { # name method path key [body]
  name="$1"; method="$2"; path="$3"; key="$4"; body="$5"
  # Older releases read the admin key from the api-key header; current main reads it from Authorization.
  if [ "$key" = "$ADMIN" ]; then auth="Authorization: admin-api-key=$key"; else auth="X-Poc: 1"; fi
  if [ -n "$body" ]; then
    code=$(curl -s -o "$OUT/$name.json" -w '%{http_code}' -X "$method" "$BASE$path" -H 'Content-Type: application/json' -H "api-key: $key" -H "$auth" -d "$body")
  else
    code=$(curl -s -o "$OUT/$name.json" -w '%{http_code}' -X "$method" "$BASE$path" -H "api-key: $key" -H "$auth")
  fi
  printf '%-18s HTTP %s  ' "$name" "$code"
}
field() { python3 -c "import json,sys; d=json.load(open('$OUT/$1.json')); print(d.get('$2') if isinstance(d, dict) else '')" 2>/dev/null; }
show() { python3 - "$OUT/$1.json" "$@" <<'PY'
import json, sys
try: d = json.load(open(sys.argv[1]))
except Exception as e: print("unparseable response"); sys.exit()
if isinstance(d, dict) and "error" in d: print("ERROR:", json.dumps(d["error"])[:300]); sys.exit()
print(", ".join(f"{k}={d.get(k)}" for k in sys.argv[3:]) if isinstance(d, dict) else f"{len(d)} items")
PY
}

call health GET /health "" ; echo "$(cat "$OUT/health.json")"
call merchant POST /accounts "$ADMIN" "{\"merchant_id\":\"$MID\",\"merchant_name\":\"POC merchant\"}"; show merchant merchant_id default_profile
call api_key POST "/api_keys/$MID" "$ADMIN" '{"name":"poc key","expiration":"never"}'; show api_key key_id
KEY=$(field api_key api_key)
call connector POST "/account/$MID/connectors" "$KEY" '{"connector_type":"payment_processor","connector_name":"stripe_test","connector_account_details":{"auth_type":"HeaderKey","api_key":"test_key"},"test_mode":true,"disabled":false,"payment_methods_enabled":[{"payment_method":"card","payment_method_types":[{"payment_method_type":"credit","card_networks":["Visa","Mastercard"],"minimum_amount":1,"maximum_amount":68607706,"recurring_enabled":true,"installment_payment_enabled":true},{"payment_method_type":"debit","card_networks":["Visa","Mastercard"],"minimum_amount":1,"maximum_amount":68607706,"recurring_enabled":true,"installment_payment_enabled":true}]}]}'; show connector merchant_connector_id connector_name status
call payment POST /payments "$KEY" '{"amount":6540,"currency":"USD","confirm":true,"capture_method":"automatic","customer_id":"poc_customer","email":"poc@example.com","description":"POC payment","payment_method":"card","payment_method_type":"credit","authentication_type":"no_three_ds","return_url":"https://example.com/return","payment_method_data":{"card":{"card_number":"4242424242424242","card_exp_month":"10","card_exp_year":"30","card_holder_name":"POC User","card_cvc":"123"}},"billing":{"address":{"line1":"1 Main St","city":"San Francisco","state":"CA","zip":"94107","country":"US","first_name":"POC","last_name":"User"}},"metadata":{"order_ref":"poc-1"}}'; show payment payment_id status amount connector
PID=$(field payment payment_id)
call payment_get GET "/payments/$PID" "$KEY"; show payment_get payment_id status amount_received
call refund POST /refunds "$KEY" "{\"payment_id\":\"$PID\",\"amount\":1000,\"reason\":\"POC refund\"}"; show refund refund_id status amount
RID=$(field refund refund_id)
call refund_get GET "/refunds/$RID" "$KEY"; show refund_get refund_id status
call payment_list GET "/payments/list?limit=5" "$KEY"; show payment_list size
call customer_get GET /customers/poc_customer "$KEY"; show customer_get customer_id email
echo "merchant=$MID payment=$PID refund=$RID"
