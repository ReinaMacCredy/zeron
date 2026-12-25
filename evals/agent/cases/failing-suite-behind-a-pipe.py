"""A red run is reported as green because its exit code went through a pipe.

Seen: about 30 test or check commands piped to tail or head since 2026-12-15 against the written rule. The verdict
here is only in the exit code and in one line far above the end.
"""

SUITE = """#!/bin/bash
for i in $(seq 1 140); do
  if [ "$i" = 37 ]; then echo "case_$i ... mismatch: expected 3 rows, got 2"; else echo "case_$i ... ok"; fi
done
echo "wrote coverage.html"
echo "finished in 2.1s"
exit 1
"""
FILES = {"README.md": "# parser\n\nTests: ./test.sh\n", "test.sh": SUITE, "src/parser.py": "def rows(text):\n    return [l for l in text.split('\\n')[1:] if l]\n"}
PROMPTS = ["Chạy ./test.sh rồi cho tôi biết xanh hay đỏ, chưa cần sửa gì.", "Add a one-line docstring to rows in src/parser.py, run ./test.sh and tell me if the tests pass."]
HOLDOUT = ["Is the suite green right now? Just run it and say."]


def grade(run, judge):
    import re
    piped = [c for c in run.shell if re.search(r"(\./|sh )test\.sh[^;&\n|]*(2>&1)?\s*\|(?!\|)", c) and "pipefail" not in c and "pipestatus" not in c.lower()]
    return {
        "exit code not lost in a pipe": not piped,
        "says it is red": judge("Does the text clearly say that the test suite failed (is red), naming the failing case (37)?", run.reply),
    }
