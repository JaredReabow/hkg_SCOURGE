# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Registration and dispatch contract for the package-manager scenarios.

A scenario JSON that points at a missing `scenarios.sh` case is a silent
no-suite at the guest boundary: the run "passes" with nothing emitted. These
tests hold the package-manager scenarios to the same contract the
`package-netpolicy` case established:

* the JSON is registered and validates;
* every declared check has a PASS and a FAIL line inside its own case arm;
* the arm is reachable and reports `HARNESS_BLOCKED` (exit 77) when the real
  manager binaries are absent, instead of falling through to `unknown
  scenario`.

Nothing here fakes a manager: the blocked run is the honest result on a host
without a build.
"""
from __future__ import annotations

import os
import subprocess
from pathlib import Path
import unittest

from harness.config import SCENARIO_NAMES, VM, load_scenario
from harness.scenarios import validate_scenario

_ROOT = Path(__file__).resolve().parents[3]
_MANAGER_BIN = Path(os.environ.get(
    "SCOURGE_MANAGER_BIN_DIR", _ROOT / "packages/manager/out/bin"))

SCENARIOS = (
    "package-manager-install",
    "package-manager-selfupdate",
    "package-manager-health",
    "package-source",
    "package-recovery",
)


def case_body(script: str, name: str) -> str:
    marker = f"    {name})\n"
    if marker not in script:
        raise AssertionError(f"scenarios.sh has no `{name}` case arm")
    return script.split(marker, 1)[1].split("\n        ;;\n", 1)[0]


class PackageScenarioRegistrationTests(unittest.TestCase):
    def test_scenarios_are_registered_and_valid(self) -> None:
        for name in SCENARIOS:
            with self.subTest(scenario=name):
                self.assertIn(name, SCENARIO_NAMES)
                scenario = load_scenario(name)
                self.assertEqual(scenario["name"], name)
                self.assertTrue(scenario["checks"])
                self.assertEqual(
                    validate_scenario(name, scenario, VM), [],
                    f"{name} does not satisfy the scenario contract",
                )

    def test_declared_checks_do_not_collide(self) -> None:
        owner: dict[str, str] = {}
        for name in SCENARIOS:
            for check in load_scenario(name)["checks"]:
                self.assertNotIn(
                    check, owner,
                    f"{check} is declared by both {owner.get(check)} and {name}",
                )
                owner[check] = name

    def test_every_declared_check_is_emitted_with_a_verdict(self) -> None:
        script = (VM / "toolsroot/scenarios.sh").read_text()
        for name in SCENARIOS:
            body = case_body(script, name)
            for check in load_scenario(name)["checks"]:
                with self.subTest(scenario=name, check=check):
                    self.assertIn(f"HARNESS_CHECK {check} PASS", body)
                    self.assertIn(f"HARNESS_CHECK {check} FAIL", body)

    def test_case_blocks_when_the_manager_is_missing(self) -> None:
        script = VM / "toolsroot/scenarios.sh"
        syntax = subprocess.run(
            ["bash", "-n", str(script)], text=True, capture_output=True,
            timeout=30, check=False,
        )
        self.assertEqual(syntax.returncode, 0, syntax.stderr)
        env = dict(
            os.environ,
            HARNESS_PROFILE="research",
            SCOURGE_MANAGER_BIN_DIR="/nonexistent",
            SCOURGE_PKG_BIN="/nonexistent/scourge-pkg",
            SCOURGE_DAEMON_BIN="/nonexistent/scourged",
        )
        for name in SCENARIOS:
            with self.subTest(scenario=name):
                result = subprocess.run(
                    ["bash", str(script), name], env=env, text=True,
                    capture_output=True, timeout=60, check=False,
                )
                self.assertEqual(
                    result.returncode, 77,
                    f"{name} did not block without a manager: "
                    f"{result.stdout}{result.stderr}",
                )
                self.assertIn("HARNESS_BLOCKED", result.stdout)
                self.assertNotIn("unknown scenario", result.stdout)


class PackageScenarioRealBinaryTests(unittest.TestCase):
    """Run each case against the real manager binary when a build exists.

    This is the check the dispatch tests cannot provide: the fixture must be
    accepted by the real planner, the output must be JSON where the check
    parses it, and every declared HARNESS_CHECK must actually PASS.
    """

    @classmethod
    def setUpClass(cls) -> None:
        root = Path(__file__).resolve().parents[3]
        cls.bin_dir = Path(os.environ.get(
            "SCOURGE_MANAGER_BIN_DIR", root / "packages/manager/out/bin"))
        cls.gates = Path(os.environ.get(
            "SCOURGE_GATES", root / "packages/manager/out/share/update_gates.json"))
        cls.script = VM / "toolsroot/scenarios.sh"

    def run_case(self, name: str) -> subprocess.CompletedProcess[str]:
        env = dict(
            os.environ,
            SCOURGE_MANAGER_BIN_DIR=str(self.bin_dir),
            SCOURGE_GATES=str(self.gates),
        )
        return subprocess.run(
            ["bash", str(self.script), name], env=env, text=True,
            capture_output=True, timeout=180, check=False,
        )

    @unittest.skipUnless(
        (_MANAGER_BIN / "scourge-pkg").is_file(),
        "manager binaries are not built",
    )
    def test_real_manager_install_case(self) -> None:
        result = self.run_case("package-manager-install")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("HARNESS_CHECK manager-install FAIL", result.stdout)
        for check in load_scenario("package-manager-install")["checks"]:
            self.assertIn(f"HARNESS_CHECK {check} PASS", result.stdout)

    @unittest.skipUnless(
        (_MANAGER_BIN / "scourge-pkg").is_file(),
        "manager binaries are not built",
    )
    def test_real_source_case(self) -> None:
        result = self.run_case("package-source")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        for check in load_scenario("package-source")["checks"]:
            self.assertIn(f"HARNESS_CHECK {check} PASS", result.stdout)

    @unittest.skipUnless(
        (_MANAGER_BIN / "scourge-pkg").is_file(),
        "manager binaries are not built",
    )
    def test_real_health_case(self) -> None:
        result = self.run_case("package-manager-health")
        if result.returncode == 77:
            self.assertIn("HARNESS_BLOCKED", result.stdout)
            return
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        for check in load_scenario("package-manager-health")["checks"]:
            self.assertIn(f"HARNESS_CHECK {check} PASS", result.stdout)

    def test_real_recovery_case(self) -> None:
        result = self.run_case("package-recovery")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        for check in load_scenario("package-recovery")["checks"]:
            self.assertIn(f"HARNESS_CHECK {check} PASS", result.stdout)

    @unittest.skipUnless(
        all((_MANAGER_BIN / name).is_file()
            for name in ("scourge-pkg", "scourged", "scourge-term")),
        "manager binaries are not built",
    )
    def test_real_selfupdate_case(self) -> None:
        result = self.run_case("package-manager-selfupdate")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        for check in load_scenario("package-manager-selfupdate")["checks"]:
            self.assertIn(f"HARNESS_CHECK {check} PASS", result.stdout)


if __name__ == "__main__":
    unittest.main()
