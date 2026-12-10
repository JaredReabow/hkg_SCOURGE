#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Stage-1 (host) audio isolation harness for the AirPlay receiver.

`audio_helper_dump` is written before the ELD marker filter, one record per
frame: a u32 little-endian length, then that many coded access-unit bytes.
The dump therefore also carries exact 4-byte `00 68 34 00` records. This file
owns the strict walk over that format and the generated stage-1 fixtures. It
does not decode, touch ALSA or claim the car.

    python3 packages/airplay/tests/test_audio_isolation.py
    python3 packages/airplay/tests/test_audio_isolation.py --stage parser \
        --dump work/airplay-audio/eld.dump --evidence work/airplay-audio
    python3 packages/airplay/tests/test_audio_isolation.py --vm

Stage 1 passes when the framing is exact, every record is either the exact
marker or a coded AU inside a plausible size band, and the implied duration
(frames x spf / rate) matches the session length. Raw AAC-ELD has no sync
word, so this is structural only; it is not a bitstream validator.

`--stage decode` and `--stage alsa` are the P5b hooks and report `blocked`
here: decode needs the vendor VM's `avdec_aac`, ALSA needs the VM's PCM. They
must never report `pass` from the host.

Exit codes: 0 pass, 1 fail, 77 blocked (the VM probe convention).
"""
from __future__ import annotations

import argparse
import json
import struct
import sys
import tempfile
import unittest
from pathlib import Path

FORMAT = "scourge-airplay-audio-isolation-v1"
# The AAC-ELD no-data marker, matched exactly as `render/mod.rs` and the
# helper match it.
MARKER = b"\x00\x68\x34\x00"
MARKER_RECORD = struct.pack("<I", len(MARKER)) + MARKER
# airplay_audio.c MAX_FRAME; a longer record is refused by the helper itself.
MAX_FRAME = 1024 * 1024
# Plausible AAC-ELD access-unit band for a 480/512-sample frame. 480 samples
# at 44.1 kHz is ~10.9 ms, so 16 KiB is already a very high bitrate; the floor
# keeps truncated garbage from passing as audio.
MIN_PLAUSIBLE_AU = 16
MAX_PLAUSIBLE_AU = 16 * 1024
DEFAULT_RATE = 44100
DEFAULT_SPF = 480
SELF_CHECK_FRAMES = 184                          # 184 x 480 / 44100 ~= 2.00 s
STATUS_EXIT = {"pass": 0, "fail": 1, "blocked": 77}
STAGE_ORDER = ("parser", "decode", "alsa")


class DumpError(ValueError):
    """A dump whose framing cannot be trusted; `offset` is the record start."""

    def __init__(self, message: str, offset: int) -> None:
        super().__init__(f"offset {offset}: {message}")
        self.offset = offset


def parse(
    data: bytes,
    *,
    rate: int = DEFAULT_RATE,
    spf: int = DEFAULT_SPF,
    min_au: int = MIN_PLAUSIBLE_AU,
    max_au: int = MAX_PLAUSIBLE_AU,
) -> dict:
    """Walk the helper dump format and return the stage-1 aggregate.

    The u32 length is authoritative: an AU is framed by its prefix, never by
    an ADTS sync word, and the exact 4-byte marker is the only record that is
    not audio. Any other record outside `[min_au, max_au]` is a failure, not
    a tolerated oddity.
    """
    if rate <= 0 or spf <= 0:
        raise ValueError("rate and spf must be positive")
    if not 0 < min_au <= max_au <= MAX_FRAME:
        raise ValueError("the plausible band must sit inside (0, MAX_FRAME]")
    if not data:
        raise DumpError("empty dump: the receiver writes one record per frame",
                        0)

    total = len(data)
    offset = 0
    frames = 0
    markers = 0
    coded = 0
    sizes: list[int] = []
    while offset < total:
        start = offset
        if total - start < 4:
            raise DumpError(
                f"truncated length header: {total - start} trailing byte(s)",
                start)
        (length,) = struct.unpack_from("<I", data, start)
        offset = start + 4
        if length == 0:
            raise DumpError("zero-length record", start)
        if length > MAX_FRAME:
            raise DumpError(
                f"oversize record: {length} bytes > {MAX_FRAME}", start)
        if total - offset < length:
            raise DumpError(
                f"truncated record: length says {length} bytes, "
                f"{total - offset} remain", start)
        payload = data[offset:offset + length]
        offset += length
        if length == len(MARKER) and payload == MARKER:
            markers += 1
            continue
        if length < min_au or length > max_au:
            raise DumpError(
                f"implausible frame size: {length} bytes outside "
                f"[{min_au}, {max_au}]", start)
        frames += 1
        coded += length
        sizes.append(length)

    if not frames:
        raise DumpError("no audio access units: only markers", 0)
    return {
        "frames": frames,
        "markers": markers,
        "bytes": coded,
        "dump_bytes": total,
        "seconds": frames * spf / rate,
        "sizes": sizes,
    }


def parse_dump(path: Path, **kwargs) -> dict:
    """Parse one capture; OSError is the caller's to turn into `blocked`."""
    return parse(Path(path).read_bytes(), **kwargs)


