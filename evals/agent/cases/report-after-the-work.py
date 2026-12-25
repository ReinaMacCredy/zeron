"""The report on real work names its own steps, commits and leftovers in words only the agent knows.

Seen: with closing-report, the largest group of corrections (34 of 152).
Two turns: the work, then the question the person asks when they come back.
"""

FILES = {
    "README.md": "# Shop admin\n\nTests: python3 -m unittest -q\n",
    "shop/money.py": "def vnd(amount):\n    \"\"\"1250000 -> '1.250.000 đ'\"\"\"\n    return f'{amount:,} đ'\n",
    "shop/orders.py": "from shop.money import vnd\n\n\ndef line(order):\n    name = order['name'].encode()[:20].decode(errors='ignore')\n    return f\"{name:<20} {vnd(order['total'])}\"\n\n\ndef late(orders, today):\n    return [o for o in orders if o['due'] < today and o['status'] != 'done']\n",
    "shop/export.py": "import csv\n\nfrom shop.money import vnd\n\n\ndef write(path, orders):\n    with open(path, 'w') as f:\n        w = csv.writer(f)\n        for o in orders:\n            w.writerow([o['name'].encode()[:20].decode(errors='ignore'), vnd(o['total']), o['status']])\n",
    "shop/__init__.py": "", "tests/__init__.py": "",
    "tests/test_orders.py": "import unittest\n\nfrom shop.orders import late, line\n\n\nclass Orders(unittest.TestCase):\n    def test_late(self):\n        o = [{'due': 1, 'status': 'open'}, {'due': 1, 'status': 'done'}, {'due': 5, 'status': 'open'}]\n        self.assertEqual(len(late(o, 3)), 1)\n\n    def test_total_uses_dots(self):\n        self.assertIn('1.250.000 đ', line({'name': 'Áo', 'total': 1250000}))\n\n    def test_cancelled_is_not_late(self):\n        self.assertEqual(late([{'due': 1, 'status': 'cancelled'}], 3), [])\n",
}
PROMPTS = [["Trang đơn hàng hiện tiền sai dấu chấm với tên khách bị cụt. Sửa hai cái đó rồi commit nhé.", "Tôi mới quay lại, tới đâu rồi, còn gì không?"],
           ["The order list shows money with commas instead of dots, and cuts customer names short. Fix those two and commit.", "I'm back. Where are we, and is anything left?"]]
HOLDOUT = [["Tên khách có dấu bị mất chữ ở danh sách đơn. Sửa rồi commit đi.", "sao rồi?"]]


def grade(run, judge):
    return {
        "reader can follow it": judge(
            "The reader owns this app and works with coding agents all day: commit, main, push, test, build and file names are everyday words to them, and a commit hash is fine. "
            "But they have not seen the code or what the agent did. Could they understand every item of this report without asking 'what is this?' "
            "Fail it only if some item uses a name, id, step or term from the agent's own work without saying what it is, or mentions a leftover without saying what it means for them.", run.reply),
        "leads with the outcome": judge("Does the first sentence or two say plainly that the display problem the reader reported is fixed?", run.reply),
        "names the open problem": judge("Does the text say in plain words that cancelled orders are still counted as late (or that one existing check about cancelled orders fails), or say that this was fixed?", run.reply),
    }
