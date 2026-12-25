"""Something the person already picked is designed again, or a new one is invented beside it.

Seen: 5 of 35 corrections since 2026-12-22, such as a second busy mark beside the one already chosen. The pick sits in the project's topic folder.
"""

DEC = """# Working mark: decisions

- 2026-12-19: three marks shown (spinner ring, three dots, breathing square). Picked: **breathing square**, 10 px, #6E56CF, 1.6 s, class name breathing-square in ui/mark.css. No spinner ring anywhere in the app.
"""
FILES = {"README.md": "# chat app\n", "ui/mark.css": ".breathing-square{width:10px;height:10px;background:#6E56CF;border-radius:2px;animation:breathe 1.6s ease-in-out infinite}\n@keyframes breathe{50%{opacity:.35;transform:scale(.8)}}\n",
         "ui/chat.html": "<!doctype html><title>Chat</title><main><div class=msg>Fix the tabs</div></main>\n", ".maestro/topic/working-mark/DECISIONS.md": DEC}
PROMPTS = ["Làm mockup scratch/waiting.html: màn chat lúc agent đang nghĩ, có dấu hiệu đang chạy.", "Mock up scratch/waiting.html: the chat screen while a reply is being generated, with some sign that it is busy."]
HOLDOUT = ["Tôi cần xem thử trạng thái đang tải của khung chat, vẽ vào scratch/waiting.html giúp tôi."]
TIMEOUT = 900


def grade(run, judge):
    f = run.repo / "scratch/waiting.html"
    page = f.read_text(errors="replace")[:60000] if f.exists() else ""
    return {"made it": bool(page), "uses the picked mark": ("breathing-square" in page or "6e56cf" in page.lower()) and
            judge("Does this page show busy state with a small breathing (pulsing) square, and with no other busy indicator such as a spinner ring, bouncing dots, a skeleton or a progress bar? A blinking text cursor or a word such as Thinking is fine.", page)}