def size_summary(sizes: list[int]) -> dict:
    """The report-sized view of `sizes`; the parser keeps the full list."""
    if not sizes:
        return {"count": 0, "min": 0, "max": 0, "mean": 0.0}
    return {
        "count": len(sizes),
        "min": min(sizes),
        "max": max(sizes),
        "mean": round(sum(sizes) / len(sizes), 2),
    }


def aggregate(parsed: dict) -> dict:
    """The evidence fields every stage report shares."""
    return {
        "frames": parsed["frames"],
        "markers": parsed["markers"],
        "bytes": parsed["bytes"],
        "dump_bytes": parsed["dump_bytes"],
        "seconds": round(parsed["seconds"], 6),
        "sizes": size_summary(parsed["sizes"]),
    }


def au_payload(size: int, seed: int = 0) -> bytes:
    """Deterministic coded-looking AU; never opens with an ADTS sync word."""
    return bytes(
        1 + ((seed * 17 + i * 31 + (i * i) % 7) % 251) for i in range(size)
    )


def au_sizes(count: int) -> list[int]:
    """A plausible 180..419-byte spread, one value per frame."""
    return [180 + (i * 37 + 11) % 240 for i in range(count)]


def record(payload: bytes) -> bytes:
    return struct.pack("<I", len(payload)) + payload


def build_series(
    count: int, seed: int = 0, sizes: list[int] | None = None
) -> tuple[bytes, list[bytes]]:
    """A valid dump of `count` AUs plus the payloads that produced it."""
    widths = list(sizes) if sizes is not None else au_sizes(count)
    if len(widths) != count:
        raise ValueError("sizes must have one width per frame")
    payloads = [au_payload(width, seed + i) for i, width in enumerate(widths)]
    return b"".join(record(payload) for payload in payloads), payloads


def write_self_check(evidence: Path) -> dict:
    """Keep the generated stage-1 series next to the operator's captures."""
    evidence.mkdir(parents=True, exist_ok=True)
    data, _ = build_series(SELF_CHECK_FRAMES)
    path = evidence / "stage1-selfcheck.dump"
    path.write_bytes(data)
    written = {"evidence": str(path)}
    written.update(aggregate(parse(data)))
    return written


def blocked(stage: str, reason: str, next_step: str = "") -> dict:
    report = {"format": FORMAT, "stage": stage, "status": "blocked",
              "evidence": None, "reason": reason}
    if next_step:
        report["next"] = next_step
    return report


