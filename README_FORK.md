# Fork: maintenance-window routing (take-home)

Connectors can declare weekly maintenance windows in router config. During a window, and for
`preempt_minutes` before it starts, the connector is moved to the end of the routed list, so the
payment goes to a healthy connector before the first timeout. Spec: [SPEC.md](SPEC.md).
Decisions: [DECISIONS.md](DECISIONS.md) (full log: [docs/decision-log.md](docs/decision-log.md)).

## Quick start

Needs Docker (about 8 GB free for Docker), `make`, `curl` and `bash`.

> **Windows:** clone inside WSL, or run `git config --global core.autocrlf input` before cloning.
> A default Windows checkout converts files to CRLF line endings, and the shell scripts that run
> inside the Linux containers then fail.

```sh
git clone <this repo> && cd hyperswitch
git checkout feat/maintenance-window-routing
make demo
```

`make demo` pulls the prebuilt image `ghcr.io/ashok-bhati/hyperswitch-maintenance-window:demo`,
starts postgres, redis and the router, creates a merchant with two dummy connectors
(`stripe_test`, then `paypal_test`) and sends a card payment. The demo config puts `stripe_test`
in maintenance all day. Expected result: the payment succeeds on `paypal_test`, and the script
prints the router's `maintenance_routing_decision` log line for that payment, with
`original_order` (stripe_test, paypal_test), `final_order` (paypal_test, stripe_test),
`chosen_connector`, `all_in_maintenance` and per-connector `statuses`
(`stripe_test` = `in_window`, `paypal_test` = `available`).

No keys are needed: the script uses the admin key `test_admin` from
`config/docker_compose.toml` and creates the merchant API key itself. The payment request is in
[scripts/demo.sh](scripts/demo.sh). To change the windows, edit `[maintenance_windows]` in
`config/docker_compose.toml` and run `make demo` again.

## Tests

```sh
make test-routing
```

Runs the 19 routing tests in a rust container, no local Rust needed. The first run compiles the
router crate and needs about 16 GB of memory for Docker. With a local Rust toolchain on Linux or WSL:

```sh
cargo test -p router --lib --features email maintenance_window
```

Expected: `test result: ok. 19 passed; 0 failed`.

## Send more payments

At the end, `make demo` prints a ready `curl` command with the merchant API key it created, and a
log command to see the trace. Use them to send more payments (for example after editing the
windows and restarting the router with
`docker compose -f docker-compose.yml -f docker-compose.demo.yml restart hyperswitch-server`)
without re-running the whole demo.