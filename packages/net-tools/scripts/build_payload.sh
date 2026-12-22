#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Stage a self-contained live-install payload: binaries, wrappers, NOTICE,
# VERSION and a sha256 gate. The installer never needs the repo.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
OUT=${1:-"$HERE/out/payload"}
BIN=${NET_TOOLS_BIN:-"$HERE/bin"}

for name in sftp sftp-server ssh wget; do
    [ -f "$BIN/$name" ] || {
        echo "missing built binary $BIN/$name" >&2
        echo "run: sh packages/net-tools/scripts/build_tools.sh" >&2
        exit 1
    }
done
[ -f "$HERE/bin.sha256" ] || {
    echo "missing bin.sha256; the binary pin is mandatory" >&2
    exit 1
}
( cd "$BIN" && sha256sum -c "$HERE/bin.sha256" ) || {
    echo "built binaries do not match bin.sha256" >&2
    echo "rebuild deliberately and update the pin" >&2
    exit 1
}

rm -rf "$OUT"
mkdir -p "$OUT/bin" "$OUT/wrappers"
for name in sftp sftp-server ssh wget; do
    cp "$BIN/$name" "$OUT/bin/$name"
    chmod 0755 "$OUT/bin/$name"
    file "$OUT/bin/$name" | grep -q "statically linked" || {
        echo "$name is not statically linked" >&2; exit 1; }
    file "$OUT/bin/$name" | grep -q "dynamically linked" && {
        echo "$name is dynamic" >&2; exit 1; }
done
for file in "$HERE"/wrappers/bin-*.sh "$HERE"/wrappers/libexec-sftp-server.sh; do
    cp "$file" "$OUT/wrappers/$(basename "$file")"
    chmod 0755 "$OUT/wrappers/$(basename "$file")"
done
cp "$HERE/wrappers/wgetrc" "$OUT/wgetrc"
cp "$HERE/NOTICE" "$OUT/NOTICE"
printf 'version=0.1.0\n' > "$OUT/VERSION"
cp "$HERE/scripts/install_live.sh" "$OUT/install.sh"
cp "$HERE/scripts/uninstall_live.sh" "$OUT/uninstall.sh"
chmod 0755 "$OUT/install.sh" "$OUT/uninstall.sh"

for script in "$OUT/install.sh" "$OUT/uninstall.sh" "$OUT"/wrappers/*.sh; do
    sh -n "$script"
done

(
    cd "$OUT"
    find bin wrappers -type f -print0 | sort -z | xargs -0 sha256sum > sha256sums
    sha256sum wgetrc NOTICE VERSION uninstall.sh >> sha256sums
    sha256sum -c sha256sums >/dev/null
)

ARCHIVE="$(dirname "$OUT")/net-tools-live.tar.gz"
tar -C "$OUT" -czf "$ARCHIVE" .
echo "payload ready: $OUT"
echo "archive:      $ARCHIVE"
( cd "$OUT" && sha256sum bin/* wrappers/* wgetrc NOTICE )
