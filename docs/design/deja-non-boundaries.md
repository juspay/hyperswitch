# Deja: sites deliberately left un-instrumented

Most of the record/replay work is about choosing where a boundary goes. An equally
load-bearing set of decisions is where a boundary deliberately does **not** go. Those
choices are invisible in the code — an absent boundary looks identical to an oversight —
so they are recorded here, and the call sites carry a one-line pointer back to this file.

Two failure modes motivate every entry below.

**Nesting.** A boundary that wraps other boundaries is substituted as a unit on replay.
Substituting the outer call returns the recorded reply *without executing the body*, so
the inner boundaries never run and their events are silently missing from the replay. An
outer boundary over instrumented inner calls therefore does not add fidelity; it removes it.

**Recording a secret that the seam already handles.** Where non-determinism enters at a
narrow seam, instrumenting the seam records the minimum. Instrumenting the surrounding
computation instead records its output — which may be the very secret the seam was chosen
to keep off disk.

## `crypto_operation` — `hyperswitch_domain_models::type_encryption`

Not a boundary. It still runs on replay; the crypto primitives it calls are the boundaries.

Replay holds no production secret: not the master key, not a merchant's data key. So every
operation whose result depends on a key is recorded and served, at the narrowest place the key is
used: the primitives in `common_utils::crypto` (`GcmAes256::encode_message` and `decode_message`,
the HMACs, BLAKE3, Ed25519, RSA, 3DES, and the digests). Each records its algorithm and its
message, never its key. Instrumenting `crypto_operation` instead would fail all three ways this
file warns about:

- **Nesting.** It wraps the key-manager boundary (`call_encryption_service`) and the AES
  primitives; substituting it would drop their events.
- **Non-`serde` output.** `CryptoOutput` and `Encryptable` do not serialize, so its result could
  not be substituted.
- **Secrets on the tape.** Its output is the plaintext, including the merchant's data key after
  `DecryptLocally`.

Recording the primitives does put plaintexts and data keys into the recorded events, so the
recording sink rewrites them before they are written (`router_env::request_id::stand_in`):
ciphertext becomes a keyed, same-length stand-in that keeps its nonce; a data key becomes stand-in
bytes; decrypted text becomes its stand-in, and its request learns the pair. The rewrite is a
keyed permutation (`router_env::stand_in_values`), so a value maps to the same stand-in in every
request and process, and replay sees one consistent world of stand-ins.

The AEAD nonce is no longer a seam of its own (`NonceSequence::new`). It is drawn inside
`GcmAes256::encode_message`, which replay does not run.

`generate_aes256_key` is still instrumented (`router::services`), and its recorded key is
rewritten to the same stand-in bytes as everywhere else it appears, so the plaintext data key no
longer reaches the tape.

## `delete_multiple_keys` — `redis_interface` (fred and redis-rs)

Not a boundary. It is a thin wrapper that maps `delete_key` over each key, and `delete_key`
is already hermetic. An outer boundary would nest: substituting the wrapper on replay
returns the recorded reply without executing, skipping the inner `delete_key` calls and
omitting their recorded `DEL` events. The inner boundaries carry record and replay.

## `perform_locking_action` and `free_lock_action` — `router::core::api_locking`

Not boundaries. Acquiring a lock is a redis SETNX-and-get retry loop
(`set_multiple_keys_if_not_exists_and_get_values`); releasing one is a `delete_key` on the
lock key. Neither is an independent source of non-determinism. Once the redis boundary is
hermetic the lock outcome replays deterministically from the recorded redis reply, so a
separate `deja::lock` boundary would only double-record — and substituting it would skip,
and therefore omit, the inner redis call.
