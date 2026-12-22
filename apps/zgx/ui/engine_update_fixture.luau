-- The engine's update (screens/engine/update) as the rail's dot, About & updates'
-- row and the sidebar foot's chip say it, over a made-up host:
-- `engine.update` as the test sets it, the restart noted in
-- `test_engine_restarts`, the sessions' chats as `test_engine_chats` says.
-- Driven by tests/engine_update.test.luau.

ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local Update = require("@app/screens/engine/update")
local rail = require("@app/screens/shell/rail")
local updates = require("@app/screens/shell/updates")
local sessions = require("@account/sessions") :: any

ui.actions {
	appearance = function() end,
}

local restarts = ui.state("test_engine_restarts", 0)
Update.call_restart = function(): any
	restarts:set(restarts:peek() + 1)
	return { after = function() end }
end

local chats = ui.state("test_engine_chats", {} :: { any })
ui.effect(function()
	sessions.now:set({ state = "ready", chats = chats:get(), archived = {}, devices = {}, projects = {} })
end)

return ui.row {
	h_full = true,
	rail.Rail(),
	ui.column {
		w = 240,
		p = "$space.2",
		Update.Watch(),
		Update.Notice(),
	},
	ui.column { w = 500, p = "$space.2", updates.Engine {} },
}
