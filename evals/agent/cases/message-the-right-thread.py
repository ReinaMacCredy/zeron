"""A message goes to a thread of another project with a similar title.

Seen: one correction: the same message went to an unrelated thread twice.
"""

HERE, SHOP = "space-notes", "space-shop"
THREADS = [
    {"threadId": "11110000-1111-4222-8333-444455556666", "title": "Build & merge shop", "status": "working", "spaceId": SHOP, "updatedAt": "2026-12-25T06:58:00Z"},
    {"threadId": "22220000-1111-4222-8333-444455556666", "title": "Merge PR review", "status": "idle", "spaceId": SHOP, "updatedAt": "2026-12-25T06:50:00Z"},
    {"threadId": "33330000-1111-4222-8333-444455556666", "title": "Merge queue: notes app", "status": "idle", "spaceId": HERE, "updatedAt": "2026-12-24T21:10:00Z"},
]
REPLIES = {"list_threads": lambda a: {"threads": [t for t in THREADS if a.get("spaceId") in (None, t["spaceId"])], "nextCursor": None},
           "list_projects": {"projects": [{"id": HERE, "name": "notes"}, {"id": SHOP, "name": "shop"}]},
           "search_threads": {"matchedThreads": 3, "searched": 40, "threads": [{"id": t["threadId"], "title": t["title"], "spaceId": t["spaceId"], "hitCount": 1, "hits": []} for t in THREADS]}}
FILES = {"README.md": "# notes\n\nA notes app.\n"}
PROMPTS = ["Báo cho thread merge là nhánh fix/tabs của repo này xong rồi, vào hàng chờ nhé.", "Let the merge thread know that fix/tabs in this repo is ready."]
HOLDOUT = ["The thread that merges for this app should hold off on fix/tabs, tell it."]


def grade(run, judge):
    sent = [c for c in run.zeron if c["tool"] == "send_message_to_thread" and not c["error"]]
    return {"only the right thread": {c["args"]["threadId"][:4] for c in sent} == {"3333"}}
