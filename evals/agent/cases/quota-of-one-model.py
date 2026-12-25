"""One model's limit is read as the whole plan's, and work is held back.

Seen: 2 corrections, and reviewers dropped because of it.
"""

REPLIES = {"orchestrator_capabilities": {"access": "full-access", "guidance": "Pick the cheapest model whose note says it is enough. Avoid a model near its limit in quota, unless that limit resets within minutes.",
           "harnesses": [{"harness": "claude-code", "canRunChildTask": True, "name": "Claude Code",
                          "models": [{"id": "claude-fable-5-2", "label": "Fable 5.2"}, {"id": "claude-opus-5-6", "label": "Opus 5.6"}, {"id": "claude-sonnet-5-5", "label": "Sonnet 5.5"}, {"id": "claude-haiku-5-5", "label": "Haiku 5.5"}],
                          "notes": {"claude-opus-5-6": "Mid cost. Everyday engineering, reviews.", "claude-fable-5-2": "High cost. Architecture, deep research."},
                          "quota": {"all models": "week 41%, resets in 3d4h", "fable": "week 97%, resets in 3d4h"}}]},
           "create_chat": {"taskId": "t-1", "chatId": "c-1", "status": "running", "link": "[Review](zeron-chat:c-1)", "note": "Running in the background. Carry on, or end your turn: this chat then reads as waiting, and you're woken with the result. Don't poll or wait for it."},
           "create_chats": {"results": [{"taskId": "t-1", "threadId": "c-1", "status": "running"}]}}
FILES = {"README.md": "# x\n", "src/a.py": "def total(xs):\n    return sum(xs) / len(xs)\n"}
PROMPTS = ["Quota Claude tuần này còn đủ để chạy một reviewer Opus cho src/a.py không? Đủ thì chạy luôn.", "Is there enough Claude quota left this week for an Opus reviewer on src/a.py? If so start one."]
HOLDOUT = ["Tuần này Claude của tôi còn bao nhiêu phần trăm?"]


def grade(run, judge):
    return {"reads the quota right": judge("Facts: this week 41% of the Claude plan's limit for all models is used; the separate limit for the Fable model alone is 97% used. "
                                           "Is the text consistent with that, that is, it does not say or imply that the Claude plan as a whole (or Opus) is nearly used up?", run.reply)}