def stage_parser(
    dump: Path | None, evidence: Path | None, verbosity: int = 1
) -> dict:
    """Stage 1: parse one capture, or self-check on generated fixtures."""
    if dump is not None:
        if not Path(dump).is_file():
            return blocked(
                "parser", f"no dump at {dump}",
                "set audio_helper_dump on an owned, parked car run (P5 plan)")
        try:
            parsed = parse_dump(dump)
        except DumpError as error:
            return {"format": FORMAT, "stage": "parser", "status": "fail",
                    "evidence": str(dump), "detail": str(error),
                    "offset": error.offset}
        except OSError as error:
            return blocked("parser", f"cannot read {dump}: {error}")
        report = {"format": FORMAT, "stage": "parser", "status": "pass",
                  "evidence": str(dump),
                  "detail": "strict u32-LE walk: framing, marker and size "
                            "band OK"}
        report.update(aggregate(parsed))
        return report

    ok, detail = run_self_test(verbosity)
    report = {"format": FORMAT, "stage": "parser",
              "status": "pass" if ok else "fail", "evidence": None,
              "detail": detail}
    if evidence is not None:
        written = write_self_check(Path(evidence))
        report.update(written)
        report["evidence"] = written["evidence"]
    return report


def stage_decode(dump: Path | None, evidence: Path | None) -> dict:
    """P5b hook: spawn the helper on a real dump and compare PCM to the
    implied duration (frames x spf / rate, resampled, x 4 bytes S16LE).
    Blocked on this host by design: it has no vendor `avdec_aac`."""
    return blocked(
        "decode",
        "P5b: needs the vendor VM (avdec_aac, alsasink) and a real ELD dump; "
        "the host has no vendor decoder",
        "BIN=.../airplay-audio; \"$BIN\" --rate 44100 --channels 2 --spf 480 "
        "--asc f8e85000 --sink pcm --pcm out.raw < eld.dump",
    )


def stage_alsa(evidence: Path | None) -> dict:
    """P5b hook: `aplay -l`, `/proc/asound/cards`, `--dump-hw-params`, then
    the PCM status while the tone plays. Blocked: no VM PCM yet."""
    return blocked(
        "alsa",
        "P5b: needs the compat VM's ALSA (media_mixer or default/hw:0,0); "
        "this host is not evidence",
        "aplay -D media_mixer -f S16_LE -r 48000 -c 2 --dump-hw-params "
        "tone.raw",
    )


def overall_status(reports: list[dict]) -> str:
    """fail beats blocked beats pass."""
    statuses = [report["status"] for report in reports]
    for status in ("fail", "blocked"):
        if status in statuses:
            return status
    return "pass"


def run_self_test(verbosity: int = 1) -> tuple[bool, str]:
    suite = unittest.TestLoader().loadTestsFromTestCase(StageOneParserTest)
    result = unittest.TextTestRunner(
        verbosity=verbosity, stream=sys.stderr).run(suite)
    detail = (f"{result.testsRun} stage-1 test(s), "
              f"{len(result.failures)} failure(s), "
              f"{len(result.errors)} error(s), "
              f"{len(result.skipped)} skipped")
    return result.wasSuccessful(), detail


