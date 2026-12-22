# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Unit tests for the SCOURGE agent MCP server.

These tests never contact the car or a VM.  They exercise the policy layer,
the SSH argv construction, the car read/prepare/apply paths and the MCP
protocol with a fake transport.
"""

from __future__ import annotations

import base64
import io
import json
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

TOOLS_MCP = Path(__file__).resolve().parents[2] / "mcp"
sys.path.insert(0, str(TOOLS_MCP))

from mcp_car import Car  # noqa: E402
from mcp_config import Config, ConfigError, load_config, parse_env_file  # noqa: E402
from mcp_evidence import Evidence, ToolError  # noqa: E402
from mcp_safety import (  # noqa: E402
    ConfirmStore,
    check_path,
    check_read_command,
    redact,
    redact_json,
)
from mcp_transport import CommandResult, Transport, clean_ssh_stderr, jump_spec  # noqa: E402
from mcp_vm import VM  # noqa: E402
import scourge_mcp  # noqa: E402


def result(rc=0, out="", err="") -> CommandResult:
    return CommandResult(rc=rc, out=out, err=err, duration=0.1)


class FakeTransport:
    """Minimal transport with scripted responses; records SSH calls."""

    def __init__(self, handler=None, fingerprint="SHA256:test", fingerprints=None):
        self.handler = handler
        self.fingerprint = fingerprint
        self.fingerprints = fingerprints
        self.calls: list[tuple[str, str, bytes | None]] = []
        self.jumps: list[str | None] = []
        self.current_jump: str | None = None

    def local(self, argv, timeout=60, cwd=None, env=None, input_text=None,
              limit=None):
        if self.handler:
            return self.handler("local", argv, input_text, None)
        return result()

    def ssh(self, host, port, user, command, jump=None, key=None, timeout=30,
            input_bytes=None, binary=False, limit=None):
        self.calls.append((host, command, input_bytes))
        self.jumps.append(jump)
        self.current_jump = jump
        if self.handler:
            return self.handler("ssh", command, None, input_bytes)
        return result()

    def host_key_fingerprints(self, host, port, known_hosts=None):
        if self.fingerprints is not None:
            return list(self.fingerprints)
        return [self.fingerprint]

    def host_key_fingerprint(self, host, port, known_hosts=None):
        return self.host_key_fingerprints(host, port, known_hosts)[0]


class ConfigTests(unittest.TestCase):
    def test_parse_and_override(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            path.write_text(
                "# comment\n"
                "SCOURGE_PI_HOST=pi.example\n"
                "SCOURGE_PI_PORT=2222\n"
                "SCOURGE_CAR_MODE=apply\n"
                "SCOURGE_PI_USER='owner'\n",
                encoding="utf-8",
            )
            self.assertEqual(parse_env_file(path)["SCOURGE_PI_USER"], "owner")
            config = load_config(path, environ={"SCOURGE_PI_PORT": "2223"})
            self.assertEqual(config.pi_host, "pi.example")
            self.assertEqual(config.pi_port, 2223)
            self.assertEqual(config.car_mode, "apply")
            self.assertTrue(config.writes_enabled)

    def test_bad_mode(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            path.write_text("SCOURGE_CAR_MODE=full\n", encoding="utf-8")
            with self.assertRaises(ConfigError):
                load_config(path, environ={})

    def test_empty_config_is_usable(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = load_config(Path(tmp) / "missing.env", environ={})
            self.assertFalse(config.exists)
            self.assertEqual(config.car_host, "10.55.0.2")
            self.assertEqual(config.car_ssh_routes, (None,))
            self.assertEqual(config.public()["car_ssh_routes"], ["direct"])
            self.assertFalse(config.writes_enabled)

    def test_pi_config_builds_primary_and_fallback_routes(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            path.write_text(
                "SCOURGE_PI_HOST=pi.example\nSCOURGE_PI_USER=owner\n",
                encoding="utf-8",
            )
            config = load_config(path, environ={})
            self.assertEqual(
                config.car_ssh_routes,
                ("owner@pi.example:2222", "owner@127.0.0.1:2222"),
            )

    def test_explicit_jump_and_route_list(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            path.write_text("SCOURGE_CAR_JUMP=ops@bastion:2200\n", encoding="utf-8")
            config = load_config(path, environ={})
            self.assertEqual(config.car_jump, "ops@bastion:2200")
            self.assertEqual(config.car_ssh_routes, ("ops@bastion:2200",))
            config = load_config(path, environ={
                "SCOURGE_CAR_SSH_ROUTES": "direct; ops@bastion:2200; direct",
            })
            self.assertEqual(config.car_ssh_routes, (None, "ops@bastion:2200"))

    def test_rejects_option_like_jump_spec(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            for bad in ("-oProxyCommand=sh", "user@host name", "a,,b",
                        "owner@-bad:2222"):
                path.write_text(f"SCOURGE_CAR_JUMP={bad}\n", encoding="utf-8")
                with self.assertRaises(ConfigError):
                    load_config(path, environ={})
            path.write_text(
                "SCOURGE_CAR_SSH_ROUTES=direct;-bad\n", encoding="utf-8")
            with self.assertRaises(ConfigError):
                load_config(path, environ={})

    def test_ipv6_pi_routes_are_bracketed(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            path.write_text(
                "SCOURGE_PI_HOST=2001:db8::1\n"
                "SCOURGE_PI_PORT=2222\n"
                "SCOURGE_PI_USER=owner\n"
                "SCOURGE_PI_FALLBACK=[2001:db8::2]:2222\n",
                encoding="utf-8",
            )
            config = load_config(path, environ={})
            self.assertEqual(
                config.car_ssh_routes,
                ("owner@[2001:db8::1]:2222", "owner@[2001:db8::2]:2222"),
            )

    def test_evidence_dir_must_be_outside_repo(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            path.write_text(
                f"SCOURGE_REPO_DIR={tmp}/repo\n"
                f"SCOURGE_EVIDENCE_DIR={tmp}/repo/evidence\n",
                encoding="utf-8",
            )
            with self.assertRaises(ConfigError):
                load_config(path, environ={})

    def test_user_names_cannot_start_with_a_dash(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "mcp.local.env"
            path.write_text("SCOURGE_PI_USER=-oProxyCommand=x\n", encoding="utf-8")
            with self.assertRaises(ConfigError):
                load_config(path, environ={})
            path.write_text("SCOURGE_CAR_USER=wifi1b -oProxyCommand=x\n",
                            encoding="utf-8")
            with self.assertRaises(ConfigError):
                load_config(path, environ={})


class SafetyTests(unittest.TestCase):
    def test_write_roots_are_allowed_but_manager_state_is_not(self):
        self.assertTrue(check_path("/tmp", write=True)[0])
        self.assertTrue(check_path("/rw_data", write=True)[0])
        self.assertTrue(check_path("/log_data", write=True)[0])
        self.assertFalse(check_path("/rw_data/scourge", write=True)[0])
        self.assertFalse(check_path("/rw_data/scourge/x", write=True)[0])
        self.assertFalse(check_path("/", write=True)[0])

    def test_read_command_allowlist(self):
        self.assertTrue(check_read_command("cat /etc/version.txt")[0])
        self.assertTrue(check_read_command("systemctl --failed --no-pager")[0])
        self.assertTrue(check_read_command("journalctl -n 50 --no-pager")[0])
        self.assertTrue(check_read_command("find /rw_data/scourge/audit -maxdepth 2 -name x")[0])
        self.assertFalse(check_read_command("cat /etc/shadow")[0])
        self.assertFalse(check_read_command("cat etc/shadow")[0])
        self.assertFalse(check_read_command("ls etc")[0])
        self.assertFalse(check_read_command("grep x etc/shadow")[0])
        self.assertFalse(check_read_command("systemctl restart scourged")[0])
        self.assertFalse(check_read_command("cat /etc/version.txt; id")[0])
        self.assertFalse(check_read_command("cat /etc/version.txt | tee /tmp/x")[0])
        self.assertFalse(check_read_command("find /tmp -maxdepth 9")[0])
        self.assertFalse(check_read_command("tail -f /log_data/x")[0])
        self.assertFalse(check_read_command("/tmp/cat /etc/version.txt")[0])
        self.assertFalse(check_read_command("./cat /etc/version.txt")[0])
        self.assertFalse(check_read_command("mount /tmp/img /tmp/mnt")[0])
        self.assertTrue(check_read_command("mount")[0])
        self.assertFalse(check_read_command("journalctl --update-catalog")[0])
        self.assertFalse(check_read_command("journalctl -f")[0])
        self.assertFalse(check_read_command("journalctl $J")[0])
        self.assertFalse(check_read_command("journalctl -n 501")[0])
        self.assertFalse(check_read_command("cat -n ../../etc/shadow")[0])
        self.assertFalse(check_read_command("ip route replace default via 10.55.0.1")[0])
        self.assertFalse(check_read_command("dmesg -n 1")[0])
        self.assertFalse(check_read_command("dmesg --read-clear")[0])
        self.assertFalse(check_read_command("dmesg --console-level 1")[0])
        self.assertFalse(check_read_command("ip addr a 10.55.0.3/24 dev usb0")[0])
        self.assertFalse(check_read_command("ip link s usb0 down")[0])
        self.assertFalse(check_read_command("sha256sum -bc /tmp/list")[0])
        self.assertFalse(check_read_command("sha256sum --che=/tmp/list")[0])
        self.assertFalse(check_read_command("sha256sum --c /tmp/list")[0])
        self.assertFalse(check_read_command("sha256sum --c=/tmp/list")[0])
        self.assertTrue(check_read_command("sha256sum --tag /log_data/x")[0])
        self.assertTrue(check_read_command("sha256sum /log_data/x")[0])
        self.assertFalse(check_read_command("dmesg -S 1024")[0])
        self.assertFalse(check_read_command("dmesg -s 1024")[0])
        self.assertFalse(check_read_command("dmesg --syslog-size 1024")[0])
        self.assertFalse(check_read_command("dmesg --buf=1024")[0])
        self.assertFalse(check_read_command("dmesg --bu=1024")[0])
        self.assertTrue(check_read_command("dmesg -T")[0])
        self.assertTrue(check_read_command("dmesg -l emerg,alert")[0])
        self.assertFalse(check_read_command("ip route a default via 10.55.0.1")[0])
        self.assertFalse(check_read_command("ip -batch /tmp/cmds addr")[0])
        self.assertFalse(check_read_command("ip --bat /tmp/cmds addr")[0])
        self.assertFalse(check_read_command("tail -fn10 /log_data/x")[0])
        self.assertFalse(check_read_command("tail --follow=name /log_data/x")[0])
        self.assertFalse(check_read_command("tail --fol /log_data/x")[0])
        self.assertFalse(check_read_command("ps auxe")[0])
        self.assertTrue(check_read_command("ps aux")[0])
        self.assertFalse(check_read_command("grep --regexp=. ../../../etc/shadow")[0])
        self.assertFalse(check_read_command("grep --file=/etc/shadow /tmp/x")[0])
        self.assertFalse(check_read_command("grep -arn . /proc")[0])
        self.assertFalse(check_read_command("grep --recur . /tmp")[0])
        self.assertFalse(check_read_command("grep --dir=recurse . /tmp")[0])
        self.assertFalse(check_read_command("grep -d recur . /tmp")[0])
        self.assertFalse(check_read_command("grep -d recurs . /tmp")[0])
        self.assertFalse(check_read_command("grep --dereference-rec . /tmp")[0])
        self.assertFalse(check_read_command("dmesg -cx")[0])
        self.assertFalse(check_read_command("dmesg -n1")[0])
        self.assertFalse(check_read_command("dmesg --read-clea")[0])
        self.assertFalse(check_read_command("dmesg --clea")[0])
        self.assertFalse(check_read_command("dmesg --read-c")[0])
        self.assertFalse(check_read_command("dmesg --rea")[0])
        self.assertFalse(check_read_command("dmesg --cl")[0])
        self.assertFalse(check_read_command("dmesg --read")[0])
        self.assertFalse(check_read_command("dmesg -W")[0])
        self.assertFalse(check_read_command("dmesg -F/home/root/.ssh/id_rsa")[0])
        self.assertFalse(check_read_command("dmesg --file=.bash_history")[0])
        self.assertFalse(check_read_command("dmesg --fil=.bash_history")[0])
        self.assertFalse(check_read_command("dmesg --kmsg-f=.bash_history")[0])
        self.assertFalse(check_read_command("dmesg --kmsg=.bash_history")[0])
        self.assertFalse(check_read_command("journalctl --file=.bash_history")[0])
        self.assertFalse(check_read_command("dmesg -F/{d..f}t{b..d}/shado{v..x}")[0])
        self.assertFalse(check_read_command("systemctl -Hhost status")[0])
        self.assertFalse(check_read_command("sha256sum -c /tmp/list")[0])
        self.assertFalse(check_read_command("grep -e . /etc/version.txt")[0])
        self.assertFalse(check_read_command("grep --regexp=. .bash_history")[0])
        self.assertFalse(check_read_command("grep -e. .bash_history")[0])
        self.assertFalse(check_read_command("grep -e - .bash_history")[0])
        self.assertFalse(check_read_command("grep --file=/etc/version.txt .bash_history")[0])
        self.assertTrue(check_read_command("grep -i pattern /log_data/x")[0])
        self.assertFalse(check_read_command("grep -i pattern relative")[0])
        self.assertFalse(check_read_command("ls -I /etc/version.txt")[0])
        self.assertTrue(check_read_command("ls -la /log_data")[0])
        self.assertFalse(check_read_command("ls")[0])
        self.assertTrue(check_read_command("stat -c %s /tmp/x")[0])
        self.assertTrue(check_read_command("dmesg -T")[0])
        self.assertFalse(check_read_command("cat /rw_data/scourge/config.js*")[0])
        self.assertFalse(check_read_command("cat /proc/1/root/etc/shado?")[0])

    def test_paths(self):
        self.assertTrue(check_path("/etc/version.txt")[0])
        self.assertFalse(check_path("/etc/version.txt.old")[0])
        self.assertTrue(check_path("/rw_data/scourge/audit/events.jsonl")[0])
        self.assertTrue(check_path("/tmp/x", write=True)[0])
        self.assertTrue(check_path("/rw_data/battery/x", write=True)[0])
        self.assertFalse(check_path("/rw_data/scourge/x", write=True)[0])
        self.assertFalse(check_path("/rw_data/wifi/x")[0])
        self.assertFalse(check_path("/rw_data/scourge/config.json")[0])
        self.assertFalse(check_path("/usr/bin/x", write=True)[0])
        self.assertFalse(check_path("/etc/version.txt", write=True)[0])
        self.assertFalse(check_path("/tmp/../etc/shadow")[0])
        self.assertFalse(check_path("/proc/1/fd/3")[0])
        self.assertFalse(check_path("/proc/1/root/etc/./shadow")[0])
        self.assertFalse(check_path("/rw_data/scourge/./config.json")[0])
        self.assertFalse(check_path("/rw_data/scourge/trust")[0])
        self.assertFalse(check_path("/rw_data/scourge")[0])
        self.assertFalse(check_path("/rw_data/scourge/config.js*")[0])
        self.assertFalse(check_path("/proc/1/root/etc/version.txt")[0])

    def test_redact(self):
        text = "password=hunter2\nAuthorization: Bearer abc\npsk: xyz"
        out = redact(text)
        self.assertNotIn("hunter2", out)
        self.assertNotIn("abc", out)
        self.assertNotIn("xyz", out)
        self.assertNotIn("hunter2", redact('{"password":"hunter2"}'))
        self.assertNotIn("abc", str(redact_json({"token": "abc"})))
        self.assertNotIn("dXNlcjpwYXNz", redact("Authorization: Basic dXNlcjpwYXNz"))
        self.assertNotIn("hunter2", redact("{'password': 'hunter2'}"))
        self.assertNotIn("hunter2", redact("--password hunter2"))
        self.assertNotIn("hunter2", redact("{'password': \"hunter2\"}"))
        self.assertNotIn("hunter2", str(redact_json({"apiKey": "hunter2"})))

    def test_confirm_token_single_use(self):
        store = ConfirmStore(ttl=60)
        item = store.prepare("push", {"x": 1}, "summary")
        self.assertEqual(store.redeem(item.token).operation, "push")
        with self.assertRaises(ValueError):
            store.redeem(item.token)

    def test_confirm_token_expiry(self):
        store = ConfirmStore(ttl=0)
        item = store.prepare("push", {}, "summary")
        with self.assertRaises(ValueError):
            store.redeem(item.token)


class TransportTests(unittest.TestCase):
    def test_ssh_argv_jump_and_batch(self):
        transport = Transport(known_hosts=Path("/tmp/known_hosts"))
        argv = transport.ssh_argv(
            "10.55.0.2", 2224, "wifi1b", "id",
            jump=jump_spec("owner", "pi.example", 2222))
        joined = " ".join(argv)
        self.assertIn("BatchMode=yes", joined)
        self.assertIn("StrictHostKeyChecking=yes", joined)
        self.assertIn("-J owner@pi.example:2222", joined)
        self.assertIn("wifi1b@10.55.0.2", joined)
        self.assertNotIn("-p 22 ", joined)
        self.assertIn("ForwardAgent=no", joined)
        self.assertIn("ForwardX11=no", joined)
        self.assertIn("ClearAllForwardings=yes", joined)
        self.assertIn("PermitLocalCommand=no", joined)

    def test_jump_spec_brackets_ipv6(self):
        self.assertEqual(
            jump_spec("owner", "2001:db8::1", 2222),
            "owner@[2001:db8::1]:2222",
        )
        self.assertEqual(jump_spec("", "2001:db8::1", 22), "[2001:db8::1]")
        self.assertEqual(
            jump_spec("owner", "[2001:db8::1]", 2222),
            "owner@[2001:db8::1]:2222",
        )

    def test_pq_warning_filtered(self):
        text = ("** WARNING: connection is not using a post-quantum key exchange algorithm.\n"
                "real error")
        self.assertEqual(clean_ssh_stderr(text), "real error")

    def test_output_is_capped(self):
        transport = Transport()
        out = transport.local(
            [sys.executable, "-c", "print('x' * 100000)"], limit=1000)
        self.assertEqual(len(out.out), 1000)
        self.assertEqual(out.rc, 0)

    def test_input_bearing_output_is_capped(self):
        transport = Transport()
        out = transport.local(
            [sys.executable, "-c",
             "import sys; sys.stdin.read(); print('x' * 100000)"],
            input_text="", limit=1000)
        self.assertEqual(len(out.out), 1000)
        self.assertEqual(out.rc, 0)

    def test_pq_warning_filtered_through_ssh(self):
        transport = Transport()
        warning = (
            "** WARNING: connection is not using a post-quantum key exchange "
            "algorithm.\nreal error")
        with mock.patch.object(transport, "_run_limited",
                               return_value=result(err=warning)):
            out = transport.ssh("10.55.0.2", 2224, "wifi1b", "id", timeout=1)
        self.assertEqual(out.err, "real error")

    def test_timeout_after_pipes_close(self):
        transport = Transport()
        out = transport.local(
            [sys.executable, "-c", "print('x'); import time; time.sleep(5)"],
            timeout=1)
        self.assertTrue(out.timed_out)

    def test_orphan_stdin_writer_does_not_hang(self):
        transport = Transport()
        start = time.monotonic()
        out = transport.local(
            [sys.executable, "-c", "\n".join([
                "import os, sys, time",
                "pid = os.fork()",
                "if pid == 0:",
                "    time.sleep(20)",
                "    sys.exit(0)",
                "sys.exit(0)",
            ])],
            input_text="x" * (8 * 1024 * 1024), timeout=2)
        elapsed = time.monotonic() - start
        self.assertLess(elapsed, 6)
        self.assertTrue(out.timed_out)

    def test_redact_long_run_is_fast(self):
        text = "a" * 200_000
        start = time.monotonic()
        self.assertEqual(redact(text), text)
        self.assertLess(time.monotonic() - start, 2.0)

    def test_no_stdin_inheritance(self):
        # `cat` would block on an inherited stdin; DEVNULL makes it exit.
        transport = Transport(known_hosts=Path("/tmp/known_hosts"))
        out = transport.local(["cat"], timeout=2)
        self.assertEqual(out.rc, 0)
        self.assertEqual(out.out, "")
        with mock.patch("mcp_transport.subprocess.Popen") as popen:
            popen.side_effect = OSError("stop before exec")
            out = transport.ssh("10.55.0.2", 2224, "wifi1b", "id", timeout=1)
            self.assertEqual(out.rc, 127)
            self.assertIn("-n", popen.call_args.args[0])


class CarTests(unittest.TestCase):
    def _config(self, tmp: str, mode: str = "apply") -> Config:
        config = Config(car_mode=mode)
        config.car_hostkey = "SHA256:test"
        config.pi_host = "pi.example"
        config.pi_user = "owner"
        config.evidence_dir = Path(tmp) / "evidence"
        return config

    def _handler(self, mode: str = "car"):
        def handler(kind, command, input_text, input_bytes):
            if kind == "local":
                return result()
            if "@@HOST" in command:
                return result(out=(
                    "@@HOST\npi\n@@USB\nusb0 UP 10.55.0.1/24\n"
                    "@@UDC\nconfigured\n@@NEIGH\n10.55.0.2 lladdr x REACHABLE\n"
                    "@@PORT\nCAR_PORT_OPEN\n"))
            if "@@ID" in command:
                return result(out=(
                    "@@ID\nuid=0(root)\n@@UNAME\nLinux prm-gen-5 4.1.27-abl x86_64\n"
                    "@@VERSION\n5W.XXX.S5W_L.001.001.260128\n@@UPTIME\nup 1 hour\n"
                    "@@FAILED\n● check-mount.service loaded failed failed x\n"
                    "@@DISK\nFilesystem 1024-blocks Used Available Capacity Mounted on\n"
                    "/dev/mmcblk0p11 1200000 900000 500000 65% /rw_data\n"
                    "@@MEM\n              total used free\nMem: 3829 1215 60\n"
                    "@@PROCS\n24417 2737\n"
                    "@@PKGPATH\n/app/share/scourge/bin/scourge-pkg\n"))
            if "command -v scourge-pkg" in command:
                return result(out="/app/share/scourge/bin/scourge-pkg\n")
            if "self status --json" in command:
                return result(out=json.dumps({"ok": True, "selection": "factory"}))
            if "list --json" in command:
                return result(out=json.dumps([{"id": "battery"}, {"id": "tweaks"}]))
            if "df -Pk" in command:
                return result(out="/dev/mmcblk0p11 1200000 900000 500000 65% /rw_data\n")
            if "pidof AppHomeScreen" in command:
                return result(out="24417\n")
            if command.startswith("stat -c %s"):
                return result(out="1\n")
            if command.startswith("du -sk"):
                return result(out="1\t/tmp/x\n")
            if "STAGE_OK" in command:
                return result(out="STAGE_OK\n")
            if command.startswith("readlink -f"):
                parts = command.split()
                return result(out=(parts[2] if len(parts) > 2 else "") + "\n")
            if command.startswith("mktemp -d /tmp/scourge-mcp-"):
                return result(out="/tmp/scourge-mcp-abc123def0\n")
            if command.startswith("find ") and "sha256sum" in command:
                return result(out="abc123  -\n")
            if command.startswith("test -d"):
                return result(out="FILE\n")
            if command.startswith("head -c"):
                return result(out=b"hello\n")
            if command.startswith("ls -la"):
                return result(out="-rw-r--r-- 1 root root 1 x\n")
            if "tar -cf - -C" in command or command.startswith("tar -cf /tmp/.scourge-stage-"):
                return result(out="abc123  -\n")
            if command.startswith("tar -cf -"):
                return result(out=b"faketar")
            if command.startswith("cat "):
                return result(out=b"\x89PNG\r\n\x1a\nfake")
            if "weston-screenshooter" in command:
                return result(out="rc=0\n-rw-r--r-- 1 root root 10 wayland-screenshot.png\n")
            if "apply" in command and "scourge-pkg" in command:
                return result(out='{"ok":true}')
            if "plan" in command and "scourge-pkg" in command:
                return result(out=json.dumps({
                    "package": "demo", "version": "1.0.0",
                    "plan_id": "plan-demo",
                    "consent_fp": "a" * 64,
                    "warnings": [],
                }))
            if "healthcheck" in command or "recover" in command or "rollback" in command:
                return result(out='{"ok":true}')
            if "journalctl" in command or "dmesg" in command:
                return result(out="log line\n")
            return result()
        return handler

    def test_status(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            status = car.status()
            self.assertTrue(status["ok"])
            self.assertEqual(status["car"]["version"], "5W.XXX.S5W_L.001.001.260128")
            self.assertEqual(status["package_count"], 2)
            self.assertFalse(status["disk_pressure"])
            self.assertEqual(status["failed_units"][0].split()[0], "check-mount.service")

    def test_preflight_uses_configured_endpoint(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            config.car_host = "10.55.0.9"
            config.car_port = 2225
            transport = FakeTransport(self._handler())
            car = Car(config, transport, Evidence(config.evidence_dir))
            car.preflight()
            self.assertTrue(any("10.55.0.9/2225" in call[1] for call in transport.calls))

    def test_direct_route_preflight_and_car_use_no_jump(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            config.pi_host = ""
            config.pi_user = ""
            config.car_ssh_routes = (None,)
            config.car_host = "192.0.2.10"
            config.car_port = 2200

            def handler(kind, command, input_text, input_bytes):
                if command.startswith("printf '@@ROUTE_OK"):
                    return result(out="@@ROUTE_OK\nheadunit\n")
                return result()

            transport = FakeTransport(handler)
            car = Car(config, transport, Evidence(config.evidence_dir))
            pre = car.preflight()
            self.assertEqual(pre["route"], "direct")
            self.assertIsNone(pre["pi"])
            self.assertTrue(pre["car_port_open"])
            self.assertEqual(pre["hostname"], "headunit")
            self.assertEqual(transport.jumps, [None])

    def test_pi_port_closed_falls_back_to_remaining_route(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            config.pi_host = "pi.example"
            config.pi_user = "owner"
            config.car_ssh_routes = ("owner@pi.example:2222", None)

            def handler(kind, command, input_text, input_bytes):
                if "@@HOST" in command:
                    return result(out=(
                        "@@HOST\npi\n@@USB\nusb0 UP 10.55.0.1/24\n"
                        "@@UDC\nconfigured\n"
                        "@@NEIGH\n10.55.0.2 lladdr x REACHABLE\n"
                        "@@PORT\nCAR_PORT_CLOSED\n"))
                if command.startswith("printf '@@ROUTE_OK"):
                    return result(out="@@ROUTE_OK\nheadunit\n")
                return result()

            transport = FakeTransport(handler)
            car = Car(config, transport, Evidence(config.evidence_dir))
            pre = car.preflight()
            self.assertEqual(pre["route"], "direct")
            self.assertIsNone(pre["pi"])
            self.assertTrue(pre["car_port_open"])
            self.assertTrue(any(call[0] == config.car_host
                                for call in transport.calls))

    def test_state_changing_helpers_do_not_fail_over_after_reset(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            config.pi_host = ""
            config.pi_user = ""
            config.car_ssh_routes = (None, "ops@bastion:2200")

            def handler(kind, command, input_text, input_bytes):
                if transport.current_jump is None:
                    return result(rc=255, err=(
                        "client_loop: send disconnect: "
                        "Connection reset by peer\n"))
                return result(out="ok\n")

            transport = FakeTransport(handler)
            car = Car(config, transport, Evidence(config.evidence_dir))
            car._active_route = None
            car._active_route_known = True
            with self.assertRaises(ToolError) as ctx:
                car._remote_ok("scourge-pkg self recover", timeout=10)
            self.assertIn("refusing to retry", str(ctx.exception))
            with self.assertRaises(ToolError) as ctx:
                car._mktemp_stage()
            self.assertIn("refusing to retry", str(ctx.exception))
            self.assertEqual(transport.jumps, [None, None])

    def test_custom_jump_route_is_passed_to_ssh(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            config.pi_host = ""
            config.pi_user = ""
            config.car_ssh_routes = ("ops@bastion:2200",)
            transport = FakeTransport(self._handler())
            car = Car(config, transport, Evidence(config.evidence_dir))
            car.read("/etc/version.txt")
            self.assertTrue(transport.jumps)
            self.assertTrue(all(jump == "ops@bastion:2200"
                                for jump in transport.jumps))

    def test_ordered_routes_fail_over_on_connection_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            config.pi_host = ""
            config.pi_user = ""
            config.car_ssh_routes = ("ops@bastion:2200", None)
            transport = None

            def handler(kind, command, input_text, input_bytes):
                if transport.current_jump == "ops@bastion:2200":
                    return result(rc=255, err=(
                        "ssh: connect to host bastion port 2200: "
                        "Connection refused\n"))
                if command.startswith("readlink -f"):
                    return result(out=command.split()[2] + "\n")
                if command.startswith("head -c"):
                    return result(out=b"ok\n")
                return result(out="ok\n")

            transport = FakeTransport(handler)
            car = Car(config, transport, Evidence(config.evidence_dir))
            self.assertEqual(car.read("/etc/version.txt")["text"], "ok\n")
            self.assertEqual(transport.jumps[0], "ops@bastion:2200")
            self.assertTrue(all(jump is None for jump in transport.jumps[1:]))
            transport.jumps.clear()
            car.read("/etc/version.txt")
            self.assertTrue(transport.jumps)
            self.assertTrue(all(jump is None for jump in transport.jumps))

    def test_all_routes_connection_error_is_reported(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            config.pi_host = ""
            config.pi_user = ""
            config.car_ssh_routes = ("ops@bastion:2200", None)

            def handler(kind, command, input_text, input_bytes):
                return result(rc=255, err="ssh: connect to host x: Connection refused\n")

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.read("/etc/version.txt")
            self.assertIn("all configured routes", str(ctx.exception))

    def test_read_and_reject(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            self.assertEqual(car.read("/etc/version.txt")["text"], "hello\n")
            with self.assertRaises(ToolError):
                car.read("/etc/shadow")
            out = car.exec_readonly("uname -a")
            self.assertEqual(out["rc"], 0)

    def test_exec_resolves_attached_path_option(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")

            def handler(kind, command, input_text, input_bytes):
                if command.startswith("readlink -f"):
                    return result(out="/etc/shadow\n")
                return result()

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.exec_readonly("grep --file=/tmp/link /tmp/x")
            with self.assertRaises(ToolError):
                car.exec_readonly("grep -f/tmp/link /tmp/x")

    def test_prepare_refused_read_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("app_restart", {"app": "AppHomeScreen"})

    def test_prepare_and_apply_push(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            source = Path(tmp) / "hello.txt"
            source.write_text("hello", encoding="utf-8")
            transport = FakeTransport(self._handler())
            car = Car(config, transport, Evidence(config.evidence_dir))
            prepared = car.prepare(
                "push", {"local_paths": [str(source)], "dest": "/tmp/hello"})
            self.assertTrue(prepared["ok"])
            self.assertIn("confirm_token", prepared)
            self.assertIn(str(source), prepared["summary"])
            self.assertIn("sha256=", prepared["summary"])
            self.assertIn("label_smack=True", prepared["summary"])
            applied = car.apply(prepared["confirm_token"])
            self.assertTrue(applied["ok"])
            self.assertTrue(any(call[2] for call in transport.calls))
            self.assertTrue(any(
                "chsmack" in command and "/tmp/hello/hello.txt" in command
                for _, command, _ in transport.calls))

    def test_push_rejects_manager_state_member(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            source = Path(tmp) / "config.json"
            source.write_text("{}", encoding="utf-8")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("push", {"local_paths": [str(source)], "dest": "/rw_data/scourge"})

    def test_push_rejects_symlink_destination(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            source = Path(tmp) / "hello.txt"
            source.write_text("hello", encoding="utf-8")

            def handler(kind, command, input_text, input_bytes):
                if "readlink -f" in command:
                    return result(out="/rw_data/scourge\n")
                if "df -Pk" in command:
                    return result(out="/dev/mmcblk0p11 1000000 500000 500000 50% /rw_data\n")
                return result()

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("push", {"local_paths": [str(source)], "dest": "/tmp/link"})

    def test_push_rejects_existing_symlink_in_destination(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            source = Path(tmp) / "hello.txt"
            source.write_text("hello", encoding="utf-8")

            def handler(kind, command, input_text, input_bytes):
                if "readlink -f" in command:
                    return result(out=command.split()[2] + "\n")
                if "find " in command and "-type l" in command:
                    return result(out="/tmp/hello/link\n")
                if "df -Pk" in command:
                    return result(out="/dev/mmcblk0p11 1000000 500000 500000 50% /rw_data\n")
                return result()

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("push", {"local_paths": [str(source)], "dest": "/tmp/hello"})

    def test_push_rejects_symlink_member(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            link = Path(tmp) / "link"
            link.symlink_to("/rw_data/scourge")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("push", {"local_paths": [str(link)], "dest": "/tmp/hello"})

    def test_push_rejects_protected_member_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            source = Path(tmp) / "scourge"
            source.mkdir()
            (source / "config.json").write_text("{}", encoding="utf-8")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("push", {"local_paths": [str(source)], "dest": "/rw_data"})

    def test_make_tar_refuses_over_cap(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            config.max_pull_mb = 1
            car = Car(config, FakeTransport(self._handler()),
                      Evidence(config.evidence_dir))
            big = Path(tmp) / "big.bin"
            big.write_bytes(b"x" * (2 * 1024 * 1024))
            with self.assertRaises(ToolError) as ctx:
                car._make_tar([big])
            self.assertIn("cap", str(ctx.exception))

    def test_push_refuses_unscannable_destination(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            source = Path(tmp) / "hello.txt"
            source.write_text("hello", encoding="utf-8")

            def handler(kind, command, input_text, input_bytes):
                if "find " in command and "-type l" in command:
                    return result(rc=1, err="find broke\n")
                return self._handler()(kind, command, input_text, input_bytes)

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.prepare("push", {
                    "local_paths": [str(source)], "dest": "/tmp/hello"})
            self.assertIn("cannot scan", str(ctx.exception))

    def test_push_refuses_unknown_free_space(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            source = Path(tmp) / "hello.txt"
            source.write_text("hello", encoding="utf-8")

            def handler(kind, command, input_text, input_bytes):
                return result()

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("push", {"local_paths": [str(source)], "dest": "/tmp/x"})

    def test_inventory_requires_confirmation(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.inventory()
            out = car.inventory(confirm=True)
            self.assertIn("evidence", out)

    def test_app_restart_scope_and_running(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("app_restart", {"app": "systemd"})
            prepared = car.prepare("app_restart", {"app": "AppHomeScreen"})
            self.assertIn("24417", prepared["summary"])
            self.assertTrue(car.apply(prepared["confirm_token"])["ok"])

    def test_pkg_apply_requires_consent_fingerprint(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            bundle = Path(tmp) / "bundle"
            bundle.mkdir()

            def handler(kind, command, input_text, input_bytes):
                if "df -Pk /rw_data" in command:
                    return result(out="/dev/mmcblk0p11 1000000 500000 500000 50% /rw_data\n")
                if "plan" in command and "scourge-pkg" in command:
                    return result(out=json.dumps({"package": "demo", "warnings": []}))
                return result()

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {"bundle": str(bundle)})

    def test_pkg_apply_requires_hex_consent(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            bundle = Path(tmp) / "bundle"
            bundle.mkdir()

            def handler(kind, command, input_text, input_bytes):
                if "df -Pk /rw_data" in command:
                    return result(out="/dev/mmcblk0p11 1000000 500000 500000 50% /rw_data\n")
                if "plan" in command and "scourge-pkg" in command:
                    return result(out=json.dumps({
                        "package": "demo", "plan_id": "plan-demo",
                        "consent_fp": "g" * 64, "warnings": []}))
                return result()

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {"bundle": str(bundle)})

    def test_pkg_apply_requires_explicit_bundle(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {})
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {"bundle": "bundle"})

    def test_pkg_apply_strict_boolean(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            bundle = Path(tmp) / "bundle"
            bundle.mkdir()
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {
                    "bundle": str(bundle), "allow_unsigned": "false"})

    def test_prepare_pkg_apply_and_apply(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            bundle = Path(tmp) / "bundle"
            bundle.mkdir()
            (bundle / "manifest.json").write_text("{}", encoding="utf-8")
            transport = FakeTransport(self._handler())
            car = Car(config, transport, Evidence(config.evidence_dir))
            prepared = car.prepare("pkg_apply", {"bundle": str(bundle)})
            self.assertTrue(prepared["ok"])
            self.assertEqual(prepared["plan"]["package"], "demo")
            self.assertIn("consent", prepared["summary"])
            applied = car.apply(prepared["confirm_token"])
            self.assertTrue(applied["ok"])
            saw_apply = any(" apply " in command for _, command, _ in transport.calls)
            self.assertTrue(saw_apply)
            self.assertTrue(any("--consent-fp" in command for _, command, _ in transport.calls))

    def test_pkg_apply_accepts_warning_id(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            bundle = Path(tmp) / "bundle"
            bundle.mkdir()
            (bundle / "manifest.json").write_text("{}", encoding="utf-8")

            def handler(kind, command, input_text, input_bytes):
                if "plan" in command and "scourge-pkg" in command:
                    return result(out=json.dumps({
                        "package": "demo", "version": "1.0.0",
                        "plan_id": "plan-demo",
                        "consent_fp": "a" * 64,
                        "warnings": [{"code": "W1", "id": "w-1",
                                      "severity": "hard"}],
                    }))
                return self._handler()(kind, command, input_text, input_bytes)

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            prepared = car.prepare("pkg_apply", {
                "bundle": str(bundle), "accept_warnings": ["w-1"]})
            self.assertTrue(prepared["ok"])

    def test_pkg_apply_blocked_by_disk_pressure(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            bundle = Path(tmp) / "bundle"
            bundle.mkdir()

            def handler(kind, command, input_text, input_bytes):
                if "df -Pk /rw_data" in command:
                    return result(
                        out="/dev/mmcblk0p11 1200000 1199900 100 100% /rw_data\n")
                return result()

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {"bundle": str(bundle)})

    def test_pkg_apply_refuses_unknown_free_space(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            bundle = Path(tmp) / "bundle"
            bundle.mkdir()
            car = Car(config, FakeTransport(lambda *a: result()),
                      Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {"bundle": str(bundle)})

    def test_pull_file_and_size_gate(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            out = car.pull("/tmp/x")
            self.assertEqual(out["kind"], "file")
            self.assertGreater(out["bytes"], 0)

            def big(kind, command, input_text, input_bytes):
                if command.startswith("readlink -f"):
                    return result(out=command.split()[2] + "\n")
                if command.startswith("stat -c %s"):
                    return result(out=str(128 * 1024 * 1024) + "\n")
                if command.startswith("test -d"):
                    return result(out="FILE\n")
                return result()

            big_car = Car(config, FakeTransport(big), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                big_car.pull("/tmp/x")

    @staticmethod
    def _tar_bytes(member: str, data: bytes = b"", link: str = "") -> bytes:
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w") as archive:
            info = tarfile.TarInfo(member)
            info.size = len(data)
            if link:
                info.type = tarfile.SYMTYPE
                info.linkname = link
            archive.addfile(info, io.BytesIO(data) if data else None)
        return buffer.getvalue()

    def test_pull_directory_member_policy(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            state = {"tar": b""}

            def handler(kind, command, input_text, input_bytes):
                if command.startswith("test -d"):
                    return result(out="DIR\n")
                if command.startswith("du -sk"):
                    return result(out="1\t/log_data/dir\n")
                if command.startswith("tar -cf -"):
                    return result(out=state["tar"])
                return self._handler()(kind, command, input_text, input_bytes)

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            state["tar"] = self._tar_bytes("dir/file", b"hello")
            self.assertEqual(car.pull("/log_data/dir")["kind"], "dir")
            for member, data, link in (
                ("../evil", b"x", ""),
                ("dir/link", b"", "/etc"),
                ("rw_data/wifi/x", b"x", ""),
            ):
                state["tar"] = self._tar_bytes(member, data, link)
                with self.assertRaises(ToolError):
                    car.pull("/log_data/dir")

    def test_screenshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(self._handler()), Evidence(config.evidence_dir))
            image = car.screenshot()
            self.assertEqual(image["mimeType"], "image/png")
            self.assertTrue(image["data"])
            self.assertTrue(image["blank_suspected"])

    def test_exec_keeps_stdout_when_rc_is_nonzero(self):
        def handler(kind, command, input_text, input_bytes):
            if "systemctl status" in command:
                return result(rc=3, out="check-mount.service\n   Active: failed\n")
            return self._handler()(kind, command, input_text, input_bytes)

        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.exec_readonly("systemctl status check-mount.service --no-pager")
            self.assertIn("Active: failed", str(ctx.exception))

    def test_multiple_pinned_host_keys_are_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            transport = FakeTransport(
                self._handler(),
                fingerprints=["SHA256:test", "SHA256:other"])
            car = Car(config, transport, Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.verify_host_key(require=True)
            self.assertIn("multiple host keys", str(ctx.exception))

    def test_single_pinned_host_key_mismatch_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            transport = FakeTransport(
                self._handler(), fingerprints=["SHA256:other"])
            car = Car(config, transport, Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.verify_host_key(require=True)
            self.assertIn("host key mismatch", str(ctx.exception))

    def test_apply_is_refused_in_read_only_mode(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(self._handler()),
                      Evidence(config.evidence_dir))
            token = "00000000000000000000000000000000"
            with self.assertRaises(ToolError) as ctx:
                car.apply(token)
            self.assertIn("writes are disabled", str(ctx.exception))
            audit = (Path(tmp) / "evidence" / "mcp" / "audit.jsonl").read_text()
            self.assertIn("car.apply.denied", audit)
            self.assertIn("token_fp", audit)
            self.assertNotIn(token, audit)

    def test_screenshot_rejects_untrusted_mktemp_path(self):
        commands = []

        def handler(kind, command, input_text, input_bytes):
            commands.append(command)
            if command.startswith("mktemp -d"):
                return result(out="/tmp/scourge-mcp-x/../../../rw_data/scourge\n")
            return result()

        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.screenshot()
            self.assertIn("private car stage directory", str(ctx.exception))
            self.assertFalse(any("rm -rf" in command for command in commands))

    def test_screenshot_rejects_symlink_stage(self):
        commands = []

        def handler(kind, command, input_text, input_bytes):
            commands.append(command)
            if command.startswith("mktemp -d"):
                return result(out="/tmp/scourge-mcp-abc123def0\n")
            if "STAGE_OK" in command:
                return result(rc=1, out="NO\n")
            return result()

        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="read-only")
            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.screenshot()
            self.assertIn("not a real private directory", str(ctx.exception))
            self.assertFalse(any("cd " in command for command in commands))

    def test_audit_does_not_store_the_token(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="recovery")
            car = Car(config, FakeTransport(self._handler()),
                      Evidence(config.evidence_dir))
            prepared = car.prepare("pkg_healthcheck", {})
            token = prepared["confirm_token"]
            car.apply(token)
            audit = (Path(tmp) / "evidence" / "mcp" / "audit.jsonl").read_text()
            self.assertNotIn(token, audit)
            self.assertIn("token_fp", audit)

    def test_plan_warning_without_code_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            config.bundle_dir = Path(tmp) / "bundles"
            bundle = config.bundle_dir / "demo"
            bundle.mkdir(parents=True)
            (bundle / "manifest.json").write_text("{}", encoding="utf-8")

            def handler(kind, command, input_text, input_bytes):
                if "plan" in command and "scourge-pkg" in command:
                    return result(out=json.dumps({
                        "package": "demo", "version": "1.0.0",
                        "plan_id": "plan-demo",
                        "consent_fp": "a" * 64,
                        "warnings": [{"message": "odd"}],
                    }))
                return self._handler()(kind, command, input_text, input_bytes)

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.prepare("pkg_apply", {"bundle": str(bundle)})
            self.assertIn("no code/id", str(ctx.exception))

    def test_pkg_apply_refuses_symlink_member_before_staging(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            config.bundle_dir = Path(tmp) / "bundles"
            bundle = config.bundle_dir / "demo"
            bundle.mkdir(parents=True)
            (bundle / "manifest.json").write_text("{}", encoding="utf-8")
            (bundle / "link").symlink_to("/etc/passwd")
            commands = []

            def handler(kind, command, input_text, input_bytes):
                commands.append(command)
                return self._handler()(kind, command, input_text, input_bytes)

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {"bundle": str(bundle)})
            self.assertFalse(any(
                "mktemp -d /tmp/scourge-mcp-" in command for command in commands))

    def test_pkg_apply_rejects_symlink_stage(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            config.bundle_dir = Path(tmp) / "bundles"
            bundle = config.bundle_dir / "demo"
            bundle.mkdir(parents=True)
            (bundle / "manifest.json").write_text("{}", encoding="utf-8")
            commands = []

            def handler(kind, command, input_text, input_bytes):
                commands.append(command)
                if "STAGE_OK" in command:
                    return result(rc=1, out="NO\n")
                return self._handler()(kind, command, input_text, input_bytes)

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError) as ctx:
                car.prepare("pkg_apply", {"bundle": str(bundle)})
            self.assertIn("not a real private directory", str(ctx.exception))
            self.assertFalse(any(
                "tar -xf - -C" in command for command in commands))

    def test_pkg_apply_removes_stage_when_plan_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = self._config(tmp, mode="apply")
            config.bundle_dir = Path(tmp) / "bundles"
            bundle = config.bundle_dir / "demo"
            bundle.mkdir(parents=True)
            (bundle / "manifest.json").write_text("{}", encoding="utf-8")
            commands = []

            def handler(kind, command, input_text, input_bytes):
                commands.append(command)
                if " plan " in command and "scourge-pkg" in command:
                    return result(rc=1, err="plan exploded\n")
                return self._handler()(kind, command, input_text, input_bytes)

            car = Car(config, FakeTransport(handler), Evidence(config.evidence_dir))
            with self.assertRaises(ToolError):
                car.prepare("pkg_apply", {"bundle": str(bundle)})
            self.assertTrue(any(
                "rm -rf" in command and "scourge-mcp-abc123def0" in command
                for command in commands))


class VMTests(unittest.TestCase):
    def _vm(self, tmp: str, handler) -> VM:
        config = Config()
        config.bench_dir = Path(tmp) / "bench"
        config.repo_dir = Path(tmp) / "repo"
        config.evidence_dir = Path(tmp) / "evidence"
        config.bench_dir.mkdir(parents=True)
        (config.bench_dir / "tools").mkdir()
        (config.bench_dir / "tools" / "mcp_helper.py").write_text("")
        (config.repo_dir / "tools" / "vm").mkdir(parents=True)
        (config.repo_dir / "tools" / "vm" / "launch.py").write_text("")
        return VM(config, FakeTransport(handler), Evidence(config.evidence_dir))

    def test_status_and_power(self):
        def handler(kind, argv, input_text, input_bytes):
            if "status" in argv:
                return result(out=json.dumps({"qemu_pids": [], "sockets": {}}))
            if "power" in argv:
                return result(out=json.dumps({"ok": True, "already_running": False}))
            return result(out="{}")
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            self.assertFalse(vm.status()["running"])
            self.assertTrue(vm.power("stop", wait_ready=False)["ok"])
            with self.assertRaises(ToolError):
                vm.power("start", unece=2, wait_ready=False)

    def test_guardrails(self):
        def handler(kind, argv, input_text, input_bytes):
            if "seq" in argv:
                return result(out=json.dumps({
                    "ok": True, "results": [{"ok": True, "rc": 0}]}))
            return result()
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            self.assertTrue(vm.exec("uname -a")["ok"])
            with self.assertRaises(ToolError):
                vm.exec("cat /dev/kmsg")
            with self.assertRaises(ToolError):
                vm.exec("LayerManagerControl get scene")
            with self.assertRaises(ToolError):
                vm.sequence([{"op": "exec", "cmd": "cat /dev/kmsg"}])
            with self.assertRaises(ToolError):
                vm.exec('cat /dev/k"msg"')
            with self.assertRaises(ToolError):
                vm.exec('LayerManagerControl get "scene"')
            with self.assertRaises(ToolError):
                vm.exec("cat /dev/k${x}msg")
            with self.assertRaises(ToolError):
                vm.exec("LayerManagerControl g${x}et scene")
            with self.assertRaises(ToolError):
                vm.exec("cat /dev/./kmsg")
            with self.assertRaises(ToolError):
                vm.exec("cat /dev//kmsg")
            with self.assertRaises(ToolError):
                vm.exec("cat /dev/k$(printf m)sg")
            with self.assertRaises(ToolError):
                vm.exec("cat /dev/k{m,}sg")
            with self.assertRaises(ToolError):
                vm.exec("LayerManagerContro{l,} get scene")

    def test_push_rejects_traversal(self):
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, lambda *a: result())
            with self.assertRaises(ToolError):
                vm.push(["/tmp/x"], "/tmp/../app")
            with self.assertRaises(ToolError):
                vm.push(["/tmp/x"], "/rw_data/../etc")

    def test_pull_rejects_repository_destination(self):
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, lambda *a: result())
            with self.assertRaises(ToolError):
                vm.pull(["/tmp/x"], str(vm.config.repo_dir / "out"))
            with self.assertRaises(ToolError):
                vm.pull(["/tmp/x"], "relative")
            ok = vm.pull(["/tmp/x"], str(vm.config.evidence_dir / "pulled"))
            self.assertTrue(ok["ok"])

    def test_policy_run_guards_cmd(self):
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, lambda *a: result())
            with self.assertRaises(ToolError):
                vm.policy_run(command="cat /dev/kmsg")

    def test_check_run_rejects_traversal(self):
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, lambda *a: result())
            with self.assertRaises(ToolError):
                vm.policy_check_run("../../etc/passwd")
            with self.assertRaises(ToolError):
                vm.policy_check_run("/etc/passwd")

    def test_screenshot(self):
        image = {"data": base64.b64encode(b"fake").decode(), "mimeType": "image/jpeg",
                 "width": 1920, "height": 720, "bytes": 4}

        def handler(kind, argv, input_text, input_bytes):
            if "shot" in argv:
                return result(out=json.dumps(image))
            return result(out="{}")
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            self.assertEqual(vm.screenshot()["width"], 1920)

    def test_policy_run(self):
        def handler(kind, argv, input_text, input_bytes):
            if "doctor" in argv:
                return result(out="doctor ok")
            if "check-run" in argv:
                return result(out="checks ok")
            if "run" in argv:
                run_dir = Path(tmp_run)
                run_dir.mkdir(parents=True, exist_ok=True)
                (run_dir / "result.json").write_text(
                    json.dumps({"verdict": "PASS", "checks": {"boot": True}}))
                return result(out=f"run: {run_dir}\nverdict PASS\n")
            if "list" in argv:
                return result(out="run 1 PASS")
            return result()
        with tempfile.TemporaryDirectory() as tmp:
            global tmp_run
            tmp_run = str(Path(tmp) / "repo" / "tools" / "vm" / "runs" / "run-1")
            vm = self._vm(tmp, handler)
            out = vm.policy_run(scenario="boot")
            self.assertEqual(out["verdict"], "PASS")
            self.assertEqual(out["profile"], "conformance")
            self.assertEqual(out["run_dir"], tmp_run)
            self.assertEqual(vm.policy_check_run("1797090000000000000"), "checks ok")
            self.assertIn("PASS", vm.policy_runs())

    def test_policy_run_refuses_run_dir_outside_runs_root(self):
        def handler(kind, argv, input_text, input_bytes):
            if "run" in argv:
                return result(out="run: /tmp/elsewhere\n")
            return result()
        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            out = vm.policy_run(scenario="boot")
            self.assertIsNone(out["run_dir"])
            self.assertIn("outside tools/vm/runs", out["run_dir_error"])

    def test_sequence_normalizes_step_fields(self):
        captured = {}

        def handler(kind, argv, input_text, input_bytes):
            if "seq" in argv:
                captured["steps"] = json.loads(input_text)
                return result(out=json.dumps({"ok": True, "results": []}))
            return result()

        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            vm.sequence([
                {"op": "hwkey", "key": "map"},
                {"op": "wait", "seconds": 1.5},
            ])
            steps = captured["steps"]
            self.assertEqual(steps[0]["name"], "map")
            self.assertNotIn("key", steps[0])
            self.assertEqual(steps[1]["ms"], 1500)
            self.assertNotIn("seconds", steps[1])
            with self.assertRaises(ToolError):
                vm.sequence([{"op": "reboot"}])
            with self.assertRaises(ToolError):
                vm.sequence([{"op": "hwkey"}])
            with self.assertRaises(ToolError):
                vm.sequence([{"op": "tap", "x": 1}])
            with self.assertRaises(ToolError):
                vm.sequence([{"op": "hwkey", "name": "home", "long": "false"}])
            with self.assertRaises(ToolError):
                vm.sequence([{"op": "shot", "grid": "false"}])

    def test_helper_traceback_is_collapsed(self):
        def handler(kind, argv, input_text, input_bytes):
            if "seq" in argv:
                return result(rc=1, err=(
                    "Traceback (most recent call last):\n"
                    '  File "/srv/bench/tools/mcp_helper.py", line 1\n'
                    "KeyError: 'name'\n"))
            return result()

        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            with self.assertRaises(ToolError) as ctx:
                vm.sequence([{"op": "wait", "ms": 1}])
            message = str(ctx.exception)
            self.assertNotIn('File "', message)
            self.assertIn("KeyError", message)
            self.assertIn("step fields", message)

    def test_sequence_redacts_secret_text(self):
        def handler(kind, argv, input_text, input_bytes):
            if "seq" in argv:
                return result(out=json.dumps({
                    "ok": True,
                    "results": [{"ok": True, "stdout": "password=hunter2\n"}],
                }))
            return result()

        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            out = vm.sequence([{"op": "wait", "ms": 1}])
            self.assertNotIn("hunter2", json.dumps(out))
            self.assertIn("<redacted>", json.dumps(out))

    def test_pull_scan_refuses_escaping_symlink(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "pull"
            root.mkdir()
            (root / "ok").write_text("x", encoding="utf-8")
            (root / "evil").symlink_to("/etc/passwd")
            self.assertEqual(VM._scan_pulled(root), ["evil"])

    def test_push_refuses_guest_symlink(self):
        def handler(kind, argv, input_text, input_bytes):
            if "seq" in argv:
                return result(out=json.dumps({
                    "ok": True,
                    "results": [{"ok": True, "stdout": "/app/share\n"}],
                }))
            return result()

        with tempfile.TemporaryDirectory() as tmp:
            vm = self._vm(tmp, handler)
            local = Path(tmp) / "x"
            local.write_text("x", encoding="utf-8")
            with self.assertRaises(ToolError) as ctx:
                vm.push([str(local)], "/tmp/link")
            self.assertIn("resolves", str(ctx.exception))


class ServerTests(unittest.TestCase):
    def test_initialize_list_and_call(self):
        class FakeVM:
            def status(self):
                return {"backend": "bench", "running": False}

            def policy_doctor(self):
                return "ok"

        class FakeCar:
            def status(self):
                return {"ok": True, "car": {"version": "x"}}

        with tempfile.TemporaryDirectory() as tmp:
            config = Config()
            config.evidence_dir = Path(tmp)
            runtime = {
                "config": config,
                "evidence": Evidence(config.evidence_dir),
                "vm": FakeVM(),
                "car": FakeCar(),
            }
            init = scourge_mcp.handle_request(
                runtime, {"jsonrpc": "2.0", "id": 1, "method": "initialize",
                          "params": {"protocolVersion": "2024-11-05"}})
            self.assertEqual(init["result"]["serverInfo"]["name"], "scourge")
            listing = scourge_mcp.handle_request(
                runtime, {"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
            names = {tool["name"] for tool in listing["result"]["tools"]}
            self.assertIn("scourge_status", names)
            self.assertIn("car_apply", names)
            self.assertIn("scourge_run", names)
            call = scourge_mcp.handle_request(
                runtime, {"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                          "params": {"name": "scourge_status", "arguments": {}}})
            self.assertIn("content", call["result"])
            self.assertIn("bench", call["result"]["content"][0]["text"])

    def test_vm_start_rejects_string_booleans(self):
        class FakeVM:
            def power(self, action, **kwargs):
                return {"ok": True, "action": action}

        runtime = {"config": Config(), "evidence": Evidence(Path("/tmp")),
                   "vm": FakeVM(), "car": None}
        out = scourge_mcp.handle_request(
            runtime, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": "vm_start",
                                 "arguments": {"fresh": "false"}}})
        text = out["result"]["content"][0]["text"]
        self.assertIn("JSON boolean", text)

    def test_invalid_request_shape(self):
        runtime = {"config": Config(), "evidence": Evidence(Path("/tmp")),
                   "vm": None, "car": None}
        out = scourge_mcp.handle_request(runtime, [])
        self.assertEqual(out["error"]["code"], -32600)
        out = scourge_mcp.handle_request(
            runtime, {"jsonrpc": "2.0", "id": 1, "method": "tools/list",
                      "params": []})
        self.assertEqual(out["error"]["code"], -32602)
        out = scourge_mcp.handle_request(
            runtime, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": [], "arguments": {}}})
        self.assertEqual(out["error"]["code"], -32602)

    def test_unknown_tool(self):
        runtime = {"config": Config(), "evidence": Evidence(Path("/tmp")),
                   "vm": None, "car": None}
        out = scourge_mcp.handle_request(
            runtime, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": "nope", "arguments": {}}})
        self.assertEqual(out["error"]["code"], -32601)


if __name__ == "__main__":
    unittest.main()
