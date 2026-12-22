# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""docs/28 loopback-only daemon policy: offline/VM evidence, not car.

Two layers are exercised here:

* the policy itself (parsing listener tables, the allowlist, the rendered
  `nft` ruleset) — no OEM material, no network changes;
* the real manager binary (plan rejection, the rendered ruleset, the daemon's
  own bind refusal). Cases that need a binary this build does not have report
  an explicit skip, never a pass.
"""
from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from harness.config import VM, load_scenario
from harness.netpolicy import (
    LOOPBACK_ONLY_PORTS,
    MEDIA_GRANTS,
    PLATFORM_EXCEPTIONS,
    Finding,
    Listener,
    interface_for,
    is_loopback,
    is_wildcard,
    nft_syntax_check,
    parse_ss,
    unexpected,
)
from harness.package_manager import (
    BundleBuilder,
    Fixture,
    ManagerUnavailable,
    ManagerServer,
    require_manager_binary,
)
from harness.scenarios import validate_scenario

TMP_ROOT = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None

SS_V4 = """Netid State  Recv-Q Send-Q Local Address:Port Peer Address:Port
udp   UNCONN 0      0          0.0.0.0:5353       0.0.0.0:*
tcp   LISTEN 0      128        127.0.0.1:8094     0.0.0.0:*
tcp   LISTEN 0      128        0.0.0.0:7100       0.0.0.0:*
tcp   LISTEN 0      128        0.0.0.0:22         0.0.0.0:*
tcp   LISTEN 0      128        0.0.0.0:9001       0.0.0.0:*
"""

SS_V6 = """Netid State  Recv-Q Send-Q Local Address:Port Peer Address:Port
tcp   LISTEN 0      128        [::1]:8096         [::]:*
tcp   LISTEN 0      128        [::]:9002          [::]:*
tcp   LISTEN 0      128        [fe80::1]:9100     [::]:*
"""

# Documentary addresses: a real non-loopback IPv4 without implying a LAN.
INTERFACES = {
    "lo": ["127.0.0.1"],
    "wlan0": ["198.51.100.20"],
    "eth0": ["198.51.100.30"],
}
AIRPLAY_EXE = "/app/share/scourge/packages/airplay/bin/airplay-receiver"
OVERRIDE_EXE = "/app/share/scourge/packages/airplay-owner-override/bin/airplay-receiver"


class ScenarioContractTests(unittest.TestCase):
    def test_package_netpolicy_scenario_is_registered_and_valid(self) -> None:
        scenario = load_scenario("package-netpolicy")
        self.assertEqual(scenario["name"], "package-netpolicy")
        problems = validate_scenario("package-netpolicy", scenario, VM)
        self.assertEqual(problems, [])
        checks = set(scenario["checks"])
        for required in ("netpolicy-plan", "netpolicy-allowlist",
                         "netpolicy-ruleset", "netpolicy-listener-audit",
                         "netpolicy-ipv4-ipv6", "netpolicy-manager-loopback"):
            self.assertIn(required, checks)
        # Status honesty: an offline/VM scenario must not claim car validation.
        self.assertIn("not car", scenario["description"])

    def test_scenario_file_is_tracked_without_oem_paths(self) -> None:
        text = (VM / "scenarios" / "package-netpolicy.json").read_text()
        self.assertNotIn("/home/", text)
        self.assertNotIn("input/", text)


class ListenerParsingTests(unittest.TestCase):
    def test_loopback_and_wildcard_classification(self) -> None:
        self.assertTrue(is_loopback("127.0.0.1"))
        self.assertTrue(is_loopback("127.10.0.9"))
        self.assertTrue(is_loopback("::1"))
        self.assertTrue(is_loopback("[::1]"))
        self.assertFalse(is_loopback("0.0.0.0"))
        self.assertFalse(is_loopback("::"))
        self.assertFalse(is_loopback("[::]"))
        self.assertFalse(is_loopback("198.51.100.9"))
        self.assertTrue(is_wildcard("0.0.0.0"))
        self.assertTrue(is_wildcard("[::]"))
        self.assertFalse(is_wildcard("127.0.0.1"))

    def test_ipv4_table_keeps_loopback_and_flags_the_rest(self) -> None:
        listeners = parse_ss(SS_V4)
        self.assertEqual(len(listeners), 5, listeners)
        self.assertTrue(listeners[1].loopback)
        findings = unexpected(listeners, INTERFACES)
        # A 0.0.0.0 media bind reaches every interface: a finding, not a grant.
        self.assertEqual({(f.listener.protocol, f.listener.port) for f in findings},
                         {("tcp", 7100), ("tcp", 9001)},
                         [f.describe() for f in findings])

    def test_ipv6_table_flags_wildcard_and_link_local(self) -> None:
        listeners = parse_ss(SS_V6)
        self.assertEqual(len(listeners), 3, listeners)
        self.assertTrue(listeners[0].loopback)
        findings = unexpected(listeners, INTERFACES)
        self.assertEqual({(f.listener.protocol, f.listener.port) for f in findings},
                         {("tcp", 9002), ("tcp", 9100)},
                         [f.describe() for f in findings])

    def test_platform_exceptions_are_allowed(self) -> None:
        exceptions = [Listener("tcp", "0.0.0.0", 22),
                      Listener("udp", "0.0.0.0", 5353),
                      Listener("tcp", "0.0.0.0", 7000)]
        self.assertEqual(unexpected(exceptions, INTERFACES), [])
        self.assertIn(("udp", 5353), PLATFORM_EXCEPTIONS)

    def test_media_grant_needs_interface_address_and_owner(self) -> None:
        """The three-part rule: interface, its own address, a granted exe."""
        wlan = Listener("tcp", "198.51.100.20", 7100, executable=AIRPLAY_EXE)
        override = Listener("tcp", "198.51.100.20", 7100, executable=OVERRIDE_EXE)
        self.assertEqual(unexpected([wlan], INTERFACES), [])
        self.assertEqual(unexpected([override], INTERFACES), [])

    def test_media_listener_rejections(self) -> None:
        """Bad cases the port-only harness used to accept."""
        cases = {
            "wildcard": Listener("tcp", "0.0.0.0", 7100, executable=AIRPLAY_EXE),
            "wildcard-v6": Listener("tcp", "::", 7100, executable=AIRPLAY_EXE),
            "other-interface": Listener("tcp", "198.51.100.30", 7100,
                                        executable=AIRPLAY_EXE),
            "unknown-address": Listener("tcp", "203.0.113.9", 7100,
                                        executable=AIRPLAY_EXE),
            "wrong-executable": Listener("tcp", "198.51.100.20", 7100,
                                         executable="/tmp/impostor"),
            "no-owner": Listener("tcp", "198.51.100.20", 7100),
            "no-map": Listener("tcp", "198.51.100.20", 7100, executable=AIRPLAY_EXE),
        }
        interfaces_for = {
            "wildcard": INTERFACES,
            "wildcard-v6": INTERFACES,
            "other-interface": INTERFACES,
            "unknown-address": INTERFACES,
            "wrong-executable": INTERFACES,
            "no-owner": INTERFACES,
            "no-map": None,
        }
        for name, listener in cases.items():
            findings = unexpected([listener], interfaces_for[name])
            self.assertEqual(len(findings), 1, f"{name}: {findings}")
            self.assertIsInstance(findings[0], Finding)
            self.assertIn("7100", findings[0].describe())
        self.assertEqual(interface_for(INTERFACES, "198.51.100.30"), "eth0")
        self.assertIsNone(interface_for(INTERFACES, "203.0.113.9"))
        self.assertIn(("tcp", 7100), MEDIA_GRANTS)

    def test_a_loopback_only_port_on_lan_is_always_a_finding(self) -> None:
        for port in sorted(port for _, port in LOOPBACK_ONLY_PORTS):
            for address in ("0.0.0.0", "::", "198.51.100.30"):
                leak = Listener("tcp", address, port)
                findings = unexpected([leak], INTERFACES)
                self.assertEqual(len(findings), 1, f"{address}:{port} {findings}")
                self.assertEqual(findings[0].listener, leak)

    def test_udp_and_tcp_are_distinguished(self) -> None:
        udp = parse_ss("Netid State Recv-Q Send-Q Local Address:Port Peer Address:Port\n"
                       "udp UNCONN 0 0 127.0.0.1:8094 0.0.0.0:*\n")
        self.assertEqual(udp, [Listener("udp", "127.0.0.1", 8094)])
        # A TCP grant does not authorize the same port number over UDP.
        findings = unexpected([Listener("udp", "0.0.0.0", 7100)], INTERFACES)
        self.assertEqual(len(findings), 1, findings)
        self.assertEqual(findings[0].listener.protocol, "udp")


class ManagerBinaryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        try:
            require_manager_binary()
            require_manager_binary("scourged")
        except ManagerUnavailable as error:
            raise unittest.SkipTest(str(error)) from error

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="vm-netpolicy-", dir=TMP_ROOT)
        self.root = Path(self._tmp.name)
        self.fixture = Fixture(self.root / "fixture")

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def bundle(self, package_id: str, listen: list[dict],
               *, unit: str | None = None,
               executable: str | None = None) -> Path:
        """A synthetic package whose service unit and listeners it declares."""
        unit = unit or f"{package_id}.service"
        builder = BundleBuilder(self.root / f"bundle-{package_id}", package_id)
        builder.add_file("payload.bin", f"/app/share/scourge/packages/{package_id}/f",
                         b"netpolicy")
        builder.add_file("unit.service", f"/etc/systemd/system/{unit}",
                         b"[Unit]\nDescription=fixture\n")
        if executable:
            builder.add_file("receiver", executable, b"#!fixture\n")
        builder.add_service(unit, enable=False, listen=listen)
        return builder.build()

    def test_loopback_declaration_plans(self) -> None:
        bundle = self.bundle("demo-loop", [
            {"protocol": "tcp", "address": "127.0.0.1", "port": 9010, "scope": "loopback"},
            {"protocol": "udp", "address": "::1", "port": 9011, "scope": "loopback"},
        ])
        plan = self.fixture.plan(bundle, allow_unsigned=True)
        self.assertEqual(plan["id"], "demo-loop")

    def test_lan_declaration_for_a_non_allowlisted_package_fails_the_plan(self) -> None:
        bundle = self.bundle("demo-lan", [
            {"protocol": "tcp", "address": "0.0.0.0", "port": 9012, "scope": "lan",
             "interface": "wlan0"},
        ])
        result = self.fixture.run("plan", str(bundle), "--json", "--allow-unsigned",
                                  "--gates", str(self.fixture.gates))
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("demo-lan.service", result.stderr)
        self.assertIn("0.0.0.0:9012", result.stderr)

    def test_wildcard_declared_as_loopback_is_rejected_at_parse(self) -> None:
        bundle = self.bundle("demo-wildcard", [
            {"protocol": "tcp", "address": "0.0.0.0", "port": 9013},
        ])
        result = self.fixture.run("plan", str(bundle), "--json", "--allow-unsigned",
                                  "--gates", str(self.fixture.gates))
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("0.0.0.0", result.stderr)

    def test_airplay_media_grant_is_allowed_and_control_stays_loopback(self) -> None:
        bundle = self.bundle("airplay", [
            {"protocol": "tcp", "address": "127.0.0.1", "port": 8096, "scope": "loopback"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7100, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7101, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7102, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7100, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7101, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7102, "scope": "lan",
             "interface": "wlan0"},
        ], unit="airplay-receiver.service",
            executable="/app/share/scourge/packages/airplay/bin/airplay-receiver")
        plan = self.fixture.plan(bundle, allow_unsigned=True)
        self.assertEqual(plan["id"], "airplay")

    def test_airplay_cannot_widen_the_grant_to_its_control_port(self) -> None:
        bundle = self.bundle("airplay", [
            {"protocol": "tcp", "address": "0.0.0.0", "port": 8096, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7100, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7101, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7102, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7100, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7101, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7102, "scope": "lan",
             "interface": "wlan0"},
        ], unit="airplay-receiver.service")
        result = self.fixture.run("plan", str(bundle), "--json", "--allow-unsigned",
                                  "--gates", str(self.fixture.gates))
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("0.0.0.0:8096", result.stderr)

    def test_rendered_ruleset_matches_the_inventory(self) -> None:
        result = self.fixture.run("netpolicy", "--render")
        self.assertEqual(result.returncode, 0, result.stderr)
        ruleset = result.stdout
        self.assertIn("table inet scourge_net", ruleset)
        self.assertIn('iifname "lo" accept', ruleset)
        self.assertIn('iifname "wlan0" tcp dport 7100 accept', ruleset)
        # The media grant is confined to wlan0: the same port is dropped when
        # it arrives on any other interface, even with a 0.0.0.0 bind.
        self.assertIn('iifname != "wlan0" tcp dport 7100 drop', ruleset)
        self.assertIn('iifname != "lo" tcp dport', ruleset)
        for port in (8091, 8092, 8094, 8095, 8096, 8097, 8098, 8099):
            self.assertIn(str(port), ruleset)
        check = nft_syntax_check(ruleset)
        if check is None:
            self.skipTest("nft/unshare unavailable; ruleset not syntax-checked")
        ok, detail = check
        self.assertTrue(ok, detail)

    def test_airplay_grant_needs_the_granted_executable(self) -> None:
        bundle = self.bundle("airplay", [
            {"protocol": "tcp", "address": "127.0.0.1", "port": 8096, "scope": "loopback"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7100, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7101, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "tcp", "address": "0.0.0.0", "port": 7102, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7100, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7101, "scope": "lan",
             "interface": "wlan0"},
            {"protocol": "udp", "address": "0.0.0.0", "port": 7102, "scope": "lan",
             "interface": "wlan0"},
        ], unit="airplay-receiver.service",
            executable="/app/share/scourge/packages/airplay/bin/other-receiver")
        result = self.fixture.run("plan", str(bundle), "--json", "--allow-unsigned",
                                  "--gates", str(self.fixture.gates))
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("does not install the granted executable", result.stderr)
        self.assertIn(
            "/app/share/scourge/packages/airplay/bin/airplay-receiver", result.stderr)

    def test_apply_fails_closed_without_a_working_nft(self) -> None:
        env = self.fixture.env(SCOURGE_NFT="/bin/false")
        result = self.fixture.run("netpolicy", "--apply", "--json", env=env)
        self.assertEqual(result.returncode, 3, result.stderr)
        report = json.loads(result.stdout)
        self.assertFalse(report["ruleset_applied"])
        self.assertFalse(report["ok"])

    def test_audit_only_run_reports_partial_or_a_finding(self) -> None:
        env = self.fixture.env(SCOURGE_NFT="/bin/false")
        result = self.fixture.run("netpolicy", "--json", env=env)
        self.assertIn(result.returncode, (2, 3), result.stderr)
        report = json.loads(result.stdout)
        self.assertFalse(report["ok"], "audit-only must never report ok")
        if result.returncode == 2:
            self.assertTrue(report["audit_clean"])

    def test_inventory_endpoint_mirrors_the_harness_allowlist(self) -> None:
        with ManagerServer(self.fixture) as server:
            status, payload = server.request("GET", "/netpolicy")
        self.assertEqual(status, 200)
        self.assertEqual(payload["table"], "scourge_net")
        lan = {(entry["protocol"], entry["port"])
               for entry in payload["inventory"] if entry["scope"] == "lan"}
        loopback = {(entry["protocol"], entry["port"])
                    for entry in payload["inventory"] if entry["scope"] == "loopback"}
        self.assertTrue(lan.issubset(set(MEDIA_GRANTS)), lan)
        for entry in payload["inventory"]:
            self.assertTrue(entry["interface"], entry)
            self.assertTrue(entry["executable"], entry)
            if entry["scope"] == "lan":
                self.assertEqual(entry["address"], "0.0.0.0")
                self.assertEqual(entry["interface"], "wlan0")
                self.assertIn(entry["executable"],
                              MEDIA_GRANTS[(entry["protocol"], entry["port"])]["executables"])
            else:
                self.assertEqual(entry["interface"], "lo")
                self.assertEqual(entry["address"], "127.0.0.1")
        self.assertEqual(loopback, set(LOOPBACK_ONLY_PORTS))
        exceptions = {(entry["protocol"], entry["port"])
                      for entry in payload["platform_exceptions"]}
        self.assertEqual(exceptions, set(PLATFORM_EXCEPTIONS))

    def test_manager_default_bind_is_loopback_and_refuses_wildcard(self) -> None:
        if shutil.which("ss") is None:
            self.skipTest("ss is unavailable; listener table cannot be inspected")
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        env = self.fixture.env()
        process = subprocess.Popen(
            [str(self.fixture.daemon_bin), "serve", "--bind", f"127.0.0.1:{port}"],
            env=env, text=True, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 10
            listeners: list[Listener] = []
            while time.monotonic() < deadline:
                listeners = [l for l in parse_ss(
                    subprocess.run(["ss", "-lntup"], capture_output=True,
                                   text=True, timeout=15, check=False).stdout)
                    if l.port == port]
                if listeners:
                    break
                time.sleep(0.05)
            self.assertTrue(listeners, "scourged never listened")
            for listener in listeners:
                self.assertTrue(listener.loopback, listener.describe())
                self.assertFalse(is_wildcard(listener.address), listener.describe())
            self.assertEqual(unexpected(listeners), [])
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:  # pragma: no cover
                process.kill()
                process.wait(timeout=5)

        refused = subprocess.run(
            [str(self.fixture.daemon_bin), "serve", "--bind", f"0.0.0.0:{port}"],
            env=env, text=True, capture_output=True, timeout=20, check=False,
        )
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn("loopback", refused.stderr)
        self.assertIn(f"0.0.0.0:{port}", refused.stderr)


class ScenarioDispatchTests(unittest.TestCase):
    """docs/28 runs as the `package-netpolicy` guest scenario. A JSON
    registration that points at a missing case is a silent no-suite, so prove
    the case exists and is reachable."""

    def _body(self) -> str:
        script = (VM / "toolsroot/scenarios.sh").read_text()
        self.assertIn("    package-netpolicy)\n", script)
        return script.split("    package-netpolicy)\n", 1)[1].split("\n        ;;\n", 1)[0]

    def test_case_emits_every_declared_check(self) -> None:
        scenario = load_scenario("package-netpolicy")
        body = self._body()
        for check in scenario["checks"]:
            self.assertIn(f"HARNESS_CHECK {check} PASS", body)
            self.assertIn(f"HARNESS_CHECK {check} FAIL", body)
        self.assertIn("HARNESS_BLOCKED", body)

    def test_case_is_reachable_and_blocks_without_the_manager(self) -> None:
        script = VM / "toolsroot/scenarios.sh"
        syntax = subprocess.run(["bash", "-n", str(script)], text=True,
                                capture_output=True, timeout=30, check=False)
        self.assertEqual(syntax.returncode, 0, syntax.stderr)
        env = dict(os.environ, HARNESS_PROFILE="research",
                   SCOURGE_PKG_BIN="/nonexistent/scourge-pkg")
        result = subprocess.run(["bash", str(script), "package-netpolicy"], env=env,
                                text=True, capture_output=True, timeout=60, check=False)
        self.assertEqual(result.returncode, 77, result.stdout + result.stderr)
        self.assertIn("HARNESS_BLOCKED", result.stdout)
        self.assertIn("netpolicy", result.stdout)
        self.assertNotIn("unknown scenario", result.stdout)


if __name__ == "__main__":
    unittest.main()
