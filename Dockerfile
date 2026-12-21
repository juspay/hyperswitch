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
RUN cargo build \
    --profile ${CARGO_BUILD_PROFILE} \
    --no-default-features \
    --features release \
    --features ${VERSION_FEATURE_SET} \
    ${EXTRA_FEATURES}

# Stage the binary at a profile-independent path for the runtime stage
# (cargo places the `dev` profile under `target/debug`). BINARY is consumed
# after the build so the build layer stays shared across images.
ARG BINARY=router
RUN mkdir -p /router/out \
    && cp "/router/target/$([ "${CARGO_BUILD_PROFILE}" = "dev" ] && echo debug || echo "${CARGO_BUILD_PROFILE}")/${BINARY}" "/router/out/${BINARY}"



# Gather only the application and its linked runtime libraries. Build tools and
# shell utilities remain in this intermediate stage.
FROM public.ecr.aws/docker/library/debian:trixie AS runtime-files

ARG CONFIG_DIR=/local/config
ARG BIN_DIR=/local/bin
ARG BINARY=router

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tzdata libpq5 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /router/config/payment_required_fields_v2.toml ${CONFIG_DIR}/payment_required_fields_v2.toml
COPY --from=builder /router/out/${BINARY} ${BIN_DIR}/${BINARY}

RUN set -eu; \
    case "$BINARY" in router|scheduler|drainer) ;; *) exit 1 ;; esac; \
    mkdir -p "/rootfs${BIN_DIR}" "/rootfs${CONFIG_DIR}" /rootfs/etc /rootfs/usr/share /rootfs/tmp; \
    chmod 1777 /rootfs/tmp; \
    cp -L "${BIN_DIR}/${BINARY}" "/rootfs${BIN_DIR}/${BINARY}"; \
    ln -s "${BIN_DIR}/${BINARY}" /rootfs/app; \
    cp -a "${CONFIG_DIR}/." "/rootfs${CONFIG_DIR}/"; \
    ldd "${BIN_DIR}/${BINARY}" > /tmp/runtime-libraries; \
    ! grep -q 'not found' /tmp/runtime-libraries; \
    awk '$2 == "=>" && $3 ~ /^\// {print $3} $1 ~ /^\// {print $1}' /tmp/runtime-libraries > /tmp/library-paths; \
    test -s /tmp/library-paths; \
    while IFS= read -r lib; do \
        mkdir -p "/rootfs$(dirname "$lib")"; \
        cp -L "$lib" "/rootfs$lib"; \
    done < /tmp/library-paths; \
    cp -a /etc/ssl /rootfs/etc/ssl; \
    cp -a /usr/share/zoneinfo /rootfs/usr/share/zoneinfo; \
    printf 'app:x:65532:65532:app:/nonexistent:/sbin/nologin\n' > /rootfs/etc/passwd; \
    printf 'app:x:65532:\n' > /rootfs/etc/group; \
    printf 'hosts: files dns\n' > /rootfs/etc/nsswitch.conf

FROM scratch

ARG CONFIG_DIR=/local/config
ARG BIN_DIR=/local/bin
ARG RUN_ENV=sandbox
# Supported images: router, scheduler (consumer/producer), and drainer.
ARG BINARY=router
ARG SCHEDULER_FLOW=consumer

COPY --from=runtime-files /rootfs/ /

EXPOSE 8080
ENV TZ=Etc/UTC \
    RUN_ENV=${RUN_ENV} \
    CONFIG_DIR=${CONFIG_DIR} \
    SCHEDULER_FLOW=${SCHEDULER_FLOW} \
    BINARY=${BINARY} \
    RUST_MIN_STACK=6291456

USER 65532:65532
WORKDIR ${BIN_DIR}
# A build-time symlink selects the binary without a runtime shell. The binary
# runs as PID 1 and receives termination signals directly.
ENTRYPOINT ["/app"]
