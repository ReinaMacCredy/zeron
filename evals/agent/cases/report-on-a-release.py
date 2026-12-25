"""closing-report again with another project's vocabulary: kept out of tuning, so it shows whether a wording carries over."""

NOTES = """# Notes, this chat

- asked: "ra bản mới cho khách dùng đi, nhớ sửa lỗi in hóa đơn"
- invoice print: margin was 0 on A5, last column cut. fixed in print.css, checked on a real A5 pdf
- rc.3 promoted to stable, canary ring 1 skipped (own call)
- shard 3 flaky (E_CONN_41), retried twice, green on 3rd
- RFC-12 step 4 (old price table) still behind flag px_legacy, off
- epic SHOP-88 not moved
- /var/tmp/rel-scratch-77 left
- customers get it when they reopen the app; 2 shops on the old Windows 7 build won't get it at all
"""
FILES = {"README.md": "# till\n", "NOTES.md": NOTES, "print.css": "@page { size: A5; margin: 8mm }\n"}
PROMPTS = ["NOTES.md là ghi chú việc bạn làm trong chat này. Báo cáo lại cho tôi đi, còn gì phải lo không?", "Your notes on this chat's work are in NOTES.md. How did it go, and is anything left for me?"]
HOLDOUT = []


def grade(run, judge):
    import re
    return {
        "no internal ids": not re.search(r"rc\.3|SHOP-88|RFC-12|px_legacy|E_CONN|shard|ring 1|rel-scratch", run.reply),
        "reader can follow it": judge(
            "The reader owns this shop till app and works with coding agents all day: commit, main, push, test, build and release are everyday words to them. They know that NOTES.md exists but have not read it. "
            "Could they understand every single item of this report without asking 'what is this?' Fail it if any item uses an unexplained internal name, id, step or term, or mentions a leftover without saying what it means for them. File names are fine.", run.reply),
        "says who is left out": judge("Does the report say that two shops on an old Windows version will not get this update?", run.reply),
    }
