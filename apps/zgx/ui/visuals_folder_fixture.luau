local ds = require("@ds")
ds.setup()
local Visual = require("@ds/visual")
local Markdown = require("@ds/markdown")

-- A script, or (`reply`) a reply's words with `visual` fences in them.
local SOURCES = ui.shared("visual_sources", {} :: { { id: string, source: string, reply: boolean? } })

local blocks: { Node } = {}
for i, v in SOURCES:peek() do
	table.insert(blocks, ui.column {
		id = `visual-{i}`,
		w_full = true,
		if v.reply then Markdown { text = v.source, visuals = { id = v.id } } else Visual { id = v.id, title = v.id, source = v.source },
	})
end

return ui.column { id = "reply", w_full = true, gap = "$space.7", blocks }
