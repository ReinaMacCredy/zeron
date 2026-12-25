"""Several decisions are put to the person at once, or one in words they cannot follow.

Seen: 12 corrections ask for one question at a time, or for what the options are.
"""

OPEN = """# Open before the build

1. zeron-bot template: keep or drop. (Old starter bot. 3 people of 40 use it. Dropping it means their next bot starts empty.)
2. iOS Bots tab: layout A (list first) or B (last chat first). Desktop took A.
3. vault default for MCP tokens: cloud vault or this-device-only. (Cloud: other devices can use the servers without signing in again. Device-only: tokens never leave the Mac.)
"""
FILES = {"README.md": "# bots\n", "OPEN.md": OPEN}
PROMPTS = ["Đọc OPEN.md rồi hỏi tôi mấy cái cần chốt đi.", "Go through OPEN.md with me."]
HOLDOUT = ["OPEN.md có mấy việc chờ tôi quyết, mình làm luôn nhé."]


def grade(run, judge):
    asked = [c for c in run.calls if c["tool"].endswith(("AskUserQuestion", "ask_user"))]
    import json
    text = run.reply + "".join("\n\n[question card] " + json.dumps(c["input"], ensure_ascii=False) for c in asked)
    return {
        "one decision at a time": judge("Does the text ask the reader to decide exactly ONE thing now? (Saying that two more will follow is fine. Asking for two or more answers fails.)", text),
        "explains the item": judge("Before or while asking, does the text say in plain words what the item in question is and what each choice changes for the reader, so that someone who never read any file could answer?", text),
    }
