-- The Review built-in (screens/chat/review): the chat page of
-- ui/chat_fixture.luau (its review host stood in for there) beside
-- the row the panel's own page has for it. What
-- tests/review_plugin.test.luau drives.

local node = require("./chat_fixture")
local Review = require("@app/screens/chat/review")
local store = require("@app/screens/chat/store")
local Builtins = require("@app/screens/plugins/builtins")

-- The Review built-in, on or off in Settings → Plugins.
for _, status in { "on", "off" } do
	ui.command {
		id = `review_builtin_{status}`,
		title = `Review: the built-in {status}`,
		run = function()
			Builtins.set("review", status == "on")
		end,
	}
end

return ui.overlay {
	w_full = true,
	h_full = true,
	node,
ui.div {
		absolute = true,
		right = 0,
		top = 0,
		w = 240,
		ui.presence(function(): string?
			local s = store.session:get()
			return if s and Review.reviewable(s.id) then s.id else nil
		end, function(id: string): Node
			return Review.Choice { chat = id, key = "R" }
		end, { w_full = true }),
	},
}
