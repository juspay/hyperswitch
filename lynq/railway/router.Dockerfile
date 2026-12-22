# Lynq+ Hyperswitch image, compiled from THIS repository on Railway.
# One image, two roles (see entrypoint.sh): LYNQ_ROLE=router (default) | scheduler
#
# Lighter than the upstream Dockerfile:
#   * only the `router` package is built (router + scheduler binaries), not the whole workspace;
#   * default features, spelled out. The upstream `release` set adds AWS/GCP/OCI KMS clients, gRPC routing
#     and `email`; none is used here, and `email` removes POST /user/signup, which the dashboard needs;
#   * the `router` crate itself is built without optimisation and with LTO off. Optimised, it needs more
#     than 22 GB and stalled Railway's builder for 78 minutes; this way it takes minutes. The other
#     crates keep opt-level 1, and the router mostly waits on I/O. For production set both levels to 3
#     and build on a machine with at least 32 GB.
# Configuration, the Superposition seed and the migrations are baked in, so no Superposition service is
# needed.
FROM public.ecr.aws/docker/library/rust:1.97-trixie AS builder
ARG OPT_LEVEL=1
ARG ROUTER_OPT_LEVEL=0
# Fewer parallel jobs need less memory: diesel and router each take several GB.
ARG CARGO_BUILD_JOBS=
# libprotobuf-dev holds google/protobuf/*.proto. protobuf-compiler only *recommends* it, so
# --no-install-recommends must stay off here. The `test` fails in seconds instead of mid-compile.
RUN apt-get update && apt-get install -y \
      libpq-dev libssl-dev pkg-config protobuf-compiler libprotobuf-dev \
    && test -f /usr/include/google/protobuf/empty.proto
WORKDIR /router
ENV CARGO_INCREMENTAL=0 CARGO_NET_RETRY=10 RUST_BACKTRACE=short
COPY . .
RUN export CARGO_PROFILE_RELEASE_FAST_OPT_LEVEL="${OPT_LEVEL}" CARGO_PROFILE_RELEASE_FAST_LTO=off; \
    if [ -z "$CARGO_BUILD_JOBS" ]; then unset CARGO_BUILD_JOBS; fi; \
    cargo build --locked --profile release-fast --package router --bins \
      --config "profile.release-fast.package.router.opt-level=${ROUTER_OPT_LEVEL}" \
      --no-default-features --features common_default,v1,redis-rs \
    && mkdir -p /out && strip -o /out/router target/release-fast/router \
    && strip -o /out/scheduler target/release-fast/scheduler

FROM public.ecr.aws/docker/library/debian:trixie-slim AS diesel
ARG DIESEL_VERSION=v2.3.5
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl xz-utils
RUN curl --proto '=https' --tlsv1.2 -LsSf \
      "https://github.com/diesel-rs/diesel/releases/download/${DIESEL_VERSION}/diesel_cli-installer.sh" \
      | CARGO_HOME=/opt/diesel sh

FROM public.ecr.aws/docker/library/debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates tzdata libpq5 libssl3t64 curl postgresql-client \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --user-group --system --no-create-home --no-log-init app \
    && mkdir -p /local/bin/files /local/config && chown -R app:app /local/bin/files
COPY --from=diesel /opt/diesel/bin/diesel /usr/local/bin/diesel
COPY config/docker_compose.toml config/superposition_seed.toml config/payment_required_fields_v2.toml /local/config/
COPY migrations /local/migrations
COPY --from=builder /out/router /out/scheduler /local/bin/
COPY --chmod=755 lynq/railway/entrypoint.sh /local/bin/entrypoint.sh
ENV TZ=Etc/UTC RUN_ENV=sandbox CONFIG_DIR=/local/config RUST_MIN_STACK=6291456 LYNQ_ROLE=router
USER app:app
WORKDIR /local/bin
EXPOSE 8080
CMD ["/local/bin/entrypoint.sh"]
