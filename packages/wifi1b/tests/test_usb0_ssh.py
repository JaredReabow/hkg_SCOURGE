#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Compile and run the Orange Pi usb0 SSH lifecycle fixture."""
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]

with tempfile.TemporaryDirectory(prefix="wifi1b-usb0-", dir="/tmp/opencode") as d:
    tmp = Path(d)
    app = tmp / "app"
    (app / "bin").mkdir(parents=True)
    fake_c = tmp / "fake.c"
    # The daemon may invoke the multi-call binary as
    # `dropbearmulti dropbearkey ...` or `dropbearmulti dropbear ...`, so the
    # fake must handle both applets instead of sleeping on key generation.
    fake_c.write_text(
        "#include <fcntl.h>\n"
        "#include <stdio.h>\n"
        "#include <string.h>\n"
        "#include <unistd.h>\n"
        f'#define APP_DIR "{app}"\n'
        "static void note(const char *name) {\n"
        "    char path[512];\n"
        "    snprintf(path, sizeof(path), \"%s/bin/dropbear_calls\", APP_DIR);\n"
        "    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0644);\n"
        "    if (fd >= 0) {\n"
        "        write(fd, name, strlen(name));\n"
        "        write(fd, \"\\n\", 1);\n"
        "        close(fd);\n"
        "    }\n"
        "}\n"
        "int main(int argc, char **argv) {\n"
        "    if (argc > 1 && strcmp(argv[1], \"dropbearkey\") == 0) {\n"
        "        note(\"dropbearkey\");\n"
        "        for (int i = 2; i + 1 < argc; i++)\n"
        "            if (strcmp(argv[i], \"-f\") == 0) {\n"
        "                int fd = open(argv[i + 1], O_WRONLY | O_CREAT | O_TRUNC, 0600);\n"
        "                if (fd >= 0) close(fd);\n"
        "            }\n"
        "        return 0;\n"
        "    }\n"
        "    if (argc > 1 && strcmp(argv[1], \"dropbear\") == 0) note(\"dropbear\");\n"
        "    for (;;) sleep(60);\n"
        "}\n")
    subprocess.run(["gcc", "-O2", "-static", "-o",
                    str(app / "bin/dropbearmulti"), str(fake_c)],
                   check=True, timeout=60)

    test = tmp / "test_usb0_ssh"
    subprocess.run([
        "gcc", "-O2", "-Wall", "-Wextra", "-Werror",
        "-Wno-unused-parameter", "-Wno-format-truncation",
        "-Wno-unused-function", "-Wno-unused-variable",
        "-Wno-unused-but-set-variable", "-DWIFI_TEST",
        f'-DAPP_DIR="{app}"',
        f'-DRADIO_OWNER_PATH="{tmp / "radio"}"',
        f'-DWIFI1B_USB0_SYSFS="{tmp / "usb0"}"',
        f'-DUSB0_RULE_PATH="{tmp / "99-opi-usb0.rules"}"',
        '-DWIFI_BUILD_ID="test"', "-static", "-o", str(test),
        str(ROOT / "tests/test_usb0_ssh.c")], check=True, timeout=90)
    subprocess.run([str(test)], check=True, timeout=30)

    calls = (app / "bin/dropbear_calls").read_text(encoding="utf-8").splitlines()
    assert "dropbearkey" in calls, calls
    assert "dropbear" in calls, calls
    assert (app / "ssh/dropbear_ed25519_host_key").is_file()
    assert (app / "ssh/dropbear_rsa_host_key").is_file()

    helper = app / "bin/opi-usb0-up.sh"
    rule = tmp / "99-opi-usb0.rules"
    assert helper.is_file(), helper
    text = helper.read_text()
    assert "10.55.0.2" in text and "255.255.255.0" in text
    assert "route del default" in text
    assert "WIFI1B_USB0_SSH" in text
    assert "route add default" not in text
    assert rule.is_file()
    assert 'KERNEL=="usb0"' in rule.read_text()

print("PASS: USB SSH is ensured in WiFi client mode, under a foreign radio owner, and when WiFi is off")
