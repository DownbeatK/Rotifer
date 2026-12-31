#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build a Debian package: packaging/build-deb.sh [output folder]
#
# Needs the build tools from README.md, plus dpkg-dev and python3. Build on the
# oldest system you want to support: a package built on Ubuntu 24.04 also
# installs on Debian 13, but not the other way round.
set -eu
umask 022

cd "$(dirname "$0")/.."
root=$PWD
mkdir -p "${1:-target/debian}"
out=$(cd "${1:-target/debian}" && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)-1
arch=$(dpkg --print-architecture)
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct 2>/dev/null || date +%s)
export SOURCE_DATE_EPOCH

cargo build --release --locked

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkg=$work/rotifer
doc=$pkg/usr/share/doc/rotifer
mkdir -p "$pkg/DEBIAN" "$work/debian" "$doc"

install -D -m 755 "${CARGO_TARGET_DIR:-target}/release/rotifer" "$pkg/usr/bin/rotifer"
strip --strip-unneeded "$pkg/usr/bin/rotifer"
install -D -m 644 packaging/io.github.DownbeatK.Rotifer.desktop \
    "$pkg/usr/share/applications/io.github.DownbeatK.Rotifer.desktop"
python3 packaging/licenses.py | gzip -9n > "$doc/third-party-licenses.txt.gz"
cat > "$doc/copyright" <<EOF
Rotifer - https://github.com/DownbeatK/Rotifer
Copyright the Rotifer contributors

This program is free software: you can redistribute it and/or modify it under
the terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. It comes with NO WARRANTY.

On Debian systems the full text is in /usr/share/common-licenses/GPL-3.
The licences of the Rust libraries built into the program are in
third-party-licenses.txt.gz in this folder.
EOF

# Work out the shared libraries, and the versions of them, that we need.
printf 'Source: rotifer\n\nPackage: rotifer\nArchitecture: any\n' > "$work/debian/control"
libs=$(cd "$work" && dpkg-shlibdeps -O rotifer/usr/bin/rotifer | sed -n 's/^shlibs:Depends=//p')
[ -n "$libs" ] || { echo "Could not work out the dependencies" >&2; exit 1; }

cat > "$pkg/DEBIAN/control" <<EOF
Package: rotifer
Version: $version
Architecture: $arch
Maintainer: Rotifer contributors <noreply@github.com>
Installed-Size: $(du -ks "$pkg/usr" | cut -f1)
Depends: $libs, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good
Recommends: adwaita-icon-theme
Section: graphics
Priority: optional
Homepage: https://github.com/DownbeatK/Rotifer
Description: view, record and measure with a USB microscope camera
 Rotifer shows live video from USB microscope cameras, saves photos and video,
 and measures lengths, angles and areas after calibration with a ruler slide.
 .
 It was written for the Celestron 5MP Digital Microscope Imager (44422) and
 works with standard USB (UVC) cameras. It is not affiliated with Celestron.
EOF

dpkg-deb --root-owner-group --build "$pkg" "$out/rotifer_${version}_${arch}.deb"
