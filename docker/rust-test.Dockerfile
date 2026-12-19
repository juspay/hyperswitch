# Linux toolchain for `make test-routing`, so tests run the same on any host OS.
FROM public.ecr.aws/docker/library/rust:1.94.1-trixie
RUN apt-get update \
    && apt-get install -y libpq-dev libssl-dev pkg-config protobuf-compiler \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
