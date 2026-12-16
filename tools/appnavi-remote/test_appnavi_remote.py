# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Fixture tests for the fixed Map/Home D-Bus command, without a vehicle."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("appnavi-remote.sh")
STUB = """#!/bin/sh
printf '%s\\n' "$*" >> "$STUB_LOG"
case " $* " in
    *' /transition '*' int32:309 int32:1 int32:0 '*)
        [ "${STUB_FAIL_SEND:-0}" = 0 ] || exit 1
        [ "${STUB_KEEP_STATE:-0}" = 1 ] || printf '30\\n' > "$STUB_STATE"
        echo '   int32 255' ;;
    *' /transition '*' int32:322 int32:1 int32:0 '*)
        [ "${STUB_FAIL_SEND:-0}" = 0 ] || exit 1
        [ "${STUB_KEEP_STATE:-0}" = 1 ] || printf '11\\n' > "$STUB_STATE"
        echo '   int32 255' ;;
    *'ask_appmanager_application int32:1'*|*'ask_drawing_application int32:1'*)
        [ "${STUB_BAD_QUERY:-0}" = 1 ] && { echo invalid; exit 0; }
        printf '   int32 %s\\n' "$(cat "$STUB_STATE")" ;;
    *) exit 7 ;;
esac
"""


class AppNaviRemoteTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.stub = root / "dbus-send"
        self.stub.write_text(STUB)
        self.stub.chmod(0o700)
        self.session = root / "session"
        self.session.write_text("unix:abstract=/tmp/dbus-Abc123,guid=7088de5d2320b6f6adc0dac300000002\n")
        self.state = root / "state"
        self.state.write_text("11\n")
        self.log = root / "log"
        self.env = dict(os.environ, APPNAVI_REMOTE_SESSION_FILE=str(self.session),
                        APPNAVI_REMOTE_DBUS_SEND=str(self.stub),
                        APPNAVI_REMOTE_SLEEP="/usr/bin/true", STUB_STATE=str(self.state),
                        STUB_LOG=str(self.log))

    def run_tool(self, action, **changes):
        return subprocess.run(["/bin/sh", str(SCRIPT), action], text=True,
                              capture_output=True, env=dict(self.env, **changes))

    def test_map_home_exact_transitions(self):
        result = self.run_tool("map")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("manager=30 drawing=30", result.stdout)
        result = self.run_tool("home")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("manager=11 drawing=11", result.stdout)
        calls = self.log.read_text().splitlines()
        transitions = [line for line in calls if " /transition " in " " + line + " "]
        self.assertEqual(len(transitions), 2)
        self.assertIn("int32:302 int32:0 int32:309 int32:1 int32:0", transitions[0])
        self.assertIn("int32:302 int32:0 int32:322 int32:1 int32:0", transitions[1])

    def test_status_and_plan_send_no_transition(self):
        self.assertIn("manager=11 drawing=11", self.run_tool("status").stdout)
        self.assertEqual(self.run_tool("plan").returncode, 0)
        self.assertEqual(self.run_tool("--version").stdout.strip(), "0.1.0")
        self.assertNotIn("/transition", self.log.read_text())

    def test_failure_is_reported_without_retrying_transition(self):
        result = self.run_tool("map", STUB_KEEP_STATE="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not verified", result.stderr)
        calls = self.log.read_text().splitlines()
        self.assertEqual(sum("/transition" in line for line in calls), 1)

    def test_rejects_stale_or_unexpected_session_and_bad_reply(self):
        self.session.write_text("unix:abstract=/tmp/other-bus\n")
        self.assertIn("unexpected format", self.run_tool("map").stderr)
        self.assertFalse(self.log.exists())
        self.session.write_text("unix:abstract=/tmp/dbus-Abc123,guid=7088de5d2320b6f6adc0dac300000002\n")
        self.assertIn("no valid app ID", self.run_tool("status", STUB_BAD_QUERY="1").stderr)
        self.assertIn("transition failed", self.run_tool("map", STUB_FAIL_SEND="1").stderr)


if __name__ == "__main__":
    unittest.main()
