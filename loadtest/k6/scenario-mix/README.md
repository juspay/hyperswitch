# Console load engine

This directory contains the k6 engine used by the [load-test console](../../console/README.md).
The console owns configuration, fixture compatibility, scheduling, fault recovery,
recording and reconciliation. No legacy runner or deployment scripts are required.

Build the native recorder with Go 1.27.4 and a C compiler:

```sh
bash recorder/build.sh
```

This also installs the stock k6 it runs, unmodified and as a separate program.
k6 is licensed under AGPL-3.0; its source is at https://github.com/grafana/k6/tree/v1.8.2.
Set `K6_STOCK_BINARY` to use another k6 executable.

Console runs pace load over k6's gRPC client, which adds to `data_sent` and
`data_received`. Their summaries omit both; a threshold on either includes that traffic.

The engine exports `fixtures` and `load` from `run.mjs`. It calls the configured
Router and payment-method service directly, records responses through the
SQLite recorder, and emits progress for the console and optional remote worker.
`superposition.mjs` applies and verifies fixture defaults; `reconcile.mjs` supports
CSV reconciliation, while the console compares against PostgreSQL directly.

Run engine tests (from this directory):

```sh
K6_SQLITE_BINARY="$PWD/bin/k6-sqlite" node --test test/*.test.mjs
```

Keep generated binaries, merchant credentials, recordings and runtime configuration
out of version control. See `.gitignore` and the console documentation.
