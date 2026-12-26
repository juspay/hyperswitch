#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
# The recorder runs an unmodified k6 as a separate program, installed beside it.
# k6 is not a dependency in go.mod. Keep its version in step with the Dockerfiles.
mkdir -p ../bin
CGO_ENABLED=1 GOTOOLCHAIN=go1.27.4 go build -mod=readonly -trimpath -o ../bin/k6-sqlite ./cmd/k6-sqlite
GOBIN="$(cd ../bin && pwd)" CGO_ENABLED=0 GOTOOLCHAIN=auto go install -trimpath go.k6.io/k6@v1.8.2
