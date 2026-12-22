# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from harness.config import (SCENARIO_NAMES, load_profile, load_scenario,
                            scenario_command)
from harness.scenarios import (profile_state, scenario_state,
                               validate_profile, validate_scenario)

VM = Path(__file__).resolve().parents[1]


def valid_scenario(**overrides):
    data = {
        'name': 'sample',
        'description': 'sample scenario',
        'checks': ['one', 'two'],
        'requires': ['usb'],
        'blockers': {'conformance': ['not now']},
    }
    data.update(overrides)
    return data


class ScenarioContractTests(unittest.TestCase):
    def test_all_live_scenarios_validate(self) -> None:
        state = scenario_state(VM)
        self.assertTrue(state['ok'], state['problems'])
        self.assertEqual(state['count'], len(SCENARIO_NAMES))
        self.assertEqual(state['unregistered'], [])

    def test_minimal_scenario_is_valid(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-scenarios-') as tmp:
            self.assertEqual(validate_scenario('sample', valid_scenario(), Path(tmp)), [])

    def test_screenshot_checkpoints_contract(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-scenarios-') as tmp:
            data = valid_scenario(
                requires_mode='compat',
                screenshots=[{'name': 'ready', 'after_check': 'one'}])
            self.assertEqual(
                validate_scenario('sample', data, Path(tmp)), [])
            data = valid_scenario(
                requires_mode='compat',
                screenshots=[{'name': 'ready', 'after_check': 'one',
                              'required': True, 'nonblank': True}])
            self.assertEqual(
                validate_scenario('sample', data, Path(tmp)), [])

            data = valid_scenario(
                screenshots=[{'name': 'ready', 'after_check': 'one'}])
            joined = '\n'.join(
                validate_scenario('sample', data, Path(tmp)))
            self.assertIn('requires_mode compat', joined)

            data = valid_scenario(
                requires_mode='compat',
                screenshots=[{'name': 'a', 'after_check': 'one'},
                             {'name': 'a', 'after_marker': 'READY'}],
                init_override='/init', boot_marker='boot')
            joined = '\n'.join(
                validate_scenario('sample', data, Path(tmp)))
            self.assertIn('duplicated', joined)
            self.assertIn('cannot be combined with init_override', joined)

    def test_invalid_contract_fields_are_reported(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-scenarios-') as tmp:
            data = valid_scenario(
                name='other', checks=['one', 'one'], requires=['share'],
                requires_mode='other', blockers={'staging': []},
                requires_storage='raid', storage_size={'update': 0},
                known_issue={'probe': 'probes/notes.md'},
                init_override='/init', boot_marker=None,
                expect_qemu_exit='yes', expected_fail=[],
                power_loss={'marker': '', 'delay': -1},
                usb_removal={}, settle_seconds=-1,
                requires_visible_frame='yes',
                systemd_transition={'required_markers': {}, 'ordering': {}})
            problems = validate_scenario('sample', data, Path(tmp))
            joined = '\n'.join(problems)
            for expected in ('does not match', 'checks must be unique',
                             'requires must be a subset', 'requires_mode',
                             'blockers keys', 'requires_storage',
                             'storage_size', 'excluded from the public sync',
                             'requires boot_marker', 'required_markers',
                             'ordering requires', 'expect_qemu_exit must be boolean',
                             'expect_qemu_exit requires',
                             'expected_fail must be boolean',
                             'power_loss.marker', 'power_loss.delay',
                             'usb_removal.marker', 'usb_removal.device_id',
                             'settle_seconds', 'requires_visible_frame'):
                self.assertIn(expected, joined)

    def test_live_profiles_validate(self) -> None:
        state = profile_state(VM)
        self.assertTrue(state['ok'], state['problems'])
        self.assertEqual(state['count'], 2)
        self.assertEqual(state['unregistered'], [])

    def test_profile_validation_reports_problems(self) -> None:
        bad = validate_profile('conformance', {
            'name': 'other', 'description': '',
            'allowed_workarounds': {'unknown-bypass': True},
            'limitations': []})
        joined = '\n'.join(bad)
        for expected in ('does not match', 'description', 'unknown keys',
                         'limitations'):
            self.assertIn(expected, joined)
        enabled = validate_profile('conformance', {
            'name': 'conformance', 'description': 'ok',
            'allowed_workarounds': {'dmclient-gui-patch': True},
            'limitations': ['one']})
        self.assertIn('cannot permit workarounds', '\n'.join(enabled))
        self.assertEqual(validate_profile('research', {
            'name': 'research', 'description': 'ok',
            'allowed_workarounds': {'dmclient-gui-patch': True},
            'limitations': ['one']}), [])

    def test_profile_state_flags_missing_and_extra(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-profiles-') as tmp:
            root = Path(tmp) / 'profiles'
            root.mkdir()
            (root / 'research.json').write_text(json.dumps({
                'name': 'research', 'description': 'ok',
                'allowed_workarounds': {}, 'limitations': ['one']}))
            (root / 'extra.json').write_text('{}')
            state = profile_state(Path(tmp))
            self.assertFalse(state['ok'])
            self.assertIn('missing conformance.json',
                          '\n'.join(state['problems']))
            self.assertEqual(state['unregistered'], ['extra'])

    def test_check_scenario_all_cli(self) -> None:
        completed = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-scenario',
             '--all'], cwd=VM, capture_output=True, text=True, check=False)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        report = json.loads(completed.stdout)
        self.assertTrue(report['ok'])
        self.assertEqual(report['count'], len(SCENARIO_NAMES))
        self.assertEqual(report['problems'], [])
        conflict = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-scenario',
             'boot', '--all'], cwd=VM, capture_output=True, text=True,
            check=False)
        self.assertEqual(conflict.returncode, 2)
        self.assertIn('not both', conflict.stderr)

    def test_check_scenario_cli(self) -> None:
        good = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-scenario',
             'boot'], cwd=VM, capture_output=True, text=True, check=False)
        self.assertEqual(good.returncode, 0, good.stderr)
        self.assertTrue(json.loads(good.stdout)['ok'])

        with tempfile.TemporaryDirectory(prefix='vm-check-scenario-') as tmp:
            broken = Path(tmp) / 'broken.json'
            broken.write_text(json.dumps(
                {'name': 'broken', 'description': 'x', 'checks': []}))
            completed = subprocess.run(
                [sys.executable, '-B', str(VM / 'launch.py'), 'check-scenario',
                 str(broken)], cwd=VM, capture_output=True, text=True,
                check=False)
            self.assertEqual(completed.returncode, 1)
            problems = '\n'.join(json.loads(completed.stdout)['problems'])
            self.assertIn('checks must be a non-empty list', problems)

        missing = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-scenario',
             'no-such-scenario'], cwd=VM, capture_output=True, text=True,
            check=False)
        self.assertEqual(missing.returncode, 1)
        self.assertIn('unknown scenario',
                      '\n'.join(json.loads(missing.stdout)['problems']))

    def test_check_profile_all_cli(self) -> None:
        completed = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-profile',
             '--all'], cwd=VM, capture_output=True, text=True, check=False)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        report = json.loads(completed.stdout)
        self.assertTrue(report['ok'])
        self.assertEqual(report['count'], 2)
        self.assertEqual(report['problems'], [])
        conflict = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-profile',
             'research', '--all'], cwd=VM, capture_output=True, text=True,
            check=False)
        self.assertEqual(conflict.returncode, 2)
        self.assertIn('not both', conflict.stderr)

    def test_check_profile_cli(self) -> None:
        good = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-profile',
             'research'], cwd=VM, capture_output=True, text=True, check=False)
        self.assertEqual(good.returncode, 0, good.stderr)
        self.assertTrue(json.loads(good.stdout)['ok'])

        with tempfile.TemporaryDirectory(prefix='vm-check-profile-') as tmp:
            bad = Path(tmp) / 'bad-profile.json'
            bad.write_text(json.dumps({'description': ''}))
            completed = subprocess.run(
                [sys.executable, '-B', str(VM / 'launch.py'), 'check-profile',
                 str(bad)], cwd=VM, capture_output=True, text=True,
                check=False)
            self.assertEqual(completed.returncode, 1)
            problems = '\n'.join(json.loads(completed.stdout)['problems'])
            self.assertIn('does not match', problems)

        missing = subprocess.run(
            [sys.executable, '-B', str(VM / 'launch.py'), 'check-profile',
             'no-such-profile'], cwd=VM, capture_output=True, text=True,
            check=False)
        self.assertEqual(missing.returncode, 1)
        self.assertIn('unknown profile',
                      '\n'.join(json.loads(missing.stdout)['problems']))

    def test_package_manager_lifecycle_scaffold(self) -> None:
        self.assertIn('package-manager-lifecycle', SCENARIO_NAMES)
        scenario = load_scenario('package-manager-lifecycle')
        self.assertEqual(
            scenario['checks'],
            ['pm-plan', 'pm-install', 'pm-receipt', 'pm-reboot',
             'pm-remove', 'pm-restore', 'pm-recover', 'pm-adopt',
             'pm-migrate', 'pm-inverse'])
        self.assertEqual(scenario['requires'], ['payload', 'tools'])
        self.assertEqual(scenario['requires_mode'], 'vendor')
        self.assertEqual(scenario['init_override'], '/init-esinit-spi.sh')
        self.assertIs(scenario['vendor_command'], True)
        self.assertEqual(scenario['boot_marker'],
                         'Reached target Multi-User System')
        self.assertEqual(scenario['blockers'], {})
        self.assertEqual(validate_scenario('package-manager-lifecycle',
                                           scenario, VM), [])
        markers = scenario['boot_markers']
        for check in scenario['checks']:
            self.assertEqual(markers[f'HARNESS_CHECK {check} PASS'], check)
        command = scenario_command(scenario, load_profile('conformance'))
        probe = (VM / 'probes' / 'package-manager-lifecycle.sh').read_text()
        self.assertEqual(command, probe)
        for expected in ('P28_PREP_OK', 'P30_PREP_FAIL',
                         'manager-guest-fixture-missing',
                         'migrate-bundle-missing',
                         'host-qml-missing',
                         'legacy-unit-not-active',
                         'scourge-package-test.service',
                         'echo "HARNESS_CHECK $1 PASS"'):
            self.assertIn(expected, command)
        for check in scenario['checks']:
            self.assertIn(check, command)

    def test_package_manager_lifecycle_fails_closed_without_fixture(self) -> None:
        probe = (VM / 'probes' / 'package-manager-lifecycle.sh').read_text()
        # The prep must refuse before P28_PREP_OK when the guest binary is
        # absent, so the scenario cannot pass as an empty boot.
        fixture_check = probe.index('manager-guest-fixture-missing')
        prep_ok = probe.index("echo 'P28_PREP_OK'")
        self.assertLess(fixture_check, prep_ok)
        self.assertIn('[ -x "$MANAGER" ] || fail', probe)
        self.assertNotIn('scourged', probe.split('RUNNER')[0])

    def test_package_manager_lifecycle_a2_fixture_fails_closed(self) -> None:
        probe = (VM / 'probes' / 'package-manager-lifecycle.sh').read_text()
        # A stale payload without the synthetic A2 fixture refuses before the
        # prep writes the legacy install, and the legacy unit must be observed
        # active before the systemd handoff.
        prep_ok = probe.index("echo 'P28_PREP_OK'")
        for marker in ('migrate-bundle-missing', 'migrate-catalog-missing',
                       'migrate-legacy-daemon-missing',
                       'migrate-legacy-unit-missing',
                       'migrate-owner-data-missing',
                       'migrate-restore-missing'):
            self.assertLess(probe.index(marker), prep_ok)
        fixture = probe.index('legacy-unit-not-active')
        self.assertLess(fixture, prep_ok)
        self.assertIn('P30_NOTE host-qml-sha256=', probe)
        self.assertIn('P30_NOTE legacy-unit=active', probe)
        # No vendor bytes or hashes are committed: the catalog template carries
        # the runtime host hash placeholder and the prep substitutes it.
        self.assertIn('@HOST_QML_SHA@', probe)

    def test_package_manager_probe_reads_plan_warnings(self) -> None:
        probe = (VM / 'probes' / 'package-manager-lifecycle.sh').read_text()
        runner = probe.split("<<'RUNNER'\n", 1)[1].split('\nRUNNER\n', 1)[0]
        # The warning IDs come from the plan the manager just produced, not from
        # a hard-coded family name, and apply/remove use the current flags.
        self.assertNotIn('bundle.unsigned', probe)
        self.assertIn('"$MANAGER" plan "$BUNDLE" --allow-unsigned --json', runner)
        self.assertIn('awk "$PLAN_WARNINGS_AWK"', runner)
        self.assertIn('--accept-warning $warning_value', runner)
        self.assertIn('H1_ARG=--confirm-h1', runner)
        self.assertIn('plan-warning-value-unexpected', runner)
        self.assertIn('plan-hard-warnings-missing', runner)
        self.assertIn('"$MANAGER" remove "$ID" --approve', runner)
        self.assertIn('remove-trust-unknown', runner)
        # The plain lifecycle remove contract is still --approve only. The A2
        # migrated remove is the ordered inverse and needs the consent document:
        # every Hard warning accepted plus --consent-fp.
        self.assertIn('a2() { ( unset SCOURGE_NO_REMOUNT;', runner)
        self.assertIn('adopt battery.legacy --approve', runner)
        self.assertIn('migrate --legacy battery.legacy', runner)
        self.assertIn('--catalog-sha256 "$CATALOG_SHA"', runner)
        self.assertIn('--consent-fp "$MIGRATE_FP"', runner)
        self.assertIn('remove battery --approve --allow-unsigned --json', runner)
        self.assertIn('--consent-fp "$INVERSE_FP"', runner)
        self.assertIn('systemctl is-active --quiet "$LEGACY_SERVICE"', runner)
        self.assertIn('restored-receipt-still-migrated', runner)
        self.assertNotIn('allow-stale-tools', runner)

    def test_plan_warning_parser_reads_pretty_plan_json(self) -> None:
        probe = (VM / 'probes' / 'package-manager-lifecycle.sh').read_text()
        start = probe.index("PLAN_WARNINGS_AWK='") + len("PLAN_WARNINGS_AWK='")
        program = probe[start:probe.index("\n'\n", start)]

        def warning(warning_id, severity, h1, body='body', code=None):
            entry = {'id': warning_id, 'family': 'synthetic',
                     'severity': severity, 'h1': h1, 'title': 'Synthetic',
                     'body': body, 'changes': ['trust: unsigned'],
                     'rollback': 'none', 'accept_required': severity == 'hard'}
            if code is not None:
                entry['code'] = code
            return entry

        plan = {
            'id': 'probe-fixture',
            'warnings': [
                warning('warn-0123456789abcdef', 'hard', True,
                        'body with { braces and [ brackets ] inside',
                        code='bundle.unsigned'),
                warning('warn-fedcba9876543210', 'soft', False),
                warning('warn-1111111111111111', 'hard', False),
            ],
            'firmware': 'SCOURGE-VM-FIXTURE',
            'trust': 'unsigned',
            'plan_id': 'plan-synthetic',
            'consent_fp': 'f' * 64,
        }
        if shutil.which('awk') is None:
            self.skipTest('awk is not available')
        with tempfile.TemporaryDirectory(prefix='vm-plan-warnings-') as tmp:
            path = Path(tmp) / 'plan.json'
            path.write_text(json.dumps(plan, indent=2) + '\n')
            completed = subprocess.run(
                ['awk', program, str(path)], capture_output=True, text=True,
                check=False)
            self.assertEqual(completed.returncode, 0, completed.stderr)
            self.assertEqual(
                completed.stdout.splitlines(),
                ['bundle.unsigned 1', 'warn-1111111111111111 0'])
            # A plan with no hard warning yields nothing; the probe turns that
            # into a HARNESS_FAIL instead of applying with no acceptance.
            plan['warnings'] = []
            path.write_text(json.dumps(plan, indent=2) + '\n')
            completed = subprocess.run(
                ['awk', program, str(path)], capture_output=True, text=True,
                check=False)
            self.assertEqual(completed.returncode, 0, completed.stderr)
            self.assertEqual(completed.stdout, '')

    def test_adapter_package_scaffold(self) -> None:
        self.assertIn('adapter-package', SCENARIO_NAMES)
        scenario = load_scenario('adapter-package')
        self.assertEqual(
            scenario['checks'],
            ['adapter-registry', 'adapter-tile', 'adapter-page',
             'adapter-input', 'adapter-1280', 'adapter-1920'])
        self.assertEqual(scenario['requires'], [])
        self.assertEqual(scenario['requires_mode'], 'compat')
        self.assertTrue(scenario['requires_share'])
        self.assertTrue(scenario['requires_visible_frame'])
        self.assertNotIn('init_override', scenario)
        self.assertEqual(validate_scenario('adapter-package', scenario, VM), [])
        screenshots = scenario['screenshots']
        names = [entry['name'] for entry in screenshots]
        self.assertEqual(len(names), len(set(names)))
        for entry in screenshots:
            self.assertIn(entry['after_check'], scenario['checks'])
        visible = {entry['name'] for entry in screenshots
                   if entry.get('required') and entry.get('nonblank')}
        self.assertEqual(visible, {'adapter-tile', 'adapter-page'})
        command = scenario_command(scenario, load_profile('conformance'))
        probe = (VM / 'probes' / 'adapter-package.sh').read_text()
        self.assertEqual(command, probe)
        for check in scenario['checks']:
            self.assertIn(check, command)
        self.assertIn('HARNESS_BLOCKED adapter-host-missing', command)
        self.assertIn('ADAPTER_CHECK', command)

    def test_new_probes_carry_the_spdx_header(self) -> None:
        for name in ('package-manager-lifecycle.sh', 'adapter-package.sh'):
            lines = (VM / 'probes' / name).read_text().splitlines()
            self.assertEqual(lines[0], '#!/bin/bash')
            header = '\n'.join(lines[:4])
            self.assertIn('SPDX-FileCopyrightText: 2026 The SCOURGE Project '
                          'contributors', header)
            self.assertIn('SPDX-License-Identifier: AGPL-3.0-only', header)

    def test_runbook_probe_accepts_both_layouts(self) -> None:
        with tempfile.TemporaryDirectory(prefix='vm-scenarios-') as tmp:
            root = Path(tmp)
            (root / 'docs').mkdir()
            (root / 'docs' / 'RUNBOOK.md').write_text('runbook\n')
            data = valid_scenario(known_issue={'probe': 'RUNBOOK.md'})
            self.assertEqual(validate_scenario('sample', data, root), [])
        with tempfile.TemporaryDirectory(prefix='vm-scenarios-') as tmp:
            problems = validate_scenario(
                'sample', data, Path(tmp))
            self.assertIn('missing in both layouts', '\n'.join(problems))


if __name__ == '__main__':
    unittest.main()
