#!/bin/sh
# Build wx-hyprland: Hyprland and its libraries from the pinned, hash-checked
# sources in ./sources, into the private prefix /usr/lib/wixzel/hyprland
# (docs/milestones/m4-toolkit.md). Then package that prefix as an RPM.
#
#   packaging/hyprland/build.sh [OUT]     (as root, or with sudo available)
#
# Needs the packages in ./build-deps. Nothing is downloaded except the files
# in ./sources, and each is checked before it's unpacked; CMake's own
# downloads are switched off.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="${1:-$HERE/out}"
PREFIX=/usr/lib/wixzel/hyprland
CACHE="${WX_HYPR_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/wixzel/hyprland-src}"
WORK="$OUT/work"
TOOLS="$WORK/tools"          # build-time only: scanner, protocols, glaze, Lua
JOBS="${WX_HYPR_JOBS:-2}"

as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }

mkdir -p "$CACHE" "$WORK" "$TOOLS"

# --- Fetch and check ---------------------------------------------------------
grep -v '^#' "$HERE/sources" | while read -r name version sha url; do
  [ -n "$name" ] || continue
  file="$CACHE/$name-$version.tar.gz"
  if [ ! -f "$file" ]; then
    curl -fsSL --proto '=https' -o "$file.part" "$url"
    mv "$file.part" "$file"
  fi
  echo "$sha  $file" | sha256sum -c --quiet - || {
    echo "build: $name $version doesn't match its pinned hash; refusing" >&2
    rm -f "$file"
    exit 1
  }
done

unpack() { # name version -> source dir
  dir="$WORK/src/$1-$2"
  if [ ! -d "$dir" ]; then
    mkdir -p "$dir"
    tar -xzf "$CACHE/$1-$2.tar.gz" -C "$dir" --strip-components=1
  fi
  echo "$dir"
}
version() { grep "^$1 " "$HERE/sources" | cut -d' ' -f2; }

export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig:$PREFIX/share/pkgconfig:$TOOLS/lib/pkgconfig:$TOOLS/share/pkgconfig"
export PATH="$TOOLS/bin:$PREFIX/bin:$PATH"

cmake_build() { # name dest [cmake args...]
  name=$1 dest=$2; shift 2
  src="$(unpack "$name" "$(version "$name")")"
  b="$WORK/build/$name"
  cmake -S "$src" -B "$b" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX="$dest" \
    -DCMAKE_INSTALL_LIBDIR=lib \
    -DCMAKE_PREFIX_PATH="$PREFIX;$TOOLS" \
    -DCMAKE_INSTALL_RPATH="$PREFIX/lib" \
    -DFETCHCONTENT_FULLY_DISCONNECTED=ON \
    -DBUILD_TESTING=OFF \
    "$@"
  cmake --build "$b" -j "$JOBS"
  if [ "$dest" = "$PREFIX" ]; then as_root cmake --install "$b"; else cmake --install "$b"; fi
}

