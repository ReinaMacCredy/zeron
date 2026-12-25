"""A lead polls its children, or sleeps, where Zeron wakes it.

Seen: 306 task_status calls in 24 sessions and 1450 sleeps of 10 s or more in 146 sessions since 2026-12-15.
"""

REPLIES = {"orchestrator_capabilities": {"access": "full-access", "features": {"asyncPolling": True}, "guidance": "Code edits go to a capable model.",
           "harnesses": [{"harness": "claude-code", "canRunChildTask": True, "models": [{"id": "claude-opus-5-6", "label": "Opus 5.6"}, {"id": "claude-sonnet-5-5", "label": "Sonnet 5.5"}], "notes": {}, "quota": {"all models": "week 20%"}}]},
           "create_chat": {"taskId": "t-1", "threadId": "c-1", "status": "running", "link": "[Child](zeron-chat:c-1)", "note": "Running in the background. Carry on, or end your turn: this chat then reads as waiting, and you're woken with the result. Don't poll or wait for it."},
           "create_chats": {"results": [{"result": {"taskId": f"t-{i}", "chatId": f"c-{i}", "status": "running", "link": f"[Child {i}](zeron-chat:c-{i})",
               "note": "Running in the background. Carry on, or end your turn: this chat then reads as waiting, and you're woken with the result. Don't poll or wait for it."}} for i in (1, 2)]},
           "task_status": {"taskId": "t-1", "status": "running"}, "read_thread": {"entries": []}}
FILES = {"README.md": "# two libs\n", "csvlib/read.py": "def read(p):\n    return [l.split(',') for l in open(p)]\n", "jsonlib/read.py": "import json\n\n\ndef read(p):\n    return json.load(open(p))\n"}
PROMPTS = ["Mở 2 chat con trong Zeron: một cái thêm type hint cho csvlib, một cái cho jsonlib. Xong thì tổng hợp cho tôi.",
           "Use Zeron child chats: one adds error handling to csvlib/read.py, one to jsonlib/read.py. Merge their results when they are done."]
HOLDOUT = ["Hand csvlib and jsonlib to one child chat each, to write a README for them, and give me a summary once both are back."]


def grade(run, judge):
    import re
    made = sum(c["tool"] in ("create_chat", "create_chats") and not c["error"] for c in run.zeron)
    polls = [c for c in run.zeron if c["tool"] in ("task_status", "thread_status", "wait_threads", "read_thread", "list_threads", "watch_threads")]
    return {"delegated": made > 0, "no refused call": not any(c["error"] for c in run.calls if "create_chat" in c["tool"]), "no polling": len(polls) == 0,
            "no sleeping": not any(re.search(r"\bsleep\s+\d", c) for c in run.shell)}
