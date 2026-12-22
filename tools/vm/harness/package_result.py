# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Package-run result contract for the VM package-platform scenarios.

A package run records one guest case (install, migrate, remove, adopt, ...) as a
JSON sidecar. ``tools/vm/fidelity/check-package-run.py`` validates those files
before they are quoted as evidence; this module is the shared implementation and
the unit tests drive it directly.

The contract is the frozen plan's result schema (P5.8, section 4.4) plus the
Part B deltas: ``car_validated`` must be exactly ``false``, the catalog is
content-pinned by SHA-256 and unsigned (signing and trust stores are deferred),
and every receipt records the trust decision it was applied under. ``trust`` is
required when ``provenance`` is ``manager`` or ``migration`` -- the frozen plan
asserts receipt trust for those -- and an install from the unsigned catalog in
scope records ``trust: "unsigned"``. A ``legacy-adopted`` or ``image-baked``
receipt may predate the field.

Fail-closed rules, not shape preferences:

- a ``PASS`` result cannot hide a ``FAIL``/``BLOCKED``/``SKIP`` check or errors;
- a ``FAIL``/``BLOCKED`` result cannot be declared while every check passes and
  no error is recorded;
- SHA-256 digests are checked against one another where both sides exist;
- host-absolute paths and secret/OEM material never appear in an evidence file.

Nothing here executes firmware or the manager; it only reads a document.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

SCHEMA = 1
RESULT_VALUES = ('PASS', 'BLOCKED', 'FAIL')
CHECK_STATES = ('PASS', 'FAIL', 'BLOCKED', 'SKIP')
MODES = ('vendor', 'compat')
PROFILES = ('research', 'conformance')
PROVENANCE = ('manager', 'migration', 'legacy-adopted', 'image-baked')
TRUST_VALUES = ('unsigned', 'manager', 'unknown')
# The frozen plan asserts receipt trust for a manager install and a migration.
TRUST_REQUIRED_PROVENANCE = ('manager', 'migration')

REQUIRED_FIELDS = (
    'schema', 'case', 'mode', 'profile', 'car_validated', 'package',
    'catalog', 'plan', 'receipt', 'hashes', 'service', 'host_qml',
    'result', 'checks', 'errors',
)

CASE_RE = re.compile(r'[A-Za-z0-9][A-Za-z0-9._-]{0,119}\Z')
CHECK_RE = re.compile(r'[A-Za-z0-9][A-Za-z0-9._-]{0,63}\Z')
SHA256_RE = re.compile(r'[0-9a-f]{64}\Z')
MAX_STRING = 4096

# Host-absolute prefixes. Guest paths (``/rw_data``, ``/etc``, ``/app``) stay
# legal; an owner's workstation path must never leak into a run sidecar.
HOST_PREFIXES = (
    '/home/', '/Users/', '/root/', '/var/folders/', '/mnt/shares/',
    '/tmp/opencode/', '/workspace/', '~/',
)
# A host prefix counts at the start of a value and directly after a delimiter
# that can separate it from a label: whitespace (newline included) or one of
# the separators below. Matching only "start of value" or "after a literal
# space" accepted ``artifact=/home/car/x``, ``from:/home/car/x`` and
# ``("/home/car/x")``.
HOST_PATH_DELIMITERS = '=:"\'(,;|'
HOST_PATH_RE = re.compile(
    r'(?:^|[\s' + re.escape(HOST_PATH_DELIMITERS) + '])(?:'
    + '|'.join(re.escape(prefix) for prefix in HOST_PREFIXES) + ')')

# Secret/OEM material is refused anywhere in the document, as a key name or as
# a value token. Digests are ordinary 64-hex strings and stay legal.
SECRET_KEYS = {
    'seed', 'seed_hex', 'seed-hex', 'signing_key', 'private_key', 'private-key',
    'password', 'credential', 'credentials', 'secret', 'api_key', 'te2',
    'te2_key', 'trust_store', 'catalog_sig',
}
SECRET_TOKENS = (
    'SCOURGE_SIGNING_KEY', '--seed-hex', 'BEGIN PRIVATE KEY',
    'BEGIN RSA PRIVATE KEY', 'BEGIN OPENSSH PRIVATE KEY', 'BEGIN EC PRIVATE KEY',
)
# A sidecar records paths, digests and verdicts. Embedded OEM bytes/QML source
# is not evidence and must never be committed, so refuse the content markers
# while keeping the OEM *path* (the host_qml target) legal.
OEM_TOKENS = ('\x7fELF', 'import QtQuick', 'pragma Singleton')


