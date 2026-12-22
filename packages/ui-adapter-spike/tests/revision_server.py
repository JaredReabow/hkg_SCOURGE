#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Test-only helper: bump a local registry file when the Qt test asks.

The QML test cannot write files. It performs one GET to /bump and the same
Registry object observes the revision change through its normal file poll.
`rewrite=1` also rewrites the package Tile.qml/Page.qml in place and raises the
manifest qml_generation, so the test proves that the generation fragment loads
new QML bytes. `rewrite=0` leaves the QML at the old generation on purpose; the
adapter must report activation pending rather than claiming a reload.
"""
import argparse
import json
import pathlib
import re
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

OEM_QML_ROOT = "/app/share/AppHomeScreen/qml_eco3.0/"
GENERATION_RE = re.compile(r"property int qmlGeneration: \d+")
BUILD_RE = re.compile(r'property string qmlBuild: "v\d+"')


class Handler(BaseHTTPRequestHandler):
    root = pathlib.Path(".")
    qml_root = pathlib.Path(".")
    counter = 0
    lock = threading.Lock()

    def log_message(self, fmt, *args):
        print(f"{self.address_string()} {fmt % args}", flush=True)

    def send_json(self, status, payload):
        body = (json.dumps(payload) + "\n").encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def local_qml(self, manifest_path):
        relative = manifest_path
        if relative.startswith(OEM_QML_ROOT):
            relative = relative[len(OEM_QML_ROOT):]
        return self.qml_root / relative

    def rewrite_qml(self, manifest_path, generation):
        path = self.local_qml(manifest_path)
        text = path.read_text()
        text = GENERATION_RE.sub(f"property int qmlGeneration: {generation}", text)
        text = BUILD_RE.sub(f'property string qmlBuild: "v{generation}"', text)
        path.write_text(text)

    def make_clone(self, index, generation, tile_template, page_template):
        package_id = f"adapter-demo-{index + 1}"
        tile_qml = OEM_QML_ROOT + f"component/scourge-packages/{package_id}/Tile.qml"
        page_qml = OEM_QML_ROOT + f"HomeScreen/scourge-packages/{package_id}/Page.qml"
        for manifest_path, template in ((tile_qml, tile_template),
                                        (page_qml, page_template)):
            target = self.local_qml(manifest_path)
            target.parent.mkdir(parents=True, exist_ok=True)
        return {
            "id": package_id,
            "display_name": "Adapter Demo" if index == 0
                            else f"Adapter Demo {index + 1}",
            "subtitle": "Generation reload",
            "glyph": "A",
            "order": 10 + index,
            "tile_qml": tile_qml,
            "page_qml": page_qml,
            "qml_generation": generation,
        }

    def write_clone_qml(self, manifest, tile_template, page_template, generation):
        for key, template in (("tile_qml", tile_template),
                              ("page_qml", page_template)):
            target = self.local_qml(manifest[key])
            target.parent.mkdir(parents=True, exist_ok=True)
            text = GENERATION_RE.sub(
                f"property int qmlGeneration: {generation}", template)
            text = BUILD_RE.sub(
                f'property string qmlBuild: "v{generation}"', text)
            target.write_text(text)

    def do_GET(self):
        parsed = urlparse(self.path)
        if parsed.path == "/health":
            self.send_json(200, {"ok": True})
            return
        if parsed.path != "/bump":
            self.send_json(404, {"error": "unknown endpoint"})
            return
        query = parse_qs(parsed.query)
        try:
            revision = int(query.get("revision", ["2"])[0])
            count = int(query.get("manifests", ["13"])[0])
            generation = int(query.get("generation", [str(revision)])[0])
            rewrite = int(query.get("rewrite", ["1"])[0])
        except ValueError:
            self.send_json(400, {"error": "revision/manifests/generation must be integers"})
            return
        if revision < 2 or not 1 <= count <= 64 or generation < 1:
            self.send_json(400, {"error": "revision >= 2, 1..64 manifests, generation >= 1"})
            return
        if rewrite not in (0, 1):
            self.send_json(400, {"error": "rewrite must be 0 or 1"})
            return
        try:
            with self.lock:
                registry_path = self.root / "registry.json"
                current = json.loads(registry_path.read_text())
                base = current["manifests"]
                new_layout = len(base) < count
                if not new_layout:
                    manifests = [dict(entry) for entry in base[:count]]
                else:
                    template = base[0]
                    tile_template = self.local_qml(template["tile_qml"]).read_text()
                    page_template = self.local_qml(template["page_qml"]).read_text()
                    manifests = [self.make_clone(index, generation, tile_template,
                                                 page_template)
                                 for index in range(count)]
                if rewrite:
                    if new_layout:
                        for manifest in manifests:
                            self.write_clone_qml(manifest, tile_template,
                                                 page_template, generation)
                    else:
                        for manifest in manifests:
                            self.rewrite_qml(manifest["tile_qml"], generation)
                            self.rewrite_qml(manifest["page_qml"], generation)
                for manifest in manifests:
                    manifest["qml_generation"] = generation
                updated = {"schema": 1, "revision": revision, "manifests": manifests}
                registry_path.write_text(json.dumps(updated, indent=2) + "\n")
            self.send_json(200, {"ok": True, "revision": revision,
                                 "manifests": count, "generation": generation,
                                 "rewritten": bool(rewrite)})
        except Exception as exc:  # noqa: BLE001 - test helper reports the cause
            self.send_json(500, {"error": str(exc)})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", required=True, type=pathlib.Path)
    parser.add_argument("--qml-root", required=True, type=pathlib.Path)
    parser.add_argument("--port-file", required=True, type=pathlib.Path)
    parser.add_argument("--port", type=int, default=0)
    args = parser.parse_args()

    Handler.root = args.root.resolve()
    Handler.qml_root = args.qml_root.resolve()
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    args.port_file.write_text(str(server.server_address[1]))
    try:
        server.serve_forever()
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
