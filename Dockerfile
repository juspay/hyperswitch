FROM public.ecr.aws/docker/library/rust:trixie as builder

ARG EXTRA_FEATURES=""
ARG VERSION_FEATURE_SET="v1"

# Which cargo profile compiles the binaries: `release` (default, production),
# `release-fast` (optimized, no LTO, for development cycles) or `dev`
# (unoptimized). Features are untouched by this choice.
ARG CARGO_BUILD_PROFILE=release

RUN apt-get update \
    && apt-get install -y libpq-dev libssl-dev pkg-config protobuf-compiler

# Copying codebase from current dir to /router dir
# and creating a fresh build
WORKDIR /router

# Disable incremental compilation.
#
# Incremental compilation is useful as part of an edit-build-test-edit cycle,
# as it lets the compiler avoid recompiling code that hasn't changed. However,
# on CI, we're not making small edits; we're almost always building the entire
# project from scratch. Thus, incremental compilation on CI actually
# introduces *additional* overhead to support making future builds
# faster...but no future builds will ever occur in any given CI environment.
#
# See https://matklad.github.io/2021/09/04/fast-rust-builds.html#ci-workflow
# for details.
ENV CARGO_INCREMENTAL=0
# Allow more retries for network requests in cargo (downloading crates) and
# rustup (installing toolchains). This should help to reduce flaky CI failures
# from transient network timeouts or other issues.
ENV CARGO_NET_RETRY=10
ENV RUSTUP_MAX_RETRIES=10
# Don't emit giant backtraces in the CI logs.
ENV RUST_BACKTRACE="short"

COPY . .
# Build-only: the drainer writes to Postgres, and cargo unifies features across one build, so
# building it with the rest would bring `postgres` (and diesel) back into the MongoDB router.
# `hsdev` (migrations, not shipped) needs diesel too. The drainer therefore builds as a second
# cargo process with its own target directory (sharing one would serialise the two on its lock),
# concurrently with the rest: the router crate's long single-crate compile leaves most cores idle.
# This step reads no per-image argument, so the router, scheduler and drainer images all share
# its cached layer and none of them compiles anything more.
RUN set -e; \
    cargo build --package drainer \
    --target-dir /router/target-drainer \
    --profile ${CARGO_BUILD_PROFILE} \
    --no-default-features \
    --features release \
    --features ${VERSION_FEATURE_SET} \
    ${EXTRA_FEATURES} & \
    drainer_build=$!; \
    cargo build --workspace --exclude drainer --exclude hsdev \
    --timings \
    --profile ${CARGO_BUILD_PROFILE} \
    --no-default-features \
    --features release \
    --features ${VERSION_FEATURE_SET} \
    ${EXTRA_FEATURES}; \
    wait "${drainer_build}"

# The `--timings` report stays inside the builder stage, so print its slowest units to the build
# log: total time, start offset, frontend and codegen, in seconds. This parses the pretty-printed
# UNIT_DATA of cargo's report, where each unit lists its "frontend" and "codegen" sections.
RUN printf '%9s %9s %9s %9s  %s\n' total_s start_s front_s codegen_s unit; \
    awk -F': ' ' \
    /^    "name":/ { n = $2; t = ""; sec = ""; fr = "-"; cg = "-" } \
    /^    "target":/ { t = $2 } \
    /^    "start":/ { s = $2 + 0 } \
    /^    "duration":/ { d = $2 + 0 } \
    /"frontend",/ { sec = "f" } \
    /"codegen",/ { sec = "c" } \
    /^ +"start":/ { ss = $2 + 0 } \
    /^ +"end":/ { if (sec == "f") fr = sprintf("%.1f", $2 - ss); if (sec == "c") cg = sprintf("%.1f", $2 - ss) } \
    /^  }/ && n != "" { gsub(/[",\\]/, "", n); gsub(/[",\\]/, "", t); printf "%9.1f %9.1f %9s %9s  %s%s\n", d, s, fr, cg, n, t; n = "" }' \
    /router/target/cargo-timings/cargo-timing.html | sort -rn | head -n 25

# BINARY is declared only after the shared build: a build argument read earlier would make each
# image miss that cached layer.
ARG BINARY=router

# Stage the binary at a profile-independent path for the runtime stage
# (cargo places the `dev` profile under `target/debug`).
RUN mkdir -p /router/out \
    && target_dir="/router/target$([ "${BINARY}" = "drainer" ] && echo -drainer || true)" \
    && cp "${target_dir}/$([ "${CARGO_BUILD_PROFILE}" = "dev" ] && echo debug || echo "${CARGO_BUILD_PROFILE}")/${BINARY}" "/router/out/${BINARY}"



FROM public.ecr.aws/docker/library/debian:trixie

# Placing config and binary executable in different directories
ARG CONFIG_DIR=/local/config
ARG BIN_DIR=/local/bin

# Copy this required fields config file
COPY --from=builder /router/config/payment_required_fields_v2.toml ${CONFIG_DIR}/payment_required_fields_v2.toml

# RUN_ENV decides the corresponding config file to be used
ARG RUN_ENV=sandbox

# args for deciding the executable to export. three binaries:
# 1. BINARY=router - for main application
# 2. BINARY=scheduler, SCHEDULER_FLOW=consumer - part of process tracker
# 3. BINARY=scheduler, SCHEDULER_FLOW=producer - part of process tracker
ARG BINARY=router
ARG SCHEDULER_FLOW=consumer

RUN apt-get update \
    && apt-get install -y ca-certificates tzdata libpq-dev curl procps

EXPOSE 8080

ENV TZ=Etc/UTC \
    RUN_ENV=${RUN_ENV} \
    CONFIG_DIR=${CONFIG_DIR} \
    SCHEDULER_FLOW=${SCHEDULER_FLOW} \
    BINARY=${BINARY} \
    RUST_MIN_STACK=6291456

RUN mkdir -p ${BIN_DIR}

COPY --from=builder /router/out/${BINARY} ${BIN_DIR}/${BINARY}

# Create the 'app' user and group
RUN useradd --user-group --system --no-create-home --no-log-init app
USER app:app

WORKDIR ${BIN_DIR}

CMD ./${BINARY}