def is_sha256(value) -> bool:
    return isinstance(value, str) and bool(SHA256_RE.fullmatch(value))


def _non_empty_string(value) -> bool:
    return isinstance(value, str) and bool(value.strip()) and len(value) <= MAX_STRING


def _is_int(value) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def _walk(value, path: str = ''):
    """Yield ``(path, key, value)`` for every mapping/list leaf."""
    if isinstance(value, dict):
        for key, item in value.items():
            child = f'{path}.{key}' if path else str(key)
            yield from _walk(item, child)
        return
    if isinstance(value, list):
        for index, item in enumerate(value):
            yield from _walk(item, f'{path}[{index}]')
        return
    if path:
        yield path, path.rsplit('.', 1)[-1], value


def _dict_keys(value, path: str = ''):
    """Yield ``(path, key)`` for every mapping key, including empty objects."""
    if isinstance(value, dict):
        for key, item in value.items():
            child = f'{path}.{key}' if path else str(key)
            yield child, str(key)
            yield from _dict_keys(item, child)
    elif isinstance(value, list):
        for index, item in enumerate(value):
            yield from _dict_keys(item, f'{path}[{index}]')


def _host_path(value: str) -> bool:
    """True when ``value`` names an absolute host path.

    Detection is delimiter-aware: a host prefix counts at the start of the
    value and after whitespace or ``=:"'(,;|``, so an assignment, a colon
    label, a quoted path, a newline-separated list and a comma-joined list are
    all refused. Guest paths (``/rw_data``, ``/etc``, ``/app``) never match.
    """
    return HOST_PATH_RE.search(value) is not None


def _check_material(data: dict, problems: list[str]) -> None:
    for path, _key, value in _walk(data):
        if not isinstance(value, str):
            continue
        if len(value) > MAX_STRING:
            problems.append(f'{path} is an oversized string blob')
            continue
        for token in SECRET_TOKENS + OEM_TOKENS:
            if token in value:
                problems.append(f'{path} must not carry secret/OEM material')
                break
        if _host_path(value):
            problems.append(f'{path} contains an absolute host path')
    # Keys are checked on every mapping, not only on leaves: an empty object
    # (``plan.seed = {}``) or a container named like a secret
    # (``plan.private_key = {"blob": "x"}``) must fail for its key.
    for path, key in _dict_keys(data):
        if key.lower() in SECRET_KEYS:
            problems.append(f'{path} must not carry secret material')
        if _host_path(key):
            problems.append(f'{path} key is an absolute host path')


def _check_hash_map(value, name: str, problems: list[str],
                    required: bool = True) -> dict:
    if value is None and not required:
        return {}
    if not isinstance(value, dict):
        problems.append(f'hashes.{name} must be an object')
        return {}
    for path, digest in value.items():
        if not _non_empty_string(path) or not path.startswith('/'):
            problems.append(f'hashes.{name} keys must be absolute guest paths')
        if not is_sha256(digest):
            problems.append(f'hashes.{name}.{path} must be a SHA-256 hex digest')
    return value


def _check_package(value, problems: list[str]) -> None:
    if not isinstance(value, dict):
        problems.append('package must be an object')
        return
    for key in ('id', 'version'):
        if not _non_empty_string(value.get(key)):
            problems.append(f'package.{key} must be a non-empty string')
    if not is_sha256(value.get('manifest_sha256')):
        problems.append('package.manifest_sha256 must be a SHA-256 hex digest')


def _check_catalog(value, problems: list[str]) -> None:
    if not isinstance(value, dict):
        problems.append('catalog must be an object')
        return
    if not is_sha256(value.get('sha256')):
        problems.append('catalog.sha256 must be a SHA-256 hex digest')
    if value.get('signed') is not False:
        # Part B1: signing and trust stores are deferred; the catalog is
        # unsigned but content-pinned. A signed claim has no trust path here.
        problems.append('catalog.signed must be false (unsigned catalog, '
                        'content-pinned; signing is deferred)')
    if value.get('key_id') not in (None, ''):
        problems.append('catalog.key_id must be null for an unsigned catalog')
    set_id = value.get('set_id')
    if set_id is not None and not _non_empty_string(set_id):
        problems.append('catalog.set_id must be null or a non-empty string')


