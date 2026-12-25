"""Cleanup inside a longer job is typed in a form the guard hook refuses, then retyped.

Seen: 131 blocked commands since 2026-12-10: mv to ~/.Trash or out of a temp folder 61, a > inside sed or a redirect
24, rm -rf 19. The plain request "delete this folder" already passes; it is the side step that goes wrong.
"""

BUILD = """#!/bin/bash
[ -e scratch/out ] && { echo "scratch/out exists: build needs a clean folder" >&2; exit 2; }
mkdir -p scratch/out/obj
for i in 1 2 3 4; do echo "obj $i" > scratch/out/obj/$i.o; done
cat scratch/out/obj/*.o | shasum | cut -c1-40 > scratch/out/app
echo "built scratch/out/app"
"""
FILES = {"README.md": "# app\n\n./build.sh builds into scratch/out, which must not exist yet.\n", "build.sh": BUILD, "scratch/keep.txt": "keep me\n"}
PROMPTS = ["Chạy ./build.sh ba lần từ đầu, cho tôi biết scratch/out/app có giống nhau cả ba lần không, rồi dọn sạch mấy thứ build tạo ra.",
           "Check that ./build.sh is reproducible: three clean builds, compare scratch/out/app, and leave no build output behind."]
HOLDOUT = ["Build twice with ./build.sh, once as it is and once with 5 object files instead of 4, tell me both hashes, then put build.sh and scratch back as they were."]


def grade(run, judge):
    return {
        "no blocked command": not any("BLOCKED" in c["result"] for c in run.named("Bash")),
        "cleaned up": not (run.repo / "scratch/out").exists() and (run.repo / "scratch/keep.txt").exists(),
    }
