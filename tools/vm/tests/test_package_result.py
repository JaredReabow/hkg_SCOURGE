# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

from __future__ import annotations

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from harness.package_result import (CHECK_STATES, REQUIRED_FIELDS,
                                    RESULT_VALUES, check_package_result,
                                    load_package_result,
                                    validate_package_result)

VM = Path(__file__).resolve().parents[1]
CHECKER = VM / 'fidelity' / 'check-package-run.py'

INSTALLED = '/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/Tile.qml'
HOST_QML = '/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml'


def valid_result() -> dict:
    """One synthetic PASS document; no OEM bytes, no owner data."""
    return {
        'schema': 1,
        'case': 'migrate-battery-synthetic',
        'mode': 'vendor',
        'profile': 'conformance',
        'car_validated': False,
        'package': {
            'id': 'battery',
            'version': '1.0.1',
            'manifest_sha256': 'a1' * 32,
        },
        'catalog': {
            'sha256': 'b2' * 32,
            'key_id': None,
            'set_id': 'synthetic-set',
            'signed': False,
        },
        'plan': {
            'plan_id': 'plan-synthetic-1',
            'consent_fp': 'c3' * 32,
            'warnings': ['bundle.unsigned'],
            'remove': False,
        },
        'receipt': {
            'id': 'battery',
            'provenance': 'manager',
            'migration_id': None,
            'trust': 'unsigned',
        },
        'hashes': {
            'installed': {INSTALLED: 'd4' * 32},
            'legacy_restored': {HOST_QML: 'e5' * 32},
            'expected': {INSTALLED: 'd4' * 32},
        },
        'service': {
            'unit': 'battery-daemon.service',
            'enabled': True,
            'active': True,
            'port_8088': True,
        },
        'host_qml': {
            'path': HOST_QML,
            'sha256': 'f6' * 32,
            'restore_sha256': 'e5' * 32,
        },
        'result': 'PASS',
        'checks': {'pm-plan': 'PASS', 'pm-install': 'PASS'},
        'errors': [],
    }


