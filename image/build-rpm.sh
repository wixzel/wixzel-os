#!/bin/sh
# Build our services (release) and package them as one RPM
# (image/wixzel-os.spec). Used by image/Containerfile and the Pi image
# (image/rpi5/build.sh). Needs: rustup's cargo, gcc, gcc-c++, bzip2, curl,
# rpm-build, systemd-rpm-macros, and for the GUI crates fontconfig-devel and
# wayland-devel.
# Usage: image/build-rpm.sh OUT   (the RPM lands in OUT/rpms, binaries in OUT/bin)
# $JOBS limits parallel compile jobs (empty: cargo decides).
# $WX_BUILD: the build number (CI's run number; 0 locally), the packages'
# Release and the number system updates compare (ADR-0026).
set -eu
src=$(cd "$(dirname "$0")/.." && pwd)
out=$1
cd "$src"
dev/fetch-sherpa-onnx.sh
# The model service's engine (llama.cpp, pinned and hash-checked).
dev/fetch-llama.sh
[ -z "${JOBS:-}" ] || export CARGO_BUILD_JOBS="$JOBS"
cargo build --release --locked \
  -p capd -p wxctl -p os-mcp -p wx -p wx-sys -p wx-sandbox -p orchestrator \
  -p wx-model -p wx-voice -p wx-providers -p wx-shell -p wx-welcome -p wx-settings -p wx-files -p wx-store --bins
target=${CARGO_TARGET_DIR:-$src/target}
mkdir -p "$out/bin" "$out/rpms"
find "$target/release" -maxdepth 1 -type f -perm -u+x -exec cp {} "$out/bin/" \;
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rpmbuild -bb image/wixzel-os.spec \
  --define "_topdir $out/rpmbuild" --define "wx_version $version" \
  --define "wx_bin $out/bin" --define "wx_src $src" \
  --define "wx_build ${WX_BUILD:-0}"
cp "$out"/rpmbuild/RPMS/*/*.rpm "$out/rpms/"
ls -l "$out/rpms"