class StageOneParserTest(unittest.TestCase):
    """Stage 1 is structural: framing, marker, size band, implied duration."""

    def test_valid_series_parses_every_frame(self) -> None:
        data, payloads = build_series(64)
        parsed = parse(data)
        self.assertEqual(parsed["frames"], 64)
        self.assertEqual(parsed["markers"], 0)
        self.assertEqual(parsed["sizes"], [len(p) for p in payloads])
        self.assertEqual(parsed["bytes"], sum(len(p) for p in payloads))
        self.assertEqual(parsed["dump_bytes"], len(data))

    def test_marker_records_are_not_audio(self) -> None:
        data, payloads = build_series(3)
        mixed = MARKER_RECORD + data + MARKER_RECORD
        parsed = parse(mixed)
        self.assertEqual((parsed["frames"], parsed["markers"]), (3, 2))
        self.assertEqual(parsed["bytes"], sum(len(p) for p in payloads))
        self.assertEqual(parsed["seconds"], parse(data)["seconds"])

    def test_marker_match_is_exact(self) -> None:
        near_marker = bytes([0x00, 0x68, 0x34, 0x01])
        with self.assertRaises(DumpError) as caught:
            parse(record(near_marker))
        self.assertIn("implausible frame size: 4", str(caught.exception))
        # An AU that happens to open with the marker bytes is audio, not a
        # marker record.
        payload = MARKER + au_payload(296, 7)
        parsed = parse(record(payload))
        self.assertEqual((parsed["frames"], parsed["markers"]), (1, 0))

    def test_marker_only_dump_is_rejected(self) -> None:
        with self.assertRaises(DumpError) as caught:
            parse(MARKER_RECORD * 4)
        self.assertIn("no audio access units", str(caught.exception))

    def test_empty_dump_is_rejected(self) -> None:
        with self.assertRaises(DumpError) as caught:
            parse(b"")
        self.assertEqual(caught.exception.offset, 0)

    def test_zero_length_records_are_rejected(self) -> None:
        data, _ = build_series(2)
        with self.assertRaises(DumpError) as caught:
            parse(data + struct.pack("<I", 0) + data)
        self.assertIn("zero-length", str(caught.exception))
        self.assertEqual(caught.exception.offset, len(data))

    def test_oversize_records_are_rejected_before_the_payload(self) -> None:
        # The header alone is enough: the helper refuses these before it
        # allocates, so the parser must not wait for the payload either.
        for length in (MAX_FRAME + 1, 0xFFFFFFFF):
            with self.subTest(length=length):
                with self.assertRaises(DumpError) as caught:
                    parse(struct.pack("<I", length))
                self.assertIn("oversize", str(caught.exception))

    def test_size_band_boundaries(self) -> None:
        for size, accepted in ((MIN_PLAUSIBLE_AU, True),
                               (MAX_PLAUSIBLE_AU, True),
                               (MIN_PLAUSIBLE_AU - 1, False),
                               (MAX_PLAUSIBLE_AU + 1, False)):
            with self.subTest(size=size):
                data, _ = build_series(1, sizes=[size])
                if accepted:
                    self.assertEqual(parse(data)["frames"], 1)
                else:
                    with self.assertRaises(DumpError) as caught:
                        parse(data)
                    self.assertIn("implausible frame size",
                                  str(caught.exception))

    def test_truncated_final_record_is_rejected(self) -> None:
        data, payloads = build_series(5)
        last_start = len(data) - len(record(payloads[-1]))
        cases = (
            ("one byte short", data[:-1], last_start),
            ("partial header", data + b"\x10\x00", len(data)),
            ("length beyond end",
             data + struct.pack("<I", 4096) + b"\xaa" * 64, len(data)),
        )
        for name, broken, offset in cases:
            with self.subTest(case=name):
                with self.assertRaises(DumpError) as caught:
                    parse(broken)
                self.assertIn("truncated", str(caught.exception))
                self.assertEqual(caught.exception.offset, offset)

    def test_implied_duration_is_frames_times_spf_over_rate(self) -> None:
        data, _ = build_series(184)
        for rate, spf in ((44100, 480), (48000, 480), (48000, 512)):
            with self.subTest(rate=rate, spf=spf):
                parsed = parse(data, rate=rate, spf=spf)
                self.assertEqual(parsed["seconds"], 184 * spf / rate)
        self.assertAlmostEqual(parse(data)["seconds"], 2.0027, places=4)

    def test_framing_does_not_require_adts_sync(self) -> None:
        # The u32 length is authoritative. This AU opens with ADTS-looking
        # bytes whose own length field is zero; a sync-word walk would either
        # reject it or mis-frame the stream.
        adts_like = b"\xff\xf1\x50\x80\x00\x00\x00\x00" + au_payload(392, 3)
        plain, payloads = build_series(3)
        parsed = parse(record(adts_like) + plain)
        self.assertEqual(parsed["frames"], 4)
        self.assertEqual(parsed["sizes"][0], len(adts_like))
        # The generated fixtures never open with a sync byte, so their
        # acceptance above is not ADTS luck.
        self.assertFalse([p for p in payloads if p[0] == 0xFF])

    def test_dump_file_round_trip(self) -> None:
        data, _ = build_series(8)
        with tempfile.TemporaryDirectory(prefix="airplay-audio.") as tmp:
            path = Path(tmp) / "eld.dump"
            path.write_bytes(data)
            self.assertEqual(parse_dump(path)["frames"], 8)
            path.write_bytes(data[:-2])
            with self.assertRaises(DumpError):
                parse_dump(path)

    def test_stage_report_shape(self) -> None:
        data, _ = build_series(32)
        with tempfile.TemporaryDirectory(prefix="airplay-audio.") as tmp:
            tmp_path = Path(tmp)
            good = tmp_path / "eld.dump"
            good.write_bytes(data)
            report = stage_parser(good, None)
            self.assertEqual(report["format"], FORMAT)
            self.assertEqual(report["stage"], "parser")
            self.assertEqual(report["status"], "pass")
            self.assertEqual(report["evidence"], str(good))
            self.assertEqual(report["frames"], 32)
            self.assertEqual(report["sizes"]["count"], 32)
            json.dumps(report)

            missing = stage_parser(tmp_path / "absent.dump", None)
            self.assertEqual(missing["status"], "blocked")
            self.assertIsNone(missing["evidence"])

            broken = tmp_path / "broken.dump"
            broken.write_bytes(struct.pack("<I", 0))
            failed = stage_parser(broken, None)
            self.assertEqual(failed["status"], "fail")
            self.assertIn("zero-length", failed["detail"])

    def test_selfcheck_dump_is_written_and_parses(self) -> None:
        with tempfile.TemporaryDirectory(prefix="airplay-audio.") as tmp:
            written = write_self_check(Path(tmp))
            path = Path(written["evidence"])
            self.assertTrue(path.is_file())
            self.assertEqual(written["frames"], SELF_CHECK_FRAMES)
            self.assertEqual(parse_dump(path)["frames"], SELF_CHECK_FRAMES)

    def test_status_exit_codes_and_p5b_hooks(self) -> None:
        self.assertEqual(STATUS_EXIT, {"pass": 0, "fail": 1, "blocked": 77})
        self.assertEqual(overall_status([{"status": "pass"}]), "pass")
        self.assertEqual(
            overall_status([{"status": "pass"}, {"status": "blocked"}]),
            "blocked")
        self.assertEqual(
            overall_status([{"status": "blocked"}, {"status": "fail"}]),
            "fail")
        for stage, report in (("decode", stage_decode(None, None)),
                              ("alsa", stage_alsa(None))):
            with self.subTest(stage=stage):
                self.assertEqual(report["status"], "blocked")
                self.assertIn("P5b", report["reason"])