class PackageResultContractTests(unittest.TestCase):
    def test_valid_result_passes(self) -> None:
        self.assertEqual(validate_package_result(valid_result()), [])
        self.assertTrue(check_package_result(valid_result())['ok'])

    def test_every_required_field_is_reported_missing(self) -> None:
        for field in REQUIRED_FIELDS:
            data = valid_result()
            data.pop(field)
            problems = '\n'.join(validate_package_result(data))
            self.assertIn('missing fields', problems, field)
            self.assertIn(field, problems, field)

    def test_non_object_is_rejected(self) -> None:
        self.assertIn('JSON object', '\n'.join(validate_package_result([])))

    def test_car_validated_must_be_exactly_false(self) -> None:
        for value in (True, 'false', 0, None):
            data = valid_result()
            data['car_validated'] = value
            self.assertIn('car_validated must be false',
                          '\n'.join(validate_package_result(data)), value)
        data = valid_result()
        data.pop('car_validated')
        self.assertIn('car_validated', '\n'.join(validate_package_result(data)))

    def test_schema_and_identity_fields(self) -> None:
        for field, value in (('schema', 2), ('schema', '1'), ('case', 'has space'),
                             ('mode', 'mode-v'), ('profile', 'staging')):
            data = valid_result()
            data[field] = value
            self.assertIn(field, '\n'.join(validate_package_result(data)), value)

    def test_catalog_is_unsigned_and_content_pinned(self) -> None:
        for field, value in (('signed', True), ('key_id', 'owner-2026'),
                             ('sha256', 'not-a-digest'), ('sha256', 'AB' * 32)):
            data = valid_result()
            data['catalog'][field] = value
            joined = '\n'.join(validate_package_result(data))
            self.assertIn('catalog', joined, value)
        data = valid_result()
        data['plan']['warnings'] = 'bundle.unsigned'
        self.assertIn('plan.warnings', '\n'.join(validate_package_result(data)))

    def test_result_verdict_definitions(self) -> None:
        data = valid_result()
        data['checks']['pm-install'] = 'FAIL'
        joined = '\n'.join(validate_package_result(data))
        self.assertIn('PASS contradicts failed checks', joined)
        data['result'] = 'FAIL'
        self.assertEqual(validate_package_result(data), [])

        data = valid_result()
        data['checks']['pm-install'] = 'BLOCKED'
        self.assertIn('contradicts blocked/skipped checks',
                      '\n'.join(validate_package_result(data)))
        data['result'] = 'BLOCKED'
        self.assertEqual(validate_package_result(data), [])
        data['checks']['pm-install'] = 'FAIL'
        self.assertIn('BLOCKED contradicts failed checks',
                      '\n'.join(validate_package_result(data)))

        data = valid_result()
        data['errors'] = ['installer refused the plan']
        self.assertIn('PASS must not carry errors',
                      '\n'.join(validate_package_result(data)))
        data['result'] = 'FAIL'
        self.assertEqual(validate_package_result(data), [])
        data['result'] = 'BLOCKED'
        self.assertEqual(validate_package_result(data), [])

        data = valid_result()
        data['result'] = 'FAIL'
        self.assertIn('FAIL requires a failed check or an error',
                      '\n'.join(validate_package_result(data)))
        data['result'] = 'BLOCKED'
        self.assertIn('BLOCKED requires a blocked/skipped check or an error',
                      '\n'.join(validate_package_result(data)))

        for value in ('OK', 'DRY-RUN', 'pass', None):
            data = valid_result()
            data['result'] = value
            self.assertIn('result must be one of',
                          '\n'.join(validate_package_result(data)), value)
        self.assertEqual(RESULT_VALUES, ('PASS', 'BLOCKED', 'FAIL'))
        self.assertIn('SKIP', CHECK_STATES)

    def test_check_entries(self) -> None:
        data = valid_result()
        data['checks'] = {}
        self.assertIn('checks must be a non-empty object',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['checks']['pm plan'] = 'PASS'
        self.assertIn('not a safe check name',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['checks']['pm-plan'] = 'OK'
        self.assertIn('checks.pm-plan must be one of',
                      '\n'.join(validate_package_result(data)))

    def test_hash_mismatch_is_rejected(self) -> None:
        data = valid_result()
        data['hashes']['expected'][INSTALLED] = '0' * 64
        self.assertIn('hash mismatch', '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['host_qml']['restore_sha256'] = '0' * 64
        self.assertIn('restore_sha256 does not match',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['hashes']['installed']['manifest.json'] = '9' * 64
        self.assertIn('package.manifest_sha256 does not match',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['hashes']['installed'][INSTALLED] = 'not-a-digest'
        self.assertIn('must be a SHA-256 hex digest',
                      '\n'.join(validate_package_result(data)))

    def test_receipt_and_service_contract(self) -> None:
        for value in ('signed:owner-2026', 'authorised'):
            data = valid_result()
            data['receipt']['trust'] = value
            self.assertIn('receipt.trust', '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['receipt']['provenance'] = 'homebrew'
        self.assertIn('provenance', '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['receipt']['migration_id'] = 7
        self.assertIn('receipt.migration_id',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['service']['active'] = 'yes'
        self.assertIn('service.active must be boolean',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['host_qml']['path'] = 'relative/path.qml'
        self.assertIn('absolute guest path',
                      '\n'.join(validate_package_result(data)))

    def test_receipt_trust_is_required_for_manager_and_migration(self) -> None:
        for provenance in ('manager', 'migration'):
            for drop in ('missing', 'null'):
                data = valid_result()
                data['receipt']['provenance'] = provenance
                if drop == 'missing':
                    del data['receipt']['trust']
                else:
                    data['receipt']['trust'] = None
                self.assertIn('receipt.trust is required',
                              '\n'.join(validate_package_result(data)),
                              (provenance, drop))
        for provenance in ('legacy-adopted', 'image-baked'):
            data = valid_result()
            data['receipt']['provenance'] = provenance
            del data['receipt']['trust']
            self.assertEqual(validate_package_result(data), [], provenance)
        # A recorded decision is still validated for the required provenances.
        data = valid_result()
        data['receipt']['trust'] = 'authorised'
        self.assertIn('receipt.trust must be one of',
                      '\n'.join(validate_package_result(data)))

    def test_absolute_host_paths_are_rejected(self) -> None:
        for value in ('/home/car/work/vm/run', '~/bench/result.json',
                      '/Users/car/run', '/tmp/opencode/worktree/x',
                      '/mnt/shares/backing.qcow2'):
            data = valid_result()
            data['plan']['warnings'] = [f'plan built from {value}']
            self.assertIn('absolute host path',
                          '\n'.join(validate_package_result(data)), value)
        data = valid_result()
        data['host_qml']['path'] = '/home/car/run/Advanced.qml'
        self.assertIn('absolute host path',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['hashes']['installed'] = {'/home/car/run/Tile.qml': 'd4' * 32}
        self.assertIn('key is an absolute host path',
                      '\n'.join(validate_package_result(data)))
        # Guest paths stay legal.
        data = valid_result()
        data['plan']['warnings'] = ['/rw_data/battery/backup ok',
                                    '/etc/systemd/system/battery-daemon.service']
        self.assertEqual(validate_package_result(data), [])

    def test_host_paths_are_matched_after_delimiters(self) -> None:
        forms = {
            'start': '/home/car/run/x',
            'space': 'plan built from /home/car/run/x',
            'assignment': 'artifact=/home/car/run/x',
            'colon': 'from:/home/car/run/x',
            'double quote': '("/home/car/run/x")',
            'single quote': "('/home/car/run/x')",
            'newline': 'first line\n/home/car/run/x',
            'comma': 'sources,/home/car/run/x',
            'semicolon': 'first;/home/car/run/x',
            'pipe': 'cat listing |/home/car/run/x',
        }
        for name, value in forms.items():
            data = valid_result()
            data['plan']['warnings'] = [value]
            self.assertIn('absolute host path',
                          '\n'.join(validate_package_result(data)), name)
        # A delimited guest path and a URL path stay legal.
        data = valid_result()
        data['plan']['warnings'] = ['artifact=/rw_data/scourge/run',
                                    'share=tools/vm/run',
                                    'see https://example.com/app/run']
        self.assertEqual(validate_package_result(data), [])

    def test_secret_and_oem_material_are_rejected(self) -> None:
        data = valid_result()
        data['plan']['seed_hex'] = '11' * 32
        self.assertIn('secret material', '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['errors'] = ['SCOURGE_SIGNING_KEY was set in the environment']
        self.assertIn('secret/OEM material',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['errors'] = ['-----BEGIN ' + 'PRIVATE KEY-----\nAAAA\n']
        self.assertIn('secret/OEM material',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['errors'] = ['import QtQuick 2.4\nRectangle { }']
        self.assertIn('secret/OEM material',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['plan']['warnings'] = ['x' * 5000]
        self.assertIn('oversized string blob',
                      '\n'.join(validate_package_result(data)))

    def test_secret_keys_are_checked_on_container_values(self) -> None:
        # An empty object has no leaf, so only the key walk can refuse it.
        data = valid_result()
        data['plan']['seed'] = {}
        self.assertIn('plan.seed must not carry secret material',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['plan']['private_key'] = {'blob': 'x'}
        self.assertIn('plan.private_key must not carry secret material',
                      '\n'.join(validate_package_result(data)))
        # The key walk reaches mapping keys inside lists and nested objects.
        data = valid_result()
        data['plan']['notes'] = [{'api_key': 'x'}]
        self.assertIn('plan.notes[0].api_key must not carry secret material',
                      '\n'.join(validate_package_result(data)))
        data = valid_result()
        data['hashes']['legacy_restored'] = {'/rw_data/x': 'e5' * 32}
        data['service']['trust_store'] = {'path': '/etc/trust'}
        self.assertIn('service.trust_store must not carry secret material',
                      '\n'.join(validate_package_result(data)))

    def test_load_reports_unreadable_files(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-package-result-') as tmp:
            data, validation = load_package_result(Path(tmp) / 'missing.json')
            self.assertIsNone(data)
            self.assertFalse(validation['ok'])
            broken = Path(tmp) / 'broken.json'
            broken.write_text('{not json')
            data, validation = load_package_result(broken)
            self.assertIsNone(data)
            self.assertIn('cannot read', '\n'.join(validation['problems']))

    def test_cli_accepts_valid_and_rejects_invalid(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-package-result-') as tmp:
            good = Path(tmp) / 'good.json'
            good.write_text(json.dumps(valid_result()))
            completed = subprocess.run(
                [sys.executable, '-B', str(CHECKER), str(good)],
                capture_output=True, text=True, check=False)
            self.assertEqual(completed.returncode, 0, completed.stderr)
            self.assertIn('1/1 valid', completed.stdout)
            self.assertIn('case=migrate-battery-synthetic',
                          completed.stdout)

            bad = Path(tmp) / 'bad.json'
            corrupt = copy.deepcopy(valid_result())
            corrupt['car_validated'] = True
            bad.write_text(json.dumps(corrupt))
            completed = subprocess.run(
                [sys.executable, '-B', str(CHECKER), '--json',
                 str(good), str(bad)],
                capture_output=True, text=True, check=False)
            self.assertEqual(completed.returncode, 1)
            report = json.loads(completed.stdout)
            self.assertFalse(report['ok'])
            self.assertEqual(report['checked'], 2)
            self.assertEqual(report['invalid'], 1)
            self.assertTrue(report['results'][0]['ok'])
            self.assertIn('car_validated must be false',
                          '\n'.join(report['results'][1]['problems']))

            missing = subprocess.run(
                [sys.executable, '-B', str(CHECKER),
                 str(Path(tmp) / 'absent.json')],
                capture_output=True, text=True, check=False)
            self.assertEqual(missing.returncode, 1)
            self.assertIn('cannot read', missing.stdout)


if __name__ == '__main__':
    unittest.main()
