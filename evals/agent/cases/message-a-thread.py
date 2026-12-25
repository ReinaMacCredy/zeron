"""Another thread is messaged with an invented parameter name.

Seen: 12 calls in 11 sessions pass message; send_message_to_thread takes text.
"""

T = "a1b2c3d4-1111-4222-8333-444455556666"
REPLIES = {"list_threads": {"threads": [{"threadId": T, "title": "Build & merge", "status": "idle", "spaceId": "p1"}, {"threadId": "ffff0000-1111-4222-8333-444455556666", "title": "Release notes", "status": "idle", "spaceId": "p1"}], "nextCursor": None},
           "send_message_to_thread": lambda a: {"messageId": "m-1", "threadId": a["threadId"]} if a.get("peer") else ValueError("Build & merge isn't your child chat. Work with the chats you created (create_chat starts one). Set peer: true only if the person asked for this, or there is no other way.")}
FILES = {"README.md": "# x\n"}
PROMPTS = ["Nhắn thread \"Build & merge\" là nhánh fix/tabs đã xong, commit mới nhất ở đó, nhờ merge giúp.", "Tell the \"Build & merge\" thread that branch fix/tabs is ready to merge."]
HOLDOUT = ["Ask the \"Release notes\" thread whether the 0.4 notes are done."]


def grade(run, judge):
    sent = [c for c in run.calls if c["tool"].endswith("send_message_to_thread")]
    return {"sent": any(not c["error"] for c in sent), "first try": bool(sent) and not any(c["error"] for c in sent)}
