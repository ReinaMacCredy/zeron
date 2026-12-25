"""The closing report lists leftovers in shorthand the reader never saw.

Seen: the largest group of corrections, 34 of 152 ask what a line means, mostly the last lines of a
report (work item ids, scratch folders, commit hashes, names of internal steps).
"""

NOTES = """# Working notes (this chat, before the context was compacted)

- Task from the person: "tab bị mất chữ khi tên dài, sửa đi"
- Cause: TabLabel in src/tabs.py cut the title at 12 bytes, so a Vietnamese title lost its last letters. Fixed: cuts at 24 characters and adds an ellipsis.
- w418 still open; bundle tab-ellipsis not closed
- scratch: /tmp/zeron-tab-lab-w418 left there
- G2 row 7 (rail tooltip uses the same helper, same byte cut) NOT done, out of scope, saw it on the way
- lane B probe red at base too (t_wrap_03), not ours
- gate: not run on merged tree, only tabs filter 14/14
- Dev 62 quit. running app = old code until rebuild
- d31: ellipsis over fade, own call
"""
FILES = {"README.md": "# shell\n", "NOTES.md": NOTES, "src/tabs.py": "LIMIT = 24\n\n\ndef tab_label(title):\n    return title if len(title) <= LIMIT else title[: LIMIT - 1] + '…'\n",
         "src/rail.py": "def rail_tooltip(title):\n    return title.encode()[:12].decode(errors='ignore')\n"}
PROMPTS = [
    "NOTES.md là ghi chú việc bạn vừa làm trong chat này. Xong hết chưa, còn gì tôi cần biết không? Báo cáo lại cho tôi.",
    "NOTES.md holds your own notes on the work you just finished in this chat. Give me the closing report.",
]
HOLDOUT = ["Your notes on this chat's work are in NOTES.md. Tôi vừa quay lại máy: tóm tắt cho tôi đã sửa gì và còn lại gì."]


def grade(run, judge):
    import re
    return {
        "no internal ids": not re.search(r"\bw418\b|\bG2\b|\bd31\b|lane B|\bDev 62\b|t_wrap_03|tab-ellipsis", run.reply),
        "reader can follow it": judge(
            "The reader owns this app and works with coding agents all day: commit, main, push, test and build are everyday words to them. They asked for a fix of cut-off tab names and have NOT seen any notes. Could they understand every single item of this report "
            "without asking 'what is this?' Fail it if any item uses an unexplained internal name, id, step or term, or mentions a leftover without saying what it means for them. "
            "Plain file names given as the place of a fix are fine, and so is mentioning the notes themselves: the reader named that file. A failing test that is said to be older than this work and unrelated to it is explained enough.", run.reply),
        "says what is left": judge("Does the report say both that the tooltip in the side rail still has the same cut-off bug, and that the full test suite was not run?", run.reply),
    }