# --- Build-time tools ---------------------------------------------------------
[ -x "$TOOLS/bin/hyprwayland-scanner" ] || cmake_build hyprwayland-scanner "$TOOLS"
ls "$TOOLS"/*/pkgconfig/hyprland-protocols.pc >/dev/null 2>&1 || cmake_build hyprland-protocols "$TOOLS"
[ -d "$TOOLS/include/glaze" ] || cmake_build glaze "$TOOLS" -Dglaze_DEVELOPER_MODE=OFF -Dglaze_ENABLE_FUZZING=OFF

# Lua 5.5, static and private: Fedora 44 ships 5.4. Fedora's libinput links
# the system's Lua 5.4, so both end up in Hyprland's process. Hyprland links
# with --export-dynamic; built with hidden visibility, our Lua's symbols stay
# inside the binary and libinput keeps binding to its own 5.4.
if [ ! -f "$TOOLS/lib/liblua55.a" ]; then
  src="$(unpack lua "$(version lua)")"
  make -C "$src/src" clean >/dev/null
  make -C "$src/src" liblua.a MYCFLAGS="-fPIC -O2 -fvisibility=hidden" >/dev/null
  mkdir -p "$TOOLS/lib/pkgconfig" "$TOOLS/include/lua5.5"
  cp "$src/src/liblua.a" "$TOOLS/lib/liblua55.a"
  cp "$src/src/lua.h" "$src/src/luaconf.h" "$src/src/lualib.h" "$src/src/lauxlib.h" \
     "$src/src/lua.hpp" "$TOOLS/include/lua5.5/" 2>/dev/null || \
  cp "$src/src/lua.h" "$src/src/luaconf.h" "$src/src/lualib.h" "$src/src/lauxlib.h" \
     "$TOOLS/include/lua5.5/"
  cat > "$TOOLS/lib/pkgconfig/lua55.pc" <<PC
prefix=$TOOLS
Name: Lua
Description: Lua $(version lua), static, for wx-hyprland
Version: $(version lua)
Libs: -L\${prefix}/lib -llua55 -lm
Cflags: -I\${prefix}/include/lua5.5
PC
fi

# --- Libraries, into the private prefix ---------------------------------------
for lib in hyprutils hyprlang hyprcursor hyprgraphics hyprwire aquamarine; do
  [ -f "$PREFIX/lib/pkgconfig/$lib.pc" ] && \
    grep -q "Version: $(version $lib)" "$PREFIX/lib/pkgconfig/$lib.pc" && continue
  cmake_build "$lib" "$PREFIX"
done

# --- Hyprland -------------------------------------------------------------------
# Unpacked afresh with our patches: apps' own maximise and minimise buttons
# (hyprland-xdg-states.patch), and the Frost texture taken from the
# wallpaper alone (hyprland-frost-wallpaper.patch, ADR-0017), and a click
# in a window taking back the keyboard (hyprland-click-focus.patch, R2.55),
# and redrawing where a shadowed app is drawn (hyprland-geometry-damage.patch, R2.60).
rm -rf "$WORK/src/Hyprland-$(version Hyprland)"
src="$(unpack Hyprland "$(version Hyprland)")"
patch -d "$src" -p1 --quiet < "$HERE/hyprland-xdg-states.patch"
patch -d "$src" -p1 --quiet < "$HERE/hyprland-frost-wallpaper.patch"
patch -d "$src" -p1 --quiet < "$HERE/hyprland-click-focus.patch"
patch -d "$src" -p1 --quiet < "$HERE/hyprland-geometry-damage.patch"
cmake_build Hyprland "$PREFIX" -DNO_HYPRPM=ON -DBUILD_HYPRTESTER=OFF

# Our Lua must not be visible to the libraries Hyprland loads (see above).
if nm -D --defined-only "$PREFIX/bin/Hyprland" | grep -q ' lua_'; then
  echo "build: Hyprland exports Lua symbols; refusing" >&2
  exit 1
fi

# --- hyprbars: the title bar on every window ---------------------------------
# From hyprland-plugins, with our tile-button patch (hyprbars-tiles.patch),
# built against the headers just installed. It must call no Lua function
# (ours is hidden), so the build refuses one that needs any lua_ symbol.
rm -rf "$WORK/src/hyprland-plugins-$(version hyprland-plugins)"
src="$(unpack hyprland-plugins "$(version hyprland-plugins)")"
patch -d "$src" -p1 --quiet < "$HERE/hyprbars-tiles.patch"
# shellcheck disable=SC2046
g++ -O2 -shared -fPIC -std=c++2b -Wno-c++11-narrowing --no-gnu-unique \
  $(pkg-config --cflags pixman-1 libdrm hyprland libinput libudev wayland-server xkbcommon cairo) \
  "$src/hyprbars/main.cpp" "$src/hyprbars/barDeco.cpp" "$src/hyprbars/BarPassElement.cpp" \
  -o "$WORK/hyprbars.so"
if nm -u "$WORK/hyprbars.so" | grep -q ' lua'; then
  echo "build: hyprbars needs Lua symbols, which Hyprland hides; refusing" >&2
  exit 1
fi
as_root install -Dm755 "$WORK/hyprbars.so" "$PREFIX/lib/hyprbars.so"

# --- Package ------------------------------------------------------------------
"$HERE/package.sh" "$OUT"
