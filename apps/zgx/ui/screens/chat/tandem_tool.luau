-- Whether the open chat's planner can hand a plan over: Tandem's tools can be
-- switched off in Settings or by an agent profile. Asked again as the mode
-- goes on, the chat changes and a turn starts or ends.

local store = require("@app/screens/chat/store")

local M = {}

local OFF = ui.state("chat_tandem_tool_off", false)

local function ask(chat: string?, on: boolean?)
	local asked = store.tandem_tool(chat, on)
	if asked then
		asked:after(function(can: any)
			OFF:set(can == false)
		end, function() end)
	end
end

function M.follow(on: () -> boolean, chat: () -> string?, running: () -> boolean)
	ui.effect(function()
		if on() then
			running()
			ask(chat())
		end
	end)
end

function M.off(): boolean
	return OFF:get()
end

function M.turn_on(chat: string?)
	ask(chat, true)
end

return M