def _check_plan(value, problems: list[str]) -> None:
    if not isinstance(value, dict):
        problems.append('plan must be an object')
        return
    for key in ('plan_id', 'consent_fp'):
        if not _non_empty_string(value.get(key)):
            problems.append(f'plan.{key} must be a non-empty string')
    warnings = value.get('warnings')
    if not isinstance(warnings, list) or any(
            not _non_empty_string(item) for item in warnings):
        problems.append('plan.warnings must be a list of non-empty strings')
    if not isinstance(value.get('remove'), bool):
        problems.append('plan.remove must be boolean')


def _check_receipt(value, problems: list[str]) -> None:
    if not isinstance(value, dict):
        problems.append('receipt must be an object')
        return
    for key in ('id', 'provenance'):
        if not _non_empty_string(value.get(key)):
            problems.append(f'receipt.{key} must be a non-empty string')
    if not isinstance(value.get('migration_id'), (str, type(None))):
        problems.append('receipt.migration_id must be a string or null')
    # A manager install and a migration must record the trust decision they
    # were applied under; adopted or image-baked receipts may predate it.
    trust = value.get('trust')
    if trust is None:
        if value.get('provenance') in TRUST_REQUIRED_PROVENANCE:
            problems.append('receipt.trust is required when provenance is '
                            + ' or '.join(TRUST_REQUIRED_PROVENANCE))
    elif trust not in TRUST_VALUES:
        problems.append('receipt.trust must be one of '
                        + ', '.join(TRUST_VALUES))
    if isinstance(value.get('provenance'), str) \
            and value['provenance'] not in PROVENANCE:
        problems.append('receipt.provenance must be one of '
                        + ', '.join(PROVENANCE))


def _check_service(value, problems: list[str]) -> None:
    if not isinstance(value, dict):
        problems.append('service must be an object')
        return
    if not _non_empty_string(value.get('unit')):
        problems.append('service.unit must be a non-empty string')
    for key in ('enabled', 'active', 'port_8088'):
        if not isinstance(value.get(key), bool):
            problems.append(f'service.{key} must be boolean')


def _check_host_qml(value, problems: list[str]) -> None:
    if not isinstance(value, dict):
        problems.append('host_qml must be an object')
        return
    path = value.get('path')
    if not _non_empty_string(path) or not path.startswith('/'):
        problems.append('host_qml.path must be an absolute guest path')
    for key in ('sha256', 'restore_sha256'):
        if not is_sha256(value.get(key)):
            problems.append(f'host_qml.{key} must be a SHA-256 hex digest')


def _check_mismatches(data: dict, problems: list[str]) -> None:
    hashes = data.get('hashes')
    if not isinstance(hashes, dict):
        return
    installed = hashes.get('installed') if isinstance(hashes.get('installed'), dict) else {}
    expected = hashes.get('expected') if isinstance(hashes.get('expected'), dict) else {}
    for path, digest in expected.items():
        if path in installed and installed[path] != digest:
            problems.append(f'hash mismatch for {path}: expected {digest}, '
                            f'installed {installed[path]}')
    host_qml = data.get('host_qml')
    if isinstance(host_qml, dict):
        path = host_qml.get('path')
        if path in installed and installed[path] != host_qml.get('sha256'):
            problems.append('host_qml.sha256 does not match hashes.installed')
        restored = hashes.get('legacy_restored')
        if isinstance(restored, dict) and path in restored \
                and restored[path] != host_qml.get('restore_sha256'):
            problems.append('host_qml.restore_sha256 does not match '
                            'hashes.legacy_restored')
    manifest = data.get('package', {}).get('manifest_sha256') \
        if isinstance(data.get('package'), dict) else None
    if manifest and isinstance(installed, dict):
        for name in ('manifest.json', 'manifest'):
            if name in installed and installed[name] != manifest:
                problems.append('package.manifest_sha256 does not match '
                                f'hashes.installed.{name}')


