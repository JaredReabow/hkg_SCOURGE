# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Registration and dispatch contract for the clean-image scenarios.

The three clean-image scenarios can only make a claim inside the guest the
release image boots. A scenario JSON that points at a missing `scenarios.sh`
arm, or an arm that prints a check on a host that never booted the image,
would be a false PASS at the guest boundary. These tests hold the arms to
the same contract the package-manager scenarios established:

* the JSON is registered and validates;
* every declared check has a PASS and a FAIL line inside its own case arm;
* the arm reports `HARNESS_BLOCKED` (77) when the release `usb.img` is not
  supplied, and also when it is supplied but the harness did not boot it
  (this harness cannot boot a release `usb.img` today);
* no run on this host ever emits a `HARNESS_CHECK ... PASS` line.

Nothing here fakes an image or a manager: the blocked run is the honest
result on a host without the release artefact.
"""
from __future__ import annotations

import os
import subprocess
import tempfile
from pathlib import Path
import unittest

from harness.config import SCENARIO_NAMES, VM, load_scenario
from harness.scenarios import validate_scenario

SCENARIOS = (
    "clean-image-boot",
    "clean-image-lifecycle",
    "clean-image-recovery",
)


def case_body(script: str, name: str) -> str:
    marker = f"    {name})\n"
    if marker not in script:
        raise AssertionError(f"scenarios.sh has no `{name}` case arm")
    return script.split(marker, 1)[1].split("\n        ;;\n", 1)[0]


class CleanImageScenarioRegistrationTests(unittest.TestCase):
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

    def test_case_blocks_without_the_release_image(self) -> None:
        script = VM / "toolsroot/scenarios.sh"
        syntax = subprocess.run(
            ["bash", "-n", str(script)], text=True, capture_output=True,
            timeout=30, check=False,
        )
        self.assertEqual(syntax.returncode, 0, syntax.stderr)
        env = dict(os.environ, HARNESS_PROFILE="research")
        env.pop("SCOURGE_CLEAN_IMAGE", None)
        env.pop("SCOURGE_CLEAN_TOOLS_IMAGE", None)
        for name in SCENARIOS:
            with self.subTest(scenario=name):
                result = subprocess.run(
                    ["bash", str(script), name], env=env, text=True,
                    capture_output=True, timeout=60, check=False,
                )
                self.assertEqual(
                    result.returncode, 77,
                    f"{name} did not block without the release image: "
                    f"{result.stdout}{result.stderr}",
                )
                self.assertIn("HARNESS_BLOCKED", result.stdout)
                self.assertIn("release usb.img", result.stdout)
                self.assertNotIn("unknown scenario", result.stdout)
                self.assertNotIn("HARNESS_CHECK", result.stdout)

    def test_declared_but_unbooted_image_still_blocks(self) -> None:
        script = VM / "toolsroot/scenarios.sh"
        with tempfile.TemporaryDirectory(prefix="vm-clean-image-") as tmp:
            usb = Path(tmp) / "usb.img"
            tools = Path(tmp) / "tools.img"
            usb.write_bytes(b"not a booted image\n")
            tools.write_bytes(b"not a booted tools image\n")
            env = dict(
                os.environ,
                HARNESS_PROFILE="research",
                SCOURGE_CLEAN_IMAGE=str(usb),
                SCOURGE_CLEAN_TOOLS_IMAGE=str(tools),
            )
            for name in SCENARIOS:
                with self.subTest(scenario=name):
                    result = subprocess.run(
                        ["bash", str(script), name], env=env, text=True,
                        capture_output=True, timeout=60, check=False,
                    )
                    self.assertEqual(
                        result.returncode, 77,
                        f"{name} did not block outside the clean-image guest: "
                        f"{result.stdout}{result.stderr}",
                    )
                    self.assertIn("HARNESS_BLOCKED", result.stdout)
                    self.assertNotIn("unknown scenario", result.stdout)
                    # A declared path is not a booted image: no check may pass.
                    self.assertNotIn("HARNESS_CHECK", result.stdout)


if __name__ == "__main__":
    unittest.main()
