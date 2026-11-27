#!/bin/sh
# Build the Wixzel OS bootc image (image/Containerfile) for this machine's
# architecture, then the dev variant with SSH on (image/dev/Containerfile).
# Rootful podman, because `bootc install` (dev/image-disk.sh) reads root's
# image store. In the dev VM: dev/image-build.sh, then dev/image-disk.sh.
# Tags: localhost/wixzel-os:latest and localhost/wixzel-os-dev:latest.
set -eu
cd "$(dirname "$0")/.."
jobs=${CARGO_BUILD_JOBS:-$(( $(nproc) > 2 ? 2 : $(nproc) ))}
sudo podman build --build-arg CARGO_BUILD_JOBS="$jobs" \
  -f image/Containerfile -t localhost/wixzel-os:latest .
sudo podman build -f image/dev/Containerfile -t localhost/wixzel-os-dev:latest .
sudo podman image ls localhost/wixzel-os localhost/wixzel-os-dev