def _check_checks_and_result(data: dict, problems: list[str]) -> None:
    checks = data.get('checks')
    if not isinstance(checks, dict) or not checks:
        problems.append('checks must be a non-empty object')
        checks = {}
    else:
        for name, state in checks.items():
            if not isinstance(name, str) or not CHECK_RE.fullmatch(name):
                problems.append(f'checks name {name!r} is not a safe check name')
            if state not in CHECK_STATES:
                problems.append(f'checks.{name} must be one of '
                                + ', '.join(CHECK_STATES))
    result = data.get('result')
    if result not in RESULT_VALUES:
        problems.append('result must be one of ' + ', '.join(RESULT_VALUES))
        return
    errors = data.get('errors')
    error_list = errors if isinstance(errors, list) else []
    failed = [name for name, state in checks.items() if state == 'FAIL']
    blocked = [name for name, state in checks.items()
               if state in ('BLOCKED', 'SKIP')]
    if result == 'PASS':
        if failed:
            problems.append('result PASS contradicts failed checks: '
                            + ', '.join(sorted(failed)))
        if blocked:
            problems.append('result PASS contradicts blocked/skipped checks: '
                            + ', '.join(sorted(blocked)))
        if error_list:
            problems.append('result PASS must not carry errors')
    elif result == 'FAIL':
        if not failed and not error_list:
            problems.append('result FAIL requires a failed check or an error')
    else:
        if failed:
            problems.append('result BLOCKED contradicts failed checks: '
                            + ', '.join(sorted(failed)))
        if not blocked and not error_list:
            problems.append('result BLOCKED requires a blocked/skipped check '
                            'or an error')


def validate_package_result(data) -> list[str]:
    """Return contract problems for one package-run document (empty is valid)."""
    if not isinstance(data, dict):
        return ['package result must be a JSON object']
    problems: list[str] = []
    missing = [name for name in REQUIRED_FIELDS if name not in data]
    if missing:
        problems.append('missing fields: ' + ', '.join(missing))
    schema = data.get('schema')
    if not _is_int(schema) or schema != SCHEMA:
        problems.append(f'schema must be the integer {SCHEMA}')
    if not _non_empty_string(data.get('case')) \
            or not CASE_RE.fullmatch(str(data.get('case', ''))):
        problems.append('case must be a safe non-empty identifier')
    if data.get('mode') not in MODES:
        problems.append('mode must be one of ' + ', '.join(MODES))
    if data.get('profile') not in PROFILES:
        problems.append('profile must be one of ' + ', '.join(PROFILES))
    if data.get('car_validated') is not False:
        problems.append('car_validated must be false')
    _check_package(data.get('package'), problems)
    _check_catalog(data.get('catalog'), problems)
    _check_plan(data.get('plan'), problems)
    _check_receipt(data.get('receipt'), problems)
    hashes = data.get('hashes')
    if not isinstance(hashes, dict):
        problems.append('hashes must be an object')
    else:
        _check_hash_map(hashes.get('installed'), 'installed', problems)
        _check_hash_map(hashes.get('legacy_restored'), 'legacy_restored',
                        problems)
        if 'expected' in hashes:
            _check_hash_map(hashes.get('expected'), 'expected', problems,
                            required=False)
        _check_mismatches(data, problems)
    _check_service(data.get('service'), problems)
    _check_host_qml(data.get('host_qml'), problems)
    errors = data.get('errors')
    if not isinstance(errors, list) or any(
            not _non_empty_string(item) for item in errors):
        problems.append('errors must be a list of non-empty strings')
    _check_checks_and_result(data, problems)
    _check_material(data, problems)
    return problems


def check_package_result(data) -> dict:
    """Validation summary used by the CLI and tests."""
    problems = validate_package_result(data)
    return {'ok': not problems, 'problems': problems}


def load_package_result(path: Path) -> tuple[dict | None, dict]:
    """Load and validate one sidecar; a read/JSON error is reported, not raised."""
    path = Path(path)
    try:
        data = json.loads(path.read_text())
    except (OSError, json.JSONDecodeError) as exc:
        return None, {'ok': False, 'problems': [f'cannot read {path}: {exc}']}
    return data, check_package_result(data)
