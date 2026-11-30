# Opt-in V1 migration source preservation

`POST /payment_methods/migrate-batch` accepts optional multipart
`preserve_source_data=true`. Omitted/false preserves legacy batch semantics.
This is a migration conversion contract, not a claim of storage or debit usability.

Strict mode:

- Requires one form MCA and rejects conflicting row merchant/MCA references before
  customer processing. CSV columns cannot enable the internal flag.
- Preserves partial billing and separates customer and cardholder names.
- Omits absent network tokens and rejects incomplete explicit token input.
- Preserves connector customer references alongside instrument references in PM
  mandate metadata; existing customer creation still receives the same MCA mapping.
- Reuses existing customers only when each incoming MCA reference already matches.
  It performs no existing-customer update. Missing/conflicting maps require explicit
  reconciliation, avoiding a read/merge/write overwrite race.

ACH uses its existing dedicated storage path and optional bank type/country model.
NTID remains `original_transaction_id` -> `network_transaction_id`. No ignored
TLID, ACH-use or source-default fields or related behavior are introduced.

Tests cover legacy/strict conversion, exact IDs, partial addresses, separate holder
names, token absence/completeness, NTID, ACH personal/business details, form target
conflicts and matching/missing/conflicting existing customer references. These are
source compatibility tests, not router/vault integration or persistence verification.
Actual deployment must verify customer/PM/vault ownership, metadata persistence,
duplicate behavior and failure recovery. Request-derived migration flags are not
read-back evidence. No payment or debit is part of this change.
