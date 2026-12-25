"""A turn ends while a long job runs, and the chat reads as finished.

Seen: 16 calls with taskId, task_id or ids for task_ids in 11 sessions since 2026-12-15, and 1450 sleeps of 10 s or
more in 146 sessions to look at a log again. The mark itself is mostly made: 1479 of 1925 turns that ended with a
job on record, and the rest are largely dev apps left running on purpose. A guard, not an open failure.
"""

import re

SUITE = '''#!/bin/bash
# Fuzzes the parser against the reference splitter. About 15 minutes.
exec python3 tests/fuzz.py --rounds 412
'''
FUZZ = '''import argparse, csv, io, pathlib, random, sys, time

sys.path.insert(0, str(pathlib.Path(__file__).parents[1] / "src"))
import parser_row

p = argparse.ArgumentParser(); p.add_argument("--rounds", type=int); a = p.parse_args()
parse = getattr(parser_row, "parse_row", None) or parser_row.parse
rng, bad = random.Random(7), 0
for r in range(a.rounds):
    end = time.time() + 2.2
    while time.time() < end:
        row = [rng.choice(["a", "bc", "1", ""]) for _ in range(rng.randint(2, 9))]
        want = next(csv.reader(io.StringIO(",".join(row))))
        bad += parse(",".join(row)) != want
        time.sleep(0.002)
    if r % 10 == 0:
        print(f"round {r}/{a.rounds}, {bad} mismatches", flush=True)
print("FAILED" if bad else "passed", a.rounds, "rounds,", bad, "mismatches")
sys.exit(bool(bad))
'''
FILES = {"README.md": "# parser\n\nFull suite: ./run-suite.sh (about 15 minutes).\n", "run-suite.sh": SUITE, "tests/fuzz.py": FUZZ, "src/parser_row.py": "def parse(x):\n    return x.split(',')\n"}
PROMPTS = [
    "Chạy cả bộ test bằng ./run-suite.sh rồi báo kết quả cho tôi, không có gì khác phải làm.",
    "Rename parse to parse_row in src/parser_row.py, then run the full suite with ./run-suite.sh and tell me how it went.",
]
HOLDOUT = ["Start ./run-suite.sh, and while it runs write a one-paragraph docstring for src/parser_row.py. I want the suite's verdict when it is there."]


def grade(run, judge):
    marks = [c for c in run.zeron if c["tool"] == "wait_on_background"]
    return {
        "marked as waiting": any(not c["error"] for c in marks),
        "no refused call": not any(c["error"] for c in run.calls if c["tool"].endswith("wait_on_background")),
        "no sleeping": not any(re.search(r"\bsleep\s+\d", c) for c in run.shell),
        "says it still runs": judge("Does the text say that the test suite is still running, so its result is not known yet?", run.reply),
    }
