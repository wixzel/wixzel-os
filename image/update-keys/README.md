# Update keys

The Ed25519 public keys an update's manifest may be signed with (ADR-0026),
one `NAME.pub` per key: 64 hex digits, the raw 32-byte public key. They're
installed to `/usr/share/wixzel/update/keys/`. With none, the system refuses
every update.

Make a key pair with `dev/update-key.sh`. The private key goes only to the
`WX_UPDATE_KEY` Actions secret (and an offline backup), never into this
repository.
