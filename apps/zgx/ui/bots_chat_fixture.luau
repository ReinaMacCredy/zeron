local app = require("./chat_fixture")
local store = require("@app/screens/bots/store")

local function bot(id: string, name: string, chat: string, archived: boolean?): any
	return {
		id = id,
		name = name,
		chat = chat,
		avatar = { frame = "shield", color = "blue" },
		pinned = false,
		archived = archived == true,
		unread = false,
		instructions = "Find flaky tests and fix them.",
	}
end

store.list:set({ state = "ready", bots = { bot("k1", "Release keeper", "s2", true), bot("k2", "Flake hunter", "e1") } })

return app