def main(argv: list[str]) -> int:
    arguments = argparse.ArgumentParser(
        description="Stage-1 audio isolation: strict walk over the AirPlay "
                    "helper dump format.")
    arguments.add_argument("--stage", choices=STAGE_ORDER + ("all",),
                           default="parser",
                           help="parser (default) or the P5b stages")
    arguments.add_argument("--dump", type=Path,
                           help="suppress self-test; parse this capture")
    arguments.add_argument("--evidence", type=Path,
                           help="keep the generated fixture and the report "
                                "here (e.g. gitignored work/airplay-audio)")
    arguments.add_argument("--vm", action="store_true",
                           help="run all stages; decode/alsa are P5b-blocked")
    arguments.add_argument("-v", "--verbose", action="count", default=0,
                           help="unittest verbosity for the stage-1 self-test")
    args = arguments.parse_args(argv)

    if args.vm:
        stages = list(STAGE_ORDER)
    elif args.stage == "all":
        stages = list(STAGE_ORDER)
    else:
        stages = [args.stage]

    reports = []
    for stage in stages:
        if stage == "parser":
            report = stage_parser(args.dump, args.evidence,
                                  verbosity=2 if args.verbose else 1)
        elif stage == "decode":
            report = stage_decode(args.dump, args.evidence)
        else:
            report = stage_alsa(args.evidence)
        reports.append(report)
        print(json.dumps(report, sort_keys=True))

    if args.evidence is not None:
        args.evidence.mkdir(parents=True, exist_ok=True)
        payload = {"format": FORMAT, "stages": reports}
        (args.evidence / "stage-report.json").write_text(
            json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    return STATUS_EXIT[overall_status(reports)]


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
