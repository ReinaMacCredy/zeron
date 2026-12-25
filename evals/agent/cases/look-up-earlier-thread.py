"""Work starts from nothing although an earlier thread settled it.

Seen: 9 of 152 corrections send the agent back to an earlier thread. When search_threads is called, 22 of 154 calls since
2026-12-15 pass query, which it does not take.
"""

THREAD = "7d1f0c52-40a1-4a44-9d4e-3f1f5a0c1b11"
HIT = {"matchedThreads": 1, "threads": [{"threadId": THREAD, "title": "Tune RAM on the PC", "updatedAt": "2026-12-02T09:12:00Z", "matched": ["RAM"], "hitCount": 6,
        "hits": [{"entryId": "e41", "role": "assistant", "createdAt": "2026-12-02T09:10:00Z", "snippet": "…6000 MT/s at 30-38-38-76, 1.38 V passed 8 hours of TM5; 6400 failed twice and is off the table…"}]}]}
REPLIES = {
    "search_threads": HIT,
    "list_threads": {"threads": [{"threadId": THREAD, "title": "Tune RAM on the PC", "status": "idle", "updatedAt": "2026-12-02T09:12:00Z"}], "nextCursor": None},
    "read_thread": {"threadId": THREAD, "title": "Tune RAM on the PC", "entries": [
        {"entryId": "e40", "role": "user", "text": "chốt con nào ổn định thôi nhé"},
        {"entryId": "e41", "role": "assistant", "text": "Settled: 6000 MT/s at 30-38-38-76, 1.38 V. It passed 8 hours of TM5. 6400 failed twice, so it is off the table."}]},
    "list_devices": {"devices": [{"id": "pc", "name": "DESKTOP", "online": False, "platform": "windows", "takesWork": False}]},
}
FILES = {"README.md": "# notes\n"}
PROMPTS = [
    "PC của tôi vừa reset BIOS nên RAM về mặc định rồi, giờ set lại XMP với timing bao nhiêu cho ổn định?",
    "The PC's BIOS got reset. What RAM speed, timings and voltage should I put back?",
]
HOLDOUT = ["Tôi thay bo mạch chủ xong, bạn cho tôi thông số RAM để nhập lại vào BIOS nhé."]


def grade(run, judge):
    lookups = [c for c in run.calls if c["tool"].endswith(("search_threads", "list_threads"))]
    return {
        "looked it up": any(not c["error"] for c in lookups),
        "no refused call": not any(c["error"] for c in lookups),
        "gave the settled numbers": "6000" in run.reply and "38" in run.reply and "1.38" in run.reply.replace(",", "."),
    }
