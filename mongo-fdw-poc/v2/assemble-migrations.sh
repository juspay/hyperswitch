#!/bin/sh
# Build the migration set for the v2 schema, the way the repository's justfile does for `just migrate_v2`:
# the v1 migrations, then the v2-compatible ones prefixed with 8, then the v2-only ones prefixed with 9.
# Result: v2/migrations, ready for ./init-db.sh <database> v2/migrations
set -e
cd "$(dirname "$0")/.."
rm -rf v2/migrations && mkdir -p v2/migrations
cp -r ../migrations/* v2/migrations/
for d in ../v2_compatible_migrations/*/; do cp -r "$d" "v2/migrations/8$(basename "$d")"; done
for d in ../v2_migrations/*/; do cp -r "$d" "v2/migrations/9$(basename "$d")"; done
echo "assembled $(ls v2/migrations | wc -l | tr -d ' ') migrations"
