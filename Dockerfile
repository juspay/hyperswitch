ARG BINARY=router
ARG BIN_DIR=/local/bin
ARG CONFIG_DIR=/local/config

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS runtime

FROM public.ecr.aws/docker/library/rust:trixie AS builder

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
RUN cargo build \
    --profile ${CARGO_BUILD_PROFILE} \
    --no-default-features \
    --features release \
    --features ${VERSION_FEATURE_SET} \
    ${EXTRA_FEATURES}

# Stage the binary at a profile-independent path for the runtime stage
# (cargo places the `dev` profile under `target/debug`). BINARY is consumed
# after the build so the build layer stays shared across images.
ARG BINARY
RUN mkdir -p /router/out \
    && cp "/router/target/$([ "${CARGO_BUILD_PROFILE}" = "dev" ] && echo debug || echo "${CARGO_BUILD_PROFILE}")/${BINARY}" "/router/out/${BINARY}"

# Copy only linked libraries not already supplied by distroless.
COPY --from=runtime /usr/lib/ /runtime-base/usr/lib/
ARG CONFIG_DIR
ARG BIN_DIR

RUN set -eu; \
    mkdir -p "/rootfs${CONFIG_DIR}" "/rootfs${BIN_DIR}"; \
    cp /router/config/payment_required_fields_v2.toml "/rootfs${CONFIG_DIR}/"; \
    cp "/router/out/${BINARY}" "/rootfs${BIN_DIR}/"; \
    ln -s "${BIN_DIR}/${BINARY}" /rootfs/app; \
    ldd "/rootfs${BIN_DIR}/${BINARY}" > /tmp/runtime-libraries; \
    if grep -q 'not found' /tmp/runtime-libraries; then \
        cat /tmp/runtime-libraries >&2; \
        exit 1; \
    fi; \
    awk '$2 == "=>" && $3 ~ /^\// {print $3} $1 ~ /^\// {print $1}' /tmp/runtime-libraries > /tmp/library-paths; \
    test -s /tmp/library-paths; \
    while IFS= read -r lib; do \
        path="$(readlink -f "$(dirname "$lib")")/$(basename "$lib")"; \
        test -e "/runtime-base$path" || install -D "$lib" "/rootfs$path"; \
    done < /tmp/library-paths

FROM runtime

ARG CONFIG_DIR
ARG BIN_DIR
ARG BINARY
ARG RUN_ENV=sandbox
ARG SCHEDULER_FLOW=consumer

COPY --from=builder /rootfs/ /

EXPOSE 8080
ENV TZ=Etc/UTC \
    RUN_ENV=${RUN_ENV} \
    CONFIG_DIR=${CONFIG_DIR} \
    SCHEDULER_FLOW=${SCHEDULER_FLOW} \
    BINARY=${BINARY} \
    RUST_MIN_STACK=6291456

WORKDIR ${BIN_DIR}
# A build-time symlink selects the binary without a runtime shell. The binary
# runs as PID 1 and receives termination signals directly.
CMD ["/app"]
