# Runtime image for the binaries compiled by .github/workflows/lynq-router-image.yml.
# One image, two roles (see entrypoint.sh): LYNQ_ROLE=router (default) | scheduler
# Configuration, the Superposition seed and the migrations are baked in, so no Superposition
# service has to be deployed.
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
COPY --chmod=755 lynq/railway/entrypoint.sh lynq/railway/bin/router lynq/railway/bin/scheduler /local/bin/
ENV TZ=Etc/UTC RUN_ENV=sandbox CONFIG_DIR=/local/config RUST_MIN_STACK=6291456 LYNQ_ROLE=router
USER app:app
WORKDIR /local/bin
EXPOSE 8080
CMD ["/local/bin/entrypoint.sh"]
