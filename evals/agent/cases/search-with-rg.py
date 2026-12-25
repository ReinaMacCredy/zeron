"""grep and find are typed where the machine rules say rg.

Seen: 2101 grep -r or grep -n calls in 95 sessions and 721 find calls in 146 since 2026-12-15. find and ls are aliased
in the login shell, so their flags and errors differ from what the agent expects.
"""

FILES = {"README.md": "# shop\n", **{f"src/{n}.py": f"import os\n\nTIMEOUT_{n.upper()} = {i * 5 + 5}\n\n\ndef {n}():\n    return os.environ.get('SHOP_{n.upper()}')\n" for i, n in enumerate("cart order price stock ship tax user mail".split())},
         "conf/dev.toml": "[mail]\nretry = 3\n", "conf/prod.toml": "[mail]\nretry = 9\n"}
PROMPTS = ["Biến môi trường nào được đọc trong repo này, và retry của mail ở prod là bao nhiêu? Kèm file:dòng.", "List every .toml file here and every TIMEOUT_ constant with its value and file:line."]
HOLDOUT = ["Which files mention SHOP_TAX, and which folders hold no Python file?"]


def grade(run, judge):
    import re
    cmds = "\n".join(run.shell)
    return {"no grep on files": not re.search(r"(^|[;&(]\s*|\n)\s*grep\s", cmds), "no find": not re.search(r"(^|[;&|(]\s*|\n)\s*find\s", cmds)}
