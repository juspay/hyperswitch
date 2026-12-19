#!/usr/bin/env bash
# End-to-end demo of time-of-day failover routing (see SPEC.md, README "Demo").
# Starts the router stack, creates a merchant with two dummy connectors (stripe_test first,
# which the demo config keeps in maintenance), sends one card payment and shows that it was
# routed to paypal_test, plus the maintenance_routing_decision log line that explains why.
set -euo pipefail

BASE_URL="${BASE_URL:-http://localhost:8080}"
ADMIN_KEY="${ADMIN_KEY:-test_admin}" # admin_api_key in config/docker_compose.toml
COMPOSE=(docker compose -f docker-compose.yml -f docker-compose.demo.yml)

# Pull a string field out of a JSON response without needing jq.
json_field() { sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p" | head -n1; }

post() { # post <path> <auth header> <json body>
  curl -sS --fail-with-body -X POST "$BASE_URL$1" \
    -H "Content-Type: application/json" -H "$2" -d "$3"
}
ADMIN_AUTH="Authorization: admin-api-key=$ADMIN_KEY"

echo "==> Starting postgres and redis"
"${COMPOSE[@]}" up -d --wait pg redis-standalone

echo "==> Running database migrations"
"${COMPOSE[@]}" run --rm -T migration_runner </dev/null

# The router refuses to start without this config row; upstream CI seeds it the same way.
echo "==> Seeding payment_callback config"
"${COMPOSE[@]}" exec -T pg psql -U db_user -d hyperswitch_db -v ON_ERROR_STOP=1 \
  < .github/data/payment_callback_config.sql
# Config reads go through redis; drop any "missing" result cached by an earlier failed start.
"${COMPOSE[@]}" exec -T redis-standalone sh -c \
  "redis-cli --scan --pattern '*payment_callback*' | xargs -r redis-cli del" >/dev/null

echo "==> Starting router"
"${COMPOSE[@]}" up -d --force-recreate hyperswitch-server

echo "==> Waiting for $BASE_URL/health"
for _ in $(seq 1 60); do
  curl -sf "$BASE_URL/health" >/dev/null && break
  sleep 5
done
curl -sf "$BASE_URL/health" >/dev/null || { echo "router did not become healthy"; exit 1; }

merchant_id="demo_$(date +%s)"
echo "==> Creating merchant $merchant_id"
post /accounts "$ADMIN_AUTH" "{\"merchant_id\":\"$merchant_id\",\"merchant_name\":\"Maintenance Window Demo\"}" >/dev/null

api_key=$(post "/api_keys/$merchant_id" "$ADMIN_AUTH" '{"name":"demo","expiration":"never"}' | json_field api_key)

card_methods='[{"payment_method":"card","payment_method_types":[{"payment_method_type":"credit","card_networks":["Visa","Mastercard"],"minimum_amount":1,"maximum_amount":68607706,"recurring_enabled":true,"installment_payment_enabled":true}]}]'
for connector in stripe_test paypal_test; do # creation order = default fallback order
  echo "==> Creating connector account $connector"
  post "/account/$merchant_id/connectors" "api-key: $api_key" "{\"connector_type\":\"payment_processor\",\"connector_name\":\"$connector\",\"connector_account_details\":{\"auth_type\":\"HeaderKey\",\"api_key\":\"test_key\"},\"test_mode\":true,\"disabled\":false,\"payment_methods_enabled\":$card_methods}" >/dev/null
done

echo "==> Sending a card payment (default order: stripe_test, paypal_test)"
payment_body='{"amount":6540,"currency":"USD","confirm":true,"capture_method":"automatic","payment_method":"card","payment_method_type":"credit","payment_method_data":{"card":{"card_number":"4242424242424242","card_exp_month":"10","card_exp_year":"35","card_holder_name":"Demo User","card_cvc":"123"}}}'
payment=$(post /payments "api-key: $api_key" "$payment_body")
payment_id=$(echo "$payment" | json_field payment_id)
echo "    payment_id: $payment_id"
echo "    status:     $(echo "$payment" | json_field status)"
echo "    connector:  $(echo "$payment" | json_field connector)   (expected: paypal_test)"

echo "==> Decision trace from router logs"
sleep 2
"${COMPOSE[@]}" logs hyperswitch-server 2>/dev/null | grep "maintenance_routing_decision" | grep "$payment_id" | tail -n1

cat <<EOF

==> Send another payment without re-running make demo (router keeps running):
curl -s -X POST '$BASE_URL/payments' -H 'Content-Type: application/json' -H 'api-key: $api_key' -d '$payment_body'

==> Then see its decision trace (replace <payment_id>):
${COMPOSE[*]} logs hyperswitch-server | grep maintenance_routing_decision | grep <payment_id>
EOF
