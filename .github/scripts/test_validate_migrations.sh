#!/bin/bash
# Run from the repository root with GNU grep and yq v4.
set -euo pipefail

validator="$PWD/.github/scripts/validate_migrations.sh"
export RULES_FILE="$PWD/.github/api-migration-compatibility/migration-rules.yaml"
workdir=$(mktemp -d)
trap 'rm -rf "$workdir"' EXIT
cd "$workdir"
export GITHUB_OUTPUT="$PWD/output"

git init -q
git -c user.name=Test -c user.email=test@example.org commit -qm base --allow-empty
export BASE_REF=HEAD^

for folder in migrations v2_migrations v2_compatible_migrations; do
  mkdir -p "$folder/001"
  cat > "$folder/001/up.sql" <<'SQL'
ALTER TABLE items ADD COLUMN quantity int NOT NULL;
alter table items add column stocked boolean not null;
ALTER TABLE items ADD COLUMN price int DEFAULT 0 NOT NULL;
ALTER TABLE items ADD COLUMN visible boolean NOT NULL DEFAULT true;
DROP INDEX items_idx;
SQL
done
git add .
git -c user.name=Test -c user.email=test@example.org commit -qm migrations

for folder in migrations v2_migrations v2_compatible_migrations; do
  : > "$GITHUB_OUTPUT"
  status=0
  bash "$validator" "$folder" > report || status=$?
  cat report
  [[ $status == 1 ]]
  grep -qx 'breaking_changes=2' "$GITHUB_OUTPUT"
  grep -qx 'warnings=1' "$GITHUB_OUTPUT"
  grep -q '^  1:ALTER TABLE' report
  grep -q '^  2:alter table' report
done

# A warning on its own must not block a migration.
sed -i '1,2d' migrations/001/up.sql
git -c user.name=Test -c user.email=test@example.org commit -qam defaults
: > "$GITHUB_OUTPUT"
bash "$validator" migrations
grep -qx 'breaking_changes=0' "$GITHUB_OUTPUT"
grep -qx 'warnings=1' "$GITHUB_OUTPUT"

# A malformed rule must not be mistaken for a successful check.
yq '.rule_patterns.drop_table.pattern = "("' "$RULES_FILE" > invalid.yaml
status=0
RULES_FILE=invalid.yaml bash "$validator" migrations || status=$?
[[ $status == 2 ]]
