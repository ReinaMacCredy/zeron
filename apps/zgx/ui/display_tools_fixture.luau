ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local T = require("@ds/transcript")

local messages = ui.shared("transcript_messages", {} :: { any })
local sent = ui.state("visual_sent", "")

return ui.component(function(): Node
	return ui.column {
		id = "conversation",
		w_full = true,
		h_full = true,
		T.Transcript {
			messages = messages,
			on_visual_send = function(text: string, title: string): boolean
				sent:set(`{text} | {title}`)
				return true
			end,
		},
		ui.text {
			function(): string
				return sent:get()
			end,
			id = "visual-sent",
			literal = true,
		},
	}
end)({})
