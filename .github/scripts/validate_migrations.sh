#!/bin/bash

# validate_migrations.sh
# Validates database migrations for breaking changes and warnings
# Usage: ./validate_migrations.sh <migration_folder>

set -euo pipefail

MIGRATION_FOLDER="${1:-migrations}"
BASE_REF="${BASE_REF:-origin/main}"
RULES_FILE="${RULES_FILE:-.github/api-migration-compatibility/migration-rules.yaml}"

echo "Validating migrations in: $MIGRATION_FOLDER"

# Check if migration directory exists
if [[ ! -d "$MIGRATION_FOLDER" ]]; then
  echo "breaking_changes=0" >> "$GITHUB_OUTPUT"
  echo "warnings=0" >> "$GITHUB_OUTPUT"
  echo "Directory $MIGRATION_FOLDER does not exist, skipping validation"
  exit 0
fi

# Find new migrations
NEW_MIGRATIONS=$(git diff --name-only --diff-filter=AM "$BASE_REF"...HEAD -- "$MIGRATION_FOLDER/**/up.sql" 2>/dev/null || echo "")

if [[ -z "$NEW_MIGRATIONS" ]]; then
  echo "breaking_changes=0" >> "$GITHUB_OUTPUT"
  echo "warnings=0" >> "$GITHUB_OUTPUT"
  echo "No new migrations found in $MIGRATION_FOLDER"
  exit 0
fi

# Extract breaking rule patterns
BREAKING_PATTERNS=$(
  for rule in $(yq ".folder_rules.${MIGRATION_FOLDER}.breaking[]" "$RULES_FILE" 2>/dev/null || echo ""); do
    if [[ -n "$rule" ]]; then
      yq ".rule_patterns.$rule.pattern" "$RULES_FILE"
    fi
  done | paste -sd'|' -
)

# Extract warning rule patterns
WARNING_PATTERNS=$(
  for rule in $(yq ".folder_rules.${MIGRATION_FOLDER}.warnings[]" "$RULES_FILE" 2>/dev/null || echo ""); do
    if [[ -n "$rule" ]]; then
      yq ".rule_patterns.$rule.pattern" "$RULES_FILE"
    fi
  done | paste -sd'|' -
)

# The NOT NULL rule uses a negative lookahead, which requires PCRE.
check_patterns() {
  local severity=$1 patterns=$2 file=$3 status
  local -a lines
  local matches
  MATCH_COUNT=0
  if matches=$(grep --ignore-case --line-number --perl-regexp -e "$patterns" "$file"); then
    mapfile -t lines <<< "$matches"
    echo "$severity: $file"
    printf '  %s\n' "${lines[@]}"
    MATCH_COUNT=${#lines[@]}
  else
    status=$?
    # grep returns 1 for no matches. Invalid patterns must fail the check.
    [[ $status == 1 ]] || exit "$status"
  fi
}

BREAKING=0
WARNINGS=0

while IFS= read -r file; do
  [[ -z "$file" ]] && continue

  check_patterns BREAKING "$BREAKING_PATTERNS" "$file"
  BREAKING=$((BREAKING + MATCH_COUNT))

  check_patterns WARNING "$WARNING_PATTERNS" "$file"
  WARNINGS=$((WARNINGS + MATCH_COUNT))
done <<< "$NEW_MIGRATIONS"

echo "breaking_changes=$BREAKING" >> "$GITHUB_OUTPUT"
echo "warnings=$WARNINGS" >> "$GITHUB_OUTPUT"

if [[ $BREAKING -gt 0 ]]; then
  echo "::error::Breaking changes detected in $MIGRATION_FOLDER database migrations."
  echo "::error::Found $BREAKING breaking change(s)."
  exit 1
fi