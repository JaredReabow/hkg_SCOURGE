# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host fixture tests for the fixed Map/Home D-Bus command, without a vehicle."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("appnavi-remote.sh")
BUS = "unix:abstract=/tmp/dbus-Abc123,guid=7088de5d2320b6f6adc0dac300000002"
COMMON = [
    "--session",
    "--print-reply",
    "--reply-timeout=3000",
    "--dest=com.lge.hyundai.avn.appmanager",
]
MANAGER_QUERY = COMMON + [
    "/Information",
    "com.lge.avn.appmanager.info.ask_appmanager_application",
    "int32:1",
]
DRAWING_QUERY = COMMON + [
    "/Information",
    "com.lge.avn.appmanager.info.ask_drawing_application",
    "int32:1",
]
MAP_TRANSITION = COMMON + [
    "/transition",
    "com.lge.avn.appmanager.screentransition.request",
    "int32:302",
    "int32:0",
    "int32:309",
    "int32:1",
    "int32:0",
]
HOME_TRANSITION = COMMON + [
    "/transition",
    "com.lge.avn.appmanager.screentransition.request",
    "int32:302",
    "int32:0",
    "int32:322",
    "int32:1",
    "int32:0",
]

STUB = r'''
import json
import os
from pathlib import Path
import sys

args = sys.argv[1:]
with Path(os.environ["STUB_LOG"]).open("a", encoding="utf-8") as log:
    log.write(json.dumps({
        "args": args,
        "bus": os.environ.get("DBUS_SESSION_BUS_ADDRESS"),
    }) + "\n")

if os.environ.get("DBUS_SESSION_BUS_ADDRESS") != os.environ["STUB_EXPECT_BUS"]:
    sys.exit(8)

common = [
    "--session",
    "--print-reply",
    "--reply-timeout=3000",
    "--dest=com.lge.hyundai.avn.appmanager",
]
manager_query = common + [
    "/Information",
    "com.lge.avn.appmanager.info.ask_appmanager_application",
    "int32:1",
]
drawing_query = common + [
    "/Information",
    "com.lge.avn.appmanager.info.ask_drawing_application",
    "int32:1",
]
map_transition = common + [
    "/transition",
    "com.lge.avn.appmanager.screentransition.request",
    "int32:302", "int32:0", "int32:309", "int32:1", "int32:0",
]
home_transition = common + [
    "/transition",
    "com.lge.avn.appmanager.screentransition.request",
    "int32:302", "int32:0", "int32:322", "int32:1", "int32:0",
]
state_path = Path(os.environ["STUB_STATE"])


def load_state():
    return json.loads(state_path.read_text(encoding="utf-8"))


def save_state(state):
    state_path.write_text(json.dumps(state), encoding="utf-8")


def reply(value):
    mode = os.environ.get("STUB_REPLY_MODE", "")
    if mode == "trailing":
        print(f"   int32 {value} garbage")
    elif mode == "multiple":
        print(f"   int32 {value}")
        print(f"   int32 {value}")
    elif mode == "nonnumeric":
        print("   int32 nope")
    elif mode == "empty":
        print("method return")
    else:
        print("method return sender=:1.0")
        print(f"   int32 {value}")


if args == map_transition or args == home_transition:
    if os.environ.get("STUB_FAIL_SEND") == "1":
        sys.exit(1)
    state = load_state()
    target = "30" if args == map_transition else "11"
    if os.environ.get("STUB_KEEP_STATE") == "1":
        state["target"] = None
    else:
        state["target"] = {
            "manager": os.environ.get("STUB_MANAGER_TARGET", target),
            "drawing": os.environ.get("STUB_DRAWING_TARGET", target),
        }
        state["observation"] = 0
        state["delay"] = int(os.environ.get("STUB_DELAY_POLLS", "0"))
    save_state(state)
    print("   int32 255")
    sys.exit(0)

if args == manager_query or args == drawing_query:
    if os.environ.get("STUB_FAIL_QUERY") == "1":
        sys.exit(1)
    state = load_state()
    kind = "manager" if args == manager_query else "drawing"
    target = state.get("target")
    if kind == "manager" and target is not None:
        state["observation"] = state.get("observation", 0) + 1
        if state["observation"] > state.get("delay", 0):
            state["manager"] = target["manager"]
            state["drawing"] = target["drawing"]
    save_state(state)
    reply(state[kind])
    sys.exit(0)

sys.exit(7)
'''

SLEEP_STUB = r'''
import os
from pathlib import Path
import sys

with Path(os.environ["STUB_SLEEP_LOG"]).open("a", encoding="utf-8") as log:
    log.write(" ".join(sys.argv[1:]) + "\n")
'''


class AppNaviRemoteTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.root = root
        self.stub = root / "dbus-send"
        self.stub.write_text(f"#!{sys.executable}\n{STUB}", encoding="utf-8")
        self.stub.chmod(0o700)
        self.sleep = root / "sleep"
        self.sleep.write_text(f"#!{sys.executable}\n{SLEEP_STUB}", encoding="utf-8")
        self.sleep.chmod(0o700)
        self.session = root / "session"
        self.session.write_text(BUS + "\n", encoding="utf-8")
        self.state = root / "state.json"
        self.write_state()
        self.log = root / "calls.jsonl"
        self.sleep_log = root / "sleeps"
        self.env = {
            key: value
            for key, value in os.environ.items()
            if not key.startswith(("STUB_", "APPNAVI_REMOTE_"))
        }
        self.env.update({
            "APPNAVI_REMOTE_SESSION_FILE": str(self.session),
            "APPNAVI_REMOTE_DBUS_SEND": str(self.stub),
            "APPNAVI_REMOTE_SLEEP": str(self.sleep),
            "STUB_STATE": str(self.state),
            "STUB_LOG": str(self.log),
            "STUB_SLEEP_LOG": str(self.sleep_log),
            "STUB_EXPECT_BUS": BUS,
        })

    def write_state(self, manager="11", drawing="11"):
        self.state.write_text(json.dumps({
            "manager": manager,
            "drawing": drawing,
            "target": None,
            "observation": 0,
            "delay": 0,
        }), encoding="utf-8")

    def run_tool(self, *args, **changes):
        env = dict(self.env)
        env.update({key: str(value) for key, value in changes.items()})
        return subprocess.run(
            ["/bin/sh", str(SCRIPT), *args],
            text=True,
            capture_output=True,
            env=env,
            timeout=10,
        )

    def calls(self):
        if not self.log.exists():
            return []
        return [json.loads(line) for line in self.log.read_text(encoding="utf-8").splitlines()]

    def sleeps(self):
        if not self.sleep_log.exists():
            return []
        return self.sleep_log.read_text(encoding="utf-8").splitlines()

    def clear_calls(self):
        for path in (self.log, self.sleep_log):
            if path.exists():
                path.unlink()

    def assert_call_sequence(self, expected):
        calls = self.calls()
        self.assertEqual([call["args"] for call in calls], expected)
        for call in calls:
            self.assertEqual(call["bus"], BUS)

    def test_map_home_exact_transitions_and_bus(self):
        result = self.run_tool("map")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("manager=30 drawing=30", result.stdout)
        result = self.run_tool("home")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("manager=11 drawing=11", result.stdout)
        self.assert_call_sequence([
            MAP_TRANSITION, MANAGER_QUERY, DRAWING_QUERY,
            HOME_TRANSITION, MANAGER_QUERY, DRAWING_QUERY,
        ])

    def test_status_plan_version_and_invalid_actions(self):
        result = self.run_tool("status")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("manager=11 drawing=11", result.stdout)
        self.assert_call_sequence([MANAGER_QUERY, DRAWING_QUERY])
        self.clear_calls()
        missing = self.root / "missing"
        for action in ("plan", "--version"):
            result = self.run_tool(
                action,
                APPNAVI_REMOTE_SESSION_FILE=missing,
                APPNAVI_REMOTE_DBUS_SEND=missing,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
        for args in ((), ("map", "home"), ("bogus",)):
            result = self.run_tool(*args)
            self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(self.calls(), [])

    def test_delayed_convergence_and_sleep_bound(self):
        result = self.run_tool("map", STUB_DELAY_POLLS="2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("manager=30 drawing=30", result.stdout)
        self.assert_call_sequence(
            [MAP_TRANSITION] + [MANAGER_QUERY, DRAWING_QUERY] * 3
        )
        self.assertEqual(self.sleeps(), ["1", "1"])

    def test_failure_is_bounded_and_does_not_retry_transition(self):
        result = self.run_tool("map", STUB_KEEP_STATE="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not verified", result.stderr)
        self.assert_call_sequence(
            [MAP_TRANSITION] + [MANAGER_QUERY, DRAWING_QUERY] * 5
        )
        self.assertEqual(self.sleeps(), ["1", "1", "1", "1"])

    def test_manager_id_alone_is_not_accepted(self):
        result = self.run_tool("map", STUB_DRAWING_TARGET="11")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not verified", result.stderr)
        self.assert_call_sequence(
            [MAP_TRANSITION] + [MANAGER_QUERY, DRAWING_QUERY] * 5
        )

    def test_drawing_id_alone_is_not_accepted(self):
        result = self.run_tool("home", STUB_MANAGER_TARGET="30")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not verified", result.stderr)
        self.assert_call_sequence(
            [HOME_TRANSITION] + [MANAGER_QUERY, DRAWING_QUERY] * 5
        )

    def test_rejects_multiline_and_malformed_session_without_calling_dbus(self):
        bad_sessions = (
            BUS + "\nnot-a-valid-address\n",
            BUS + "\n\n",
            BUS + "\r\n",
            "unix:abstract=/tmp/other-bus\n",
            "",
        )
        for content in bad_sessions:
            with self.subTest(content=content):
                self.clear_calls()
                self.session.write_text(content, encoding="utf-8")
                result = self.run_tool("map")
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(self.calls(), [])

    def test_rejects_malformed_query_replies(self):
        for mode in ("trailing", "multiple", "nonnumeric", "empty"):
            with self.subTest(mode=mode):
                self.clear_calls()
                result = self.run_tool("status", STUB_REPLY_MODE=mode)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("no valid app ID", result.stderr)
                self.assertEqual(len(self.calls()), 1)

    def test_query_failure_is_not_retried(self):
        result = self.run_tool("map", STUB_FAIL_QUERY="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("query failed", result.stderr)
        self.assert_call_sequence([MAP_TRANSITION, MANAGER_QUERY])
        self.assertEqual(self.sleeps(), [])

    def test_transition_failure_is_not_retried(self):
        result = self.run_tool("map", STUB_FAIL_SEND="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("transition failed", result.stderr)
        self.assert_call_sequence([MAP_TRANSITION])
        self.assertEqual(self.sleeps(), [])


if __name__ == "__main__":
    unittest.main()
