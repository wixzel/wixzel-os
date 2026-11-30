# Files only the bootc images have (x86-64, arm64-generic)

`image/Containerfile` copies this folder over the root after the packages.
These files aren't in an RPM, because `containers-common` owns
`/etc/containers/policy.json` and the Pi's package-based image doesn't use
any of them. ADR-0026, "the other devices":

- `etc/containers/policy.json` and `registries.d/wixzel.yaml`: anything from
  `ghcr.io/wixzel` must carry a cosign signature by
  `/usr/share/wixzel/update/cosign.pub`. Everything else keeps Fedora's
  default.
- `usr/share/wixzel/update/cosign.pub`: the public half of the key CI signs
  the images with (the `COSIGN_PRIVATE_KEY` secret). `dev/cosign-key.sh`
  makes the pair.
- `wixzel-bootc-stage.timer`: downloads and stages a new image in the
  background (`bootc upgrade`, without `--apply`). It's used in place of
  Fedora's `bootc-fetch-apply-updates.timer`, which would restart the
  computer by itself. The update applies on the user's next restart.
- `etc/greenboot/check/required.d/50-wixzel.sh`: the boot health check.
  greenboot rolls back an image that fails it (not verified on our images).
