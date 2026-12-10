# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

from __future__ import annotations

import base64
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from tests.test_package_result import valid_result

VM = Path(__file__).resolve().parents[1]
EXTRACT = VM / 'fidelity' / 'extract-package-runs.py'
PROBE = VM / 'probes' / 'package-manager-lifecycle.sh'
SCENARIOS = VM / 'toolsroot' / 'scenarios.sh'


def document(case: str, *, inverse: bool = False) -> dict:
    data = valid_result()
    data['case'] = case
    if inverse:
        data['plan']['remove'] = True
        data['receipt'] = {
            'id': 'battery',
            'provenance': 'legacy-adopted',
            'migration_id': 'battery',
            'trust': 'manager',
        }
    return data


def encoded(data: dict) -> str:
    return base64.b64encode(
        (json.dumps(data, indent=2) + '\n').encode()).decode()


def serial_line(case: str, payload: str) -> str:
    return f'P32_SIDECAR_B64 {case} {payload}'


class PackageRunExtractionTests(unittest.TestCase):
    def run_helper(self, serial: Path, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, '-B', str(EXTRACT), str(serial), *args],
            cwd=VM, text=True, capture_output=True, timeout=60, check=False,
        )

    def test_extracts_and_validates_both_cases(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            serial.write_text(
                'noise\n'
                + serial_line('migrate-battery-synthetic',
                              encoded(document('migrate-battery-synthetic')))
                + '\r\n'
                + serial_line('inverse-battery-synthetic',
                              encoded(document('inverse-battery-synthetic',
                                               inverse=True)))
                + '\r\nHARNESS_CHECK pm-lifecycle-done PASS\r\n',
                errors='replace')
            result = self.run_helper(
                serial, '--output-dir', str(root), '--json',
                '--require', 'migrate-battery-synthetic',
                '--require', 'inverse-battery-synthetic')
            self.assertEqual(result.returncode, 0, result.stderr)
            summary = json.loads(result.stdout)
            self.assertTrue(summary['ok'])
            self.assertEqual(len(summary['extracted']), 2)
            for entry in summary['extracted']:
                self.assertTrue(entry['ok'], entry['problems'])
                self.assertFalse(entry['car_validated'])
                self.assertTrue(Path(entry['path']).is_file())
            self.assertEqual(summary['missing'], [])

    def test_rejects_an_invalid_sidecar_without_writing_it(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            case = 'migrate-battery-synthetic'
            bad = document(case)
            bad['car_validated'] = True
            serial.write_text(serial_line(case, encoded(bad)) + '\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertFalse(summary['ok'])
            self.assertIn('car_validated must be false',
                          '\n'.join(summary['extracted'][0]['problems']))
            self.assertFalse((root / f'package-result-{case}.json').exists())

    def test_rejects_a_marker_document_case_mismatch(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            marker_case = 'migrate-battery-synthetic'
            doc_case = 'other-battery-synthetic'
            serial.write_text(serial_line(marker_case,
                                          encoded(document(doc_case))) + '\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertIn('does not match marker case',
                          '\n'.join(summary['extracted'][0]['problems']))
            self.assertFalse((root / f'package-result-{marker_case}.json').exists())

    def test_rejects_invalid_base64(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            case = 'migrate-battery-synthetic'
            serial.write_text(serial_line(case, '!!!!') + '\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertTrue(any('not valid base64' in problem
                                for problem in summary['problems']))
            self.assertFalse((root / f'package-result-{case}.json').exists())

    def test_rejects_invalid_json_without_writing_it(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            case = 'migrate-battery-synthetic'
            payload = base64.b64encode(b'{not json').decode()
            serial.write_text(serial_line(case, payload) + '\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertIn('invalid JSON', '\n'.join(
                summary['extracted'][0]['problems']))
            self.assertFalse((root / f'package-result-{case}.json').exists())

    def test_rejects_an_unsafe_case_name(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            serial.write_text(serial_line(
                '../escape',
                encoded(document('migrate-battery-synthetic'))) + '\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertTrue(any('unsafe sidecar case' in problem
                                for problem in summary['problems']))
            self.assertEqual(summary['extracted'], [])

    def test_reports_a_missing_required_case(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            serial.write_text(serial_line(
                'migrate-battery-synthetic',
                encoded(document('migrate-battery-synthetic'))) + '\n')
            result = self.run_helper(
                serial, '--output-dir', str(root), '--json',
                '--require', 'migrate-battery-synthetic',
                '--require', 'inverse-battery-synthetic')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertEqual(summary['missing'], ['inverse-battery-synthetic'])

    def test_rejects_a_duplicate_case(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            line = serial_line('migrate-battery-synthetic',
                               encoded(document('migrate-battery-synthetic')))
            serial.write_text(line + '\n' + line + '\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertTrue(any('duplicate sidecar case' in problem
                                for problem in summary['problems']))

    def test_joins_a_wrapped_console_line(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            payload = encoded(document('migrate-battery-synthetic'))
            wrapped = [payload[i:i + 76] for i in range(0, len(payload), 76)]
            serial.write_text(
                serial_line('migrate-battery-synthetic', wrapped[0]) + '\n'
                + '\n'.join(wrapped[1:]) + '\n'
                + 'HARNESS_CHECK pm-lifecycle-done PASS\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 0, result.stderr)
            summary = json.loads(result.stdout)
            self.assertTrue(summary['ok'], summary)

    def test_replaces_a_symlink_instead_of_following_it(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            out = root / 'out'
            out.mkdir()
            canary = root / 'canary.txt'
            canary.write_text('do not clobber\n')
            case = 'migrate-battery-synthetic'
            link = out / f'package-result-{case}.json'
            link.symlink_to(canary)
            serial = root / 'serial.log'
            serial.write_text(serial_line(
                case, encoded(document(case))) + '\n')
            result = self.run_helper(serial, '--output-dir', str(out), '--json')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(canary.read_text(), 'do not clobber\n')
            self.assertFalse(link.is_symlink())
            self.assertEqual(json.loads(link.read_text())['case'], case)

    def test_no_marker_is_an_error_even_without_require(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            serial = root / 'serial.log'
            serial.write_text('HARNESS_CHECK pm-lifecycle-done PASS\n')
            result = self.run_helper(serial, '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertFalse(summary['ok'])
            self.assertEqual(summary['extracted'], [])
            self.assertTrue(any('no P32_SIDECAR_B64 sidecars found' in problem
                                for problem in summary['problems']))

    def test_missing_serial_is_an_error(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-sidecar-') as tmp:
            root = Path(tmp)
            result = self.run_helper(root / 'absent.log',
                                     '--output-dir', str(root), '--json')
            self.assertEqual(result.returncode, 1)
            summary = json.loads(result.stdout)
            self.assertFalse(summary['ok'])
            self.assertTrue(any('cannot read' in problem
                                for problem in summary['problems']))


class SidecarProbeContractTests(unittest.TestCase):
    """The probe's warning files, env defaults and emission order."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.probe = PROBE.read_text()
        cls.scenarios = SCENARIOS.read_text()

    def test_writer_reads_the_accepted_warning_files_the_loops_write(self) -> None:
        self.assertIn('sidecar_warnings_json /tmp/pm-migrate-accepted.txt',
                      self.probe)
        self.assertIn('sidecar_warnings_json /tmp/pm-inverse-accepted.txt',
                      self.probe)
        self.assertNotIn('$SIDECAR_DIR/migrate-accepted.txt', self.probe)
        self.assertNotIn('$SIDECAR_DIR/inverse-accepted.txt', self.probe)

    def test_missing_accepted_warning_file_is_a_hard_failure(self) -> None:
        start = self.probe.index('sidecar_warnings_json() {')
        end = self.probe.index('\n}\n', start) + 3
        body = self.probe[start:end]
        self.assertIn('[ -f "$1" ] || return 1', body)
        self.assertNotIn('[ -f "$1" ] || return 0', body)

    def test_profile_mode_defaults_and_port_probe(self) -> None:
        self.assertIn('PROFILE=${SCOURGE_LIFECYCLE_PROFILE:-research}',
                      self.probe)
        self.assertIn('MODE=${SCOURGE_LIFECYCLE_MODE:-vendor}', self.probe)
        self.assertIn('/proc/net/tcp', self.probe)
        self.assertIn('/proc/net/tcp6', self.probe)
        self.assertIn('"1F98"', self.probe)
        self.assertIn('SCOURGE_LIFECYCLE_PROFILE=${HARNESS_PROFILE:-research}',
                      self.scenarios)

    def test_restore_check_keeps_the_sidecar_mode_variable_intact(self) -> None:
        # `MODE` is the sidecar's vendor mode; the fixture's file mode must use
        # its own name or pm-restore overwrites it with 644 before the writer.
        self.assertIn('\nRESTORE_MODE=$(cat "$TESTS/pre.mode"', self.probe)
        self.assertNotIn('\nMODE=$(cat "$TESTS/pre.mode"', self.probe)

    def test_both_documents_encode_before_any_sidecar_line(self) -> None:
        migrate = self.probe.index('MIGRATE_B64=')
        inverse = self.probe.index('INVERSE_B64=')
        first_emit = self.probe.index('echo "P32_SIDECAR_B64')
        self.assertLess(migrate, first_emit)
        self.assertLess(inverse, first_emit)
        self.assertNotIn('sidecar_emit', self.probe)

    def test_sidecar_writes_are_fail_closed(self) -> None:
        self.assertIn('<<EOF || abort pm-inverse sidecar-write-migrate',
                      self.probe)
        self.assertIn('<<EOF || abort pm-inverse sidecar-write-inverse',
                      self.probe)


if __name__ == '__main__':
    unittest.main()
