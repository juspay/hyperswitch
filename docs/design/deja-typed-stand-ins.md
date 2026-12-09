# Deja: stand-ins by type

A recording holds a stand-in in place of every secret. This note records how a stand-in is
chosen and where it is written, and why. Like `deja-non-boundaries.md`, it exists because the
choices are not visible in the code.

## The rule

**The type says what is secret. The value's form says which stand-in.**

- A field is a secret when its type marks it: `Secret<T, Strategy>`, `StrongSecret`, `Email`,
  `CardNumber`, `Encryption`. Hyperswitch learns this without any change to the masking crate, by
  comparing a value serialized as it is with the same value serialized by `masked_serialize`: a
  leaf whose mask differs is a secret.
- The stand-in is a keyed permutation of the value (`router_env::stand_in_values`). The same
  value has the same stand-in in every request, on every pod, on every day, and two values never
  share one. Nothing is remembered between requests.
- Ciphertext (`Secret<Vec<u8>, EncryptionStrategy>`) is typed too, and has its own permutation.
  A row written by one request and read by another months later records the same ciphertext
  stand-in both times, from the type alone.

A stand-in is written where the value is still typed, at capture. It is not found afterwards by
searching the recorded text: a secret is written in many spellings (hex, wire bytes, base64, JSON
inside JSON) and derived into others, and a search cannot tell a secret from a value that is
merely equal to it.

## Encryption

The AES primitives (`common_utils::crypto::GcmAes256`) are the recorded boundary, because their
result depends on a key replay does not hold. A primitive sees bytes, so:

- its typed caller in `type_encryption.rs` names what the plaintext is, with one deja-only line
  (`crypto::deja_capture::plaintext(kind)`), and the boundary records the stand-in for it;
- the ciphertext is typed by the primitive itself and is recorded as its stand-in;
- plaintext nobody named is withheld from the recording and counted
  (`DEJA_PLAINTEXT_WITHHELD`), never recorded.

The boundary stays on the primitives, not on `crypto_operation`, so the encryption code above
them still runs on replay. See the `crypto_operation` entry in `deja-non-boundaries.md`.

The name is held in a thread-local for the length of the call. The local AES path does not
suspend between the name and the primitive. The key manager path does, and is typed at its own
boundary.

## Secret JSON with no field types

Some values are encrypted as `Secret<serde_json::Value>`: a typed value is encoded to JSON first
(`create_encrypted_data`, `#[encrypt(ty = Value)]`) and parsed back only by its reader
(`parse_value`). `hyperswitch_domain_models::secret_json` finds the type again:

1. the document is tried against each type hyperswitch stores this way;
2. a type is accepted only when it is *exactly* the document: parsed and encoded back, it is the
   same document (null members count as absent);
3. the fields that type marks secret are replaced; tags such as `auth_type` and `card_network`
   are kept because the type does not mark them.

A `#[serde(untagged)]` enum is not used: it takes the first variant that parses, and `Address`
and `CustomerData`, whose fields are all optional, parse almost any object.

A document no listed type is exactly is withheld. Adding a new encrypted JSON field therefore
means adding its type to `SECRET_JSON_TYPES`; until then requests that decrypt it are recorded
without that value and cannot be replayed past it.

## Card numbers

A card stand-in keeps its network's test prefix and length, and its check digit is wrong on
purpose. Every card hyperswitch accepts passes the Luhn check, so a stand-in can never be a card
hyperswitch has seen, nor anyone's live card. Replay accepts it because the Luhn check
(`cards::validate::luhn`) is itself a recorded boundary.

## Not by type yet

These still go through the recording-side rewrite (`router_env::request_id::stand_in::rewritten`),
which replaces by value. Each is to move to typed capture at its own boundary:

- database binds, results and row images;
- outgoing HTTP bodies, cache and redis values;
- secret JSON inside an incoming request body;
- connector responses and webhook bodies, which arrive untyped.

A field hyperswitch leaves as a plain `String` (an address's `city`) is not a secret to any of
this. The fix for such a field is to type it.
