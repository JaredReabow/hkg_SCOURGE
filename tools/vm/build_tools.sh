#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

# Build a new tools image without overwriting the existing tools.img.
#
# The guest helpers are compiled first (static libdbus development files under
# DBUS_DEV_ROOT are required). The image itself — manifest, ext4 assembly with
# `mke2fs -d` under fakeroot, and the harness self-check — comes from
# scripts/build_tools_image.sh, so this builder and the release scripts share
# one producer and no sudo/loop device is used.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
cd "$HERE"
OUT=${1:?usage: sh build_tools.sh NEW-tools.img}
# Reserve first: a symlink/existing output is rejected before anything is
# compiled, and the producer then fills the reserved file.
python3 -m harness.images reserve "$OUT"
sh build_research_tools.sh
sh "$HERE/../../scripts/build_tools_image.sh" "$OUT" --root toolsroot --reserved
for helper in applauncher-stub appmanager-stub automount-stub credman-stub entropy-seed; do
    built=$(sha256sum "build/helpers/$helper" | cut -d' ' -f1)
    embedded=$(debugfs -R "cat /$helper" "$OUT" 2>/dev/null | sha256sum | cut -d' ' -f1)
    [ "$built" = "$embedded" ] || {
        echo "ERROR: image helper /$helper does not match build/helpers/$helper" >&2
        exit 1
    }
    echo "helper verified: $helper $built"
done
sha256sum "$OUT"
