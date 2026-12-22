ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local Updates = require("@app/screens/shell/updates")

return ui.column {
	w_full = true,
	h_full = true,
	gap = "$space.3",
	p = "$space.3",
	ui.row {
		gap = "$space.3",
		items = "center",
		ui.div { relative = true, w = 16, h = 16, Updates.Dot { id = "updates-dot", absolute = true, right = 0, top = 0 } },
		ui.text {
			id = "updates-waiting",
			function(): string
				return Updates.waiting() or ""
			end,
		},
		Updates.All {},
	},
	ui.show(Updates.listed, Updates.List {}),
	require("@ds/toast").Host {},
}
