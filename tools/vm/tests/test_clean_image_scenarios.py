# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Registration and dispatch contract for the clean-image scenarios.

The three clean-image scenarios can only make a claim inside the guest the
release image boots. Two paths reach that guest boundary honestly:

* the in-guest vendor command channel: for `vendor_command: true` scenarios
  the launcher appends `scourge.scenario=<name>` to the vendor kernel cmdline
  and the fidelity image's oneshot unit runs exactly
  `/media/tools/scenarios.sh <name>` from the read-only tools device, so the
  `HARNESS_CHECK <name> PASS` lines appear on the serial console and
  `evaluate_boot_only` judges each declared check from its own marker
  (a missing line is FAIL, never PASS);
* a host-side run, which must stay BLOCKED (77): the gate still requires the
  release `usb.img`/`tools.img` paths and the image-baked release root, so
  no run on a host that never booted the image ever emits a PASS line.

These tests hold the arms and the wiring to that contract: the JSON is
registered and validates, every declared check has a PASS and a FAIL line
inside its own case arm and a `boot_markers` entry, the unit/wrapper and the
cmdline wiring exist, a simulated serial log with all markers evaluates PASS
while one missing marker FAILs, and a host run still blocks 77.

Nothing here fakes an image or a manager: the blocked run is the honest
result on a host without the release artefact.
"""
from __future__ import annotations

import os
import subprocess
import tempfile
from pathlib import Path
import unittest

import launch
from harness.config import SCENARIO_NAMES, VM, load_scenario
from harness.results import evaluate_boot_only
from harness.scenarios import validate_scenario

SCENARIOS = (
    "clean-image-boot",
    "clean-image-lifecycle",
    "clean-image-recovery",
    "clean-image-selfupdate",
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
            if 'exec /bin/bash "$0" package-manager-selfupdate' in body:
                # An alias arm re-runs the selfupdate case, which owns the
                # PASS/FAIL lines; assert the target exists in the script.
                self.assertIn("    package-manager-selfupdate)\n", script)
                continue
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


class VendorCommandChannelTests(unittest.TestCase):
    """The vendor-mode command channel that carries the checks to serial."""

    def test_scenarios_declare_the_vendor_command_channel(self) -> None:
        for name in SCENARIOS:
            with self.subTest(scenario=name):
                scenario = load_scenario(name)
                self.assertEqual(scenario["requires_mode"], "vendor")
                self.assertEqual(scenario["init_override"], "/init-esinit-spi.sh")
                self.assertIs(scenario["vendor_command"], True)
                markers = scenario["boot_markers"]
                self.assertEqual(sorted(markers.values()),
                                 sorted(scenario["checks"]))
                for check in scenario["checks"]:
                    self.assertEqual(
                        markers[f"HARNESS_CHECK {check} PASS"], check,
                        f"{name}: boot_markers must map the {check} serial "
                        f"line to the {check} check")

    def test_fidelity_unit_and_wrapper_exist_and_are_wired(self) -> None:
        unit = (VM / "fidelity/clean-image-check.service").read_text()
        self.assertIn("ExecStart=/bin/sh /init-clean-image-check.sh", unit)
        self.assertIn("After=multi-user.target", unit)
        self.assertIn("Type=oneshot", unit)
        self.assertIn("console", unit)
        wrapper = VM / "fidelity/init-clean-image-check.sh"
        text = wrapper.read_text()
        self.assertIn("/media/tools/scenarios.sh", text)
        self.assertIn("scourge.scenario=", text)
        self.assertIn("scourge.tools_id=", text)
        self.assertIn("build_id", text)
        self.assertIn("$tools_id", text)
        self.assertIn("CLEAN_IMAGE_DONE rc=", text)
        self.assertIn("mount -o ro", text)
        syntax = subprocess.run(["bash", "-n", str(wrapper)], text=True,
                                capture_output=True, timeout=30, check=False)
        self.assertEqual(syntax.returncode, 0, syntax.stderr)
        # The builder injects both files and enables the unit.
        inject = (VM / "build_partitioned_image.py").read_text()
        self.assertIn("/init-clean-image-check.sh", inject)
        self.assertIn("scourge-clean-image-check.service", inject)
        self.assertIn("multi-user.target.wants", inject)

    def test_launcher_appends_the_scenario_to_the_vendor_cmdline(self) -> None:
        tools_id = "a" * 64
        cmdline = launch._vendor_cmdline(True, "/init-esinit-spi.sh",
                                         "/dev/mmcblk0p5", "clean-image-boot",
                                         tools_id)
        self.assertIn("init=/init-esinit-spi.sh", cmdline)
        self.assertIn("scourge.scenario=clean-image-boot", cmdline)
        self.assertIn(f"scourge.tools_id={tools_id}", cmdline)
        plain = launch._vendor_cmdline(True)
        self.assertNotIn("scourge.scenario=", plain)
        with self.assertRaises(ValueError):
            launch._vendor_cmdline(True, vendor_scenario="bad name; rm -rf /",
                                   vendor_tools_id=tools_id)
        with self.assertRaises(ValueError):
            launch._vendor_cmdline(True, vendor_scenario="clean-image-boot")
        with self.assertRaises(ValueError):
            launch._vendor_cmdline(True, vendor_scenario="clean-image-boot",
                                   vendor_tools_id="not-a-build-id")
        with tempfile.TemporaryDirectory(prefix="vm-cmdline-") as tmp:
            overlays = {"rootfs": {"path": str(Path(tmp) / "rootfs.qcow2")}}
            argv = launch.qemu_argv(
                Path(tmp), overlays=overlays, kernel_target="vendor",
                init_override="/init-esinit-spi.sh",
                vendor_scenario="clean-image-boot", vendor_tools_id=tools_id)
            append = argv[argv.index("-append") + 1]
            self.assertIn("scourge.scenario=clean-image-boot", append)
            self.assertIn(f"scourge.tools_id={tools_id}", append)
            argv = launch.qemu_argv(Path(tmp), overlays=overlays,
                                    kernel_target="vendor")
            self.assertNotIn("scourge.scenario=",
                             argv[argv.index("-append") + 1])

    def test_recovery_never_invents_a_dangling_selector(self) -> None:
        # A fresh image (no selector) may seed a fixture generation in the
        # disposable copy. A non-empty selector whose generation is missing
        # is corrupt image state and must stay BLOCKED, never be replaced by
        # a fabricated generation that would let the checks pass.
        script = (VM / "toolsroot/scenarios.sh").read_text()
        body = case_body(script, "clean-image-recovery")
        self.assertIn(
            'if [ -n "$current" ] && '
            '[ ! -f "$image_state/state/versions/$current/manager.json" ]',
            body)
        self.assertIn("has no manager.json in this image", body)
        self.assertIn('if [ -z "$current" ]; then', body)
        self.assertNotIn('[ -z "$current" ] || [ ! -f', body)

    def test_launcher_boot_only_wait_stops_on_clean_image_done(self) -> None:
        source = (VM / "launch.py").read_text()
        self.assertIn("CLEAN_IMAGE_DONE", source)
        self.assertIn("vendor_command", source)

    def test_simulated_serial_with_all_markers_passes(self) -> None:
        for name in SCENARIOS:
            with self.subTest(scenario=name):
                scenario = load_scenario(name)
                serial = ("Reached target Multi-User System\n"
                          + "\n".join(f"HARNESS_CHECK {c} PASS"
                                      for c in scenario["checks"])
                          + "\nCLEAN_IMAGE_DONE rc=0\n")
                boot = evaluate_boot_only(scenario, serial)
                self.assertEqual(boot["verdict"], "PASS", boot["failures"])
                self.assertTrue(all(v == "PASS"
                                    for v in boot["checks"].values()))

    def test_simulated_serial_with_a_missing_marker_fails(self) -> None:
        for name in SCENARIOS:
            with self.subTest(scenario=name):
                scenario = load_scenario(name)
                missing = scenario["checks"][0]
                serial = ("Reached target Multi-User System\n"
                          + "\n".join(f"HARNESS_CHECK {c} PASS"
                                      for c in scenario["checks"]
                                      if c != missing)
                          + f"\nHARNESS_CHECK {missing} FAIL\n"
                            "CLEAN_IMAGE_DONE rc=1\n")
                boot = evaluate_boot_only(scenario, serial)
                self.assertEqual(boot["checks"][missing], "FAIL")
                self.assertEqual(boot["verdict"], "FAIL")
                self.assertNotEqual(boot["rc"], 0)

    def test_vendor_completion_reads_the_guest_code(self) -> None:
        self.assertEqual(launch.vendor_completion("CLEAN_IMAGE_DONE rc=0\r\n"),
                         (True, 0))
        self.assertEqual(launch.vendor_completion("CLEAN_IMAGE_DONE rc=77\r\n"),
                         (True, 77))
        self.assertEqual(launch.vendor_completion("nothing here"), (False, None))
        # A stream cut mid-line is not a completion: the newline is part of
        # the marker, so a truncated "rc=0" cannot pass.
        self.assertEqual(launch.vendor_completion("CLEAN_IMAGE_DONE rc=0"),
                         (False, None))
        # The launcher must not accept all-PASS markers with rc=77: the
        # force-FAIL branch is keyed on the code, not just the marker.
        source = (VM / "launch.py").read_text()
        self.assertIn("done_rc != 0", source)
        self.assertIn("the guest reported CLEAN_IMAGE_DONE rc=", source)

    def test_simulated_serial_without_the_done_line_fails_closed(self) -> None:
        scenario = load_scenario("clean-image-boot")
        boot = evaluate_boot_only(scenario, "Reached target Multi-User System\n")
        self.assertEqual(boot["verdict"], "FAIL")
        self.assertTrue(all(v == "FAIL" for v in boot["checks"].values()))


if __name__ == "__main__":
    unittest.main()
