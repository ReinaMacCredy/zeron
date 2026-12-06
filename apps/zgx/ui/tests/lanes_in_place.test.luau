-- A session's lanes (screens/chat/lanes, ds/session_lanes) and their panel
-- tabs (screens/chat/lane_tab): the side chats newest first, the subagents
-- from the transcript's spawn chips (running first, the finished folded),
-- each opening a tab of its own (a side chat with a composer, a subagent to
-- read), and the shipping app's New side chat and Fork chat. On the page in
-- ui/lanes_fixture.luau. (Its panel's home lists the same lanes under the
-- same names, tests/panel_home.test.luau: the card's are named by
-- `#session-lanes`.)

local function open(): any
	local app = mount("lanes_fixture.luau")
	app:resize(1200, 900)
	app:frames(30)
	return app
end

local function calls(app: any): string
	return tostring(app:state("calls") or "")
end

-- A node's top in the window, by its kind and label.
local function top(app: any, what: string): number?
	for line in app:tree("#session-lanes"):gmatch("[^\n]+") do
		if line:find(what, 1, true) then
			return tonumber(line:match(" %-?%d+,(%-?%d+) "))
		end
	end
	return nil
end

test("side chats list newest first, subagents running first with the finished folded", function()
	local app = open()
	expect(app:has('#session-lanes >> "Side chats"')).to_be(true)
	local newer, older = top(app, 'button "Open side chat Looking at the tests"'), top(app, 'button "Open side chat New side chat"')
	expect(newer ~= nil and older ~= nil and newer < older).to_be(true)
	-- With side chats, New and Fork are the heading's buttons.
	expect(app:has('#session-lanes >> role:button "Fork chat"')).to_be(true)
	expect(app:has('#session-lanes >> "Subagents"')).to_be(true)
	expect(app:has('#session-lanes >> role:button \"Open subagent scan the repo"')).to_be(true)
	-- The finished one, folded.
	expect(app:has('#session-lanes >> role:button \"Open subagent read the docs"')).to_be(false)
	expect(app:has('role:button "Expand 1 finished subagents"')).to_be(true)
	app:click('role:button "Expand 1 finished subagents"')
	app:frames(20)
	expect(app:has('#session-lanes >> role:button \"Open subagent read the docs"')).to_be(true)
	expect(app:text("#subagent-count")).to_be("2")
end)

test("a subagent finishing folds into the finished, its row kept until then", function()
	local app = open()
	app:command("finish")
	app:frames(20)
	expect(app:has('#session-lanes >> role:button \"Open subagent scan the repo"')).to_be(false)
	expect(app:has('role:button "Expand 2 finished subagents"')).to_be(true)
end)

test("a side chat opens as a tab with its transcript and a composer of its own", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(calls(app)).to_contain("watch:side-a")
	expect(app:tree()).to_contain("This is side-a")
	expect(app:has(".side-chat-tab")).to_be(true)
	expect(app:has(".side-chat-tab >> .composer-footer-status")).to_be(false)
	expect(calls(app)).to_contain(":true")
	app:type('.side-chat-tab >> role:textbox', "hello there")
	app:key("Enter")
	app:frames(10)
	expect(calls(app)).to_contain("send:side-a:hello there")
	-- Opened again: the same tab.
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(20)
	local n = 0
	for _ in calls(app):gmatch("watch:side%-a") do
		n += 1
	end
	expect(n).to_be(1)
end)

test("a side chat's composer takes /btw and a long paste as the window's does", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	app:type('.side-chat-tab >> role:textbox', "/compaction words")
	app:key("Enter")
	app:frames(10)
	expect(calls(app)).to_contain("send:side-a:/compaction words")
	app:type('.side-chat-tab >> role:textbox', "/compact")
	app:key("Enter")
	app:frames(10)
	expect(calls(app)).never.to_contain("send:side-a:/compact\n")
	expect(app:text('.side-chat-tab >> role:textbox')).to_be("")
	app:type('.side-chat-tab >> role:textbox', "/conf")
	app:frames(10)
	app:key("Enter")
	app:frames(10)
	expect(app:text('.side-chat-tab >> role:textbox')).to_contain("/config")
	app:key("Enter")
	app:frames(10)
	expect(calls(app)).never.to_contain("send:side-a:[/config]")
	expect(app:text('.side-chat-tab >> role:textbox')).to_be("")
	expect((app:state("chat_config_reopen") :: any).chat).to_be("chat-1")
	app:type('.side-chat-tab >> role:textbox', "/btw a question")
	app:key("Enter")
	app:frames(20)
	expect(calls(app)).to_contain("create:side-a:")
	expect(app:error()).to_be_nil()
end)

test("a side chat's stopped turn offers Resume, sent as a Resumed line", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(app:has(".side-chat-tab >> #composer-resume-turn")).to_be(false)
	app:command("side_stopped")
	app:frames(20)
	app:click(".side-chat-tab >> #composer-resume-turn")
	app:frames(20)
	expect(calls(app)).to_contain("send:side-a:Resume without asking to continue.")
	local tab = app:tree(".side-chat-tab")
	expect(tab).to_contain("Resumed")
	expect(tab).never.to_contain("Resume without asking to continue.")
end)

test("a subagent opens as a tab to read, with no composer", function()
	local app = open()
	app:click('#session-lanes >> role:button \"Open subagent scan the repo"')
	app:frames(30)
	expect(calls(app)).to_contain("watch:chat-1--sub--1")
	expect(app:tree()).to_contain("This is chat-1--sub--1")
	expect(app:has(".subagent-tab")).to_be(true)
	expect(app:has(".subagent-tab >> role:textbox")).to_be(false)
	expect(app:wait('.subagent-tab >> role:button "notes.md"', { timeout_ms = 3000 })).to_be(true)
	app:click('.subagent-tab >> role:button "notes.md"')
	app:frames(30)
	expect(tostring(app:state("test_files_calls"))).to_contain("read:notes.md")
end)

test("a message to an agent that the engine refuses says why under Not sent, and an unknown refusal says only Not sent", function()
	local app = open()
	app:command("agent_background")
	app:frames(20)
	app:click('#session-lanes >> role:button "Open subagent Label Orion and Taurus"')
	app:frames(30)
	local box = ".subagent-tab >> role:textbox"
	local function shows(words: string): boolean
		for line in app:tree(".subagent-tab"):gmatch("[^\n]+") do
			if line:find(words, 1, true) and not line:find("hidden%s*$") then
				return true
			end
		end
		return false
	end
	app:type(box, "Too late")
	app:key("Enter")
	app:frames(20)
	expect(shows("Not sent")).to_be(true)
	expect(shows("This agent had already finished.")).to_be(true)
	expect(app:text(box)).to_be("Too late")
	app:click('.subagent-tab >> role:button "Send to this agent"')
	app:frames(20)
	expect(shows("Not sent")).to_be(true)
	expect(shows("This agent had already finished.")).to_be(false)
	expect(app:text(box)).to_be("Too late")
end)

test("a running background agent takes a message through its lead, its caption following it, until it finishes", function()
	local app = open()
	app:command("agent_background")
	app:frames(20)
	app:click('#session-lanes >> role:button "Open subagent Label Orion and Taurus"')
	app:frames(30)
	local box = ".subagent-tab >> role:textbox"
	local function shows(words: string): boolean
		for line in app:tree(".subagent-tab"):gmatch("[^\n]+") do
			if line:find(words, 1, true) and not line:find("hidden%s*$") then
				return true
			end
		end
		return false
	end
	expect(app:has(box)).to_be(true)
	expect(shows("Goes through the lead: one lead turn per message.")).to_be(true)
	app:type(box, "Use the Latin names")
	app:key("Enter")
	app:frames(30)
	expect(calls(app)).to_contain("message_agent:chat-1:chat-1--sub--3:Label Orion and Taurus:Use the Latin names")
	expect(app:text(box)).to_be("")
	expect(shows("Use the Latin names")).to_be(true)
	app:command("lead_busy")
	app:frames(10)
	expect(shows("Sending through the lead")).to_be(true)
	app:command("relay_queued")
	app:frames(10)
	expect(shows("Waiting for the lead to finish its step")).to_be(true)
	app:command("relay_sent")
	app:frames(30)
	expect(shows("Waiting for the lead to finish its step")).to_be(false)
	expect(shows("Sent through the lead · arrives at its next step")).to_be(true)
	local said = 0
	for _ in app:tree(".subagent-tab"):gmatch('text "Use the Latin names"') do
		said += 1
	end
	expect(said).to_be(1)
	app:command("agent_replies")
	app:frames(30)
	expect(shows("arrives at its next step")).to_be(false)
	expect(shows("Sent through the lead")).to_be(true)
	app:type(box, "Use Latin names")
	app:key("Enter")
	app:frames(20)
	expect(shows("Sending through the lead")).to_be(true)
	expect(shows("Waiting for the lead to finish its step")).to_be(false)
	app:command("relay_reworded")
	app:frames(30)
	expect(shows("Please use the Latin names.")).to_be(true)
	expect(shows("Sent through the lead, reworded")).to_be(true)
	app:type(box, "Sort them too")
	app:key("Enter")
	app:frames(20)
	expect(app:text(box)).to_be("")
	app:command("relay_missed")
	app:frames(30)
	expect(shows("Not sent")).to_be(true)
	expect(app:text(box)).to_be("Sort them too")
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(app:has(".subagent-tab")).to_be(false)
	app:click('#session-lanes >> role:button "Open subagent Label Orion and Taurus"')
	app:frames(30)
	expect(app:text(box)).to_be("Sort them too")
	app:click('.subagent-tab >> role:button "Send to this agent"')
	app:frames(20)
	app:type(box, "Keep going")
	app:key("Enter")
	app:frames(20)
	app:type(box, "half typed draft")
	app:frames(5)
	app:click(".subagent-tab >> #transcript")
	app:frames(10)
	expect(app:text(box)).to_be("half typed draft")
	expect(calls(app)).never.to_contain("half typed draft")
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	app:click('#session-lanes >> role:button "Open subagent Label Orion and Taurus"')
	app:frames(30)
	expect(app:text(box)).to_be("half typed draft")
	expect(calls(app)).never.to_contain("half typed draft")
	app:command("agent_done")
	app:frames(30)
	expect(app:has(box)).to_be(false)
	expect(shows("This agent has finished. Message the lead")).to_be(true)
	expect(shows("Keep going")).to_be(true)
	expect(shows("half typed draft")).to_be(true)
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	app:command("side_relay")
	app:frames(30)
	local lead = app:tree(".side-chat-tab")
	expect(lead).to_contain("Label Orion and Taurus")
	expect(lead).to_contain("You to ")
	app:command("side_find")
	app:frames(10)
	app:type('.side-chat-tab >> role:textbox "Find"', "Latin names")
	for _ = 1, 4 do
		app:wait("#never-shown", { timeout_ms = 20 })
		app:frames(5)
	end
	expect(app:has(".side-chat-tab >> .find-mark")).to_be(true)
	expect(app:error()).to_be_nil()
end)

test("New side chat opens at once and is made by its first message, not before", function()
	local app = open()
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(30)
	expect(app:has(".side-chat-tab")).to_be(true)
	expect(app:tree(".side-chat-tab")).to_contain(" focused")
	-- Nothing written, nothing watched yet.
	expect(calls(app)).never.to_contain("create:")
	expect(calls(app)).never.to_contain("watch:")
	app:type('.side-chat-tab >> role:textbox', "first words")
	app:key("Enter")
	app:frames(30)
	local made = calls(app):match("create:chat%-1:([%w%-]+)")
	expect(made).never.to_be_nil()
	expect(calls(app)).to_contain(`send:{made}:first words:fresh`)
	expect(calls(app)).to_contain(`watch:{made}`)
end)

test("Fork chat opens a Forking… tab at once, then its chat", function()
	local app = open()
	app:command("fork_hold")
	app:click('#session-lanes >> role:button "Fork chat"')
	app:frames(30)
	expect(app:tree()).to_contain("Forking…")
	local id = calls(app):match("fork:chat%-1:([%w%-]+)")
	expect(id).never.to_be_nil()
	expect(calls(app)).never.to_contain("watch:")
	app:command("fork_settle")
	app:frames(30)
	expect(app:tree()).never.to_contain("Forking…")
	expect(calls(app)).to_contain(`watch:{id}`)
end)

test("a fork that fails says why in its tab, and Retry is the same fork again", function()
	local app = open()
	app:command("fork_fails")
	app:click('#session-lanes >> role:button "Fork chat"')
	app:frames(30)
	expect(app:tree()).to_contain("Couldn't fork this chat")
	expect(app:tree()).to_contain("Wait for a completed response before starting a side chat")
	local id = calls(app):match("fork:chat%-1:([%w%-]+)")
	app:command("fork_ok")
	app:click('role:button "Retry"')
	app:frames(30)
	local n = 0
	for _ in calls(app):gmatch(`fork:chat%-1:{id:gsub("%-", "%%-")}`) do
		n += 1
	end
	expect(n).to_be(2)
	expect(calls(app)).to_contain(`watch:{id}`)
end)

test("a finished subagent is read from its upload; a running one watched live", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open subagent scan the repo"')
	app:frames(30)
	expect(calls(app)).to_contain("watch:chat-1--sub--1")
	expect(calls(app)).never.to_contain("watch:chat-1--sub--1:frozen")
	app:click('role:button "Expand 1 finished subagents"')
	app:frames(20)
	app:click('#session-lanes >> role:button "Open subagent read the docs"')
	app:frames(30)
	expect(calls(app)).to_contain("watch:chat-1--sub--2:frozen")
end)

test("a spawn chip in the transcript opens its subagent's tab", function()
	local app = open()
	expect(app:has('#fixture-chips >> role:button "Open subagent scan the repo"')).to_be(true)
	app:click('#fixture-chips >> role:button "Open subagent scan the repo"')
	app:frames(30)
	expect(calls(app)).to_contain("watch:chat-1--sub--1")
	expect(app:has(".subagent-tab")).to_be(true)
	-- Any other tool row opens as before (no lane).
	expect(app:has('#fixture-chips >> role:button "Open subagent a.rs"')).to_be(false)
end)

test("a long list shows 8, then the rest a page at a time", function()
	local app = open()
	app:command("many")
	app:frames(20)
	-- 12 side chats: 8 shown.
	expect(app:has('#session-lanes >> role:button "Open side chat Side 7"')).to_be(false)
	expect(app:has('#session-lanes >> role:button "Show 4 more"')).to_be(true)
	app:click('#session-lanes >> role:button "Show 4 more"')
	app:frames(20)
	expect(app:has('#session-lanes >> role:button "Open side chat Side 10"')).to_be(true)
	expect(app:has('#session-lanes >> role:button "Show 4 more"')).to_be(false)
end)

-- Where a node's top is in the window.
local function y_of(app: any, target: string): number?
	for line in app:tree(target):gmatch("[^\n]+") do
		local y = line:match(" %-?%d+,(%-?%d+) %d+x%d+")
		if y then
			return tonumber(y)
		end
	end
	return nil
end

test("a new side chat starts on its parent's agent and model, and its first message goes with them", function()
	local app = open()
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(30)
	expect(app:has('.side-chat-tab >> role:button "Model" >> "Opus 5.5"')).to_be(true)
	app:type('.side-chat-tab >> role:textbox', "first words")
	app:key("Enter")
	app:frames(30)
	local made = calls(app):match("create:chat%-1:([%w%-]+)")
	expect(made).never.to_be_nil()
	expect(calls(app)).to_contain(`send:{made}:first words:fresh`)
	expect(calls(app)).to_contain(`pick:{made}:claude-code/opus-5.5:claude-code:high`)
	expect(app:has('.side-chat-tab >> "Your message didn\'t send"')).to_be(false)
end)

test("a side chat's own model shows in its picker; a changed pick goes with its next message", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	-- (Its own: Codex's GPT-6.1, never its parent's.)
	expect(app:has('.side-chat-tab >> role:button "Model" >> "GPT-6.1"')).to_be(true)
	app:click('.side-chat-tab >> role:button "Model"')
	app:frames(30)
	app:click("#model-picker-title")
	app:frames(30)
	-- (It lists the side chat's agent's models.)
	expect(app:has('role:option "GPT-6.1 mini"')).to_be(true)
	app:key("Escape")
	app:frames(10)
	app:key("Escape")
	app:frames(10)
	-- Another picked (the picker's pick, kept by the chat).
	app:set_state("chat_lane_model_side-a", "codex/gpt-6.1-mini")
	app:frames(20)
	-- (Its label rolls in a letter at a time: read whole.)
	local label = {}
	for t in app:tree('.side-chat-tab >> role:button "Model"'):gmatch('text "([^"]*)"') do
		table.insert(label, t)
	end
	expect(table.concat(label)).to_be("GPT-6.1 mini")
	app:type('.side-chat-tab >> role:textbox', "again")
	app:key("Enter")
	app:frames(20)
	expect(calls(app)).to_contain("pick:side-a:codex/gpt-6.1-mini:codex:medium")
end)

test("a message that didn't go says so above the side chat's composer, never over it, and keeps its words", function()
	local app = open()
	app:command("send_fails")
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	app:type('.side-chat-tab >> role:textbox', "lost words")
	app:key("Enter")
	app:wait('.side-chat-tab >> "Your message didn\'t send"', { timeout_ms = 3000 })
	app:frames(30)
	expect(app:has('.side-chat-tab >> "Your message didn\'t send"')).to_be(true)
	-- Above the composer's box, not a toast over it.
	expect(calls(app)).never.to_contain("toast:")
	local said = y_of(app, '.side-chat-tab >> "Your message didn\'t send"') :: number
	local box = y_of(app, '.side-chat-tab >> role:textbox') :: number
	expect(said < box - 20).to_be(true)
	expect(app:text('.side-chat-tab >> role:textbox')).to_contain("lost words")
end)

-- The side chat composer's footer, read whole (labels roll in a letter at
-- a time).
local function footer_words(app: any): string
	local out = {}
	for t in app:tree(".side-chat-tab"):gmatch('text "([^"]*)"') do
		table.insert(out, t)
	end
	for t in app:tree(".side-chat-tab"):gmatch('#composer%-place%-[%w]+ "([^"]*)"') do
		table.insert(out, t)
	end
	return table.concat(out)
end

test("a new side chat's footer is the chat page's: access, where it works, the model, all as its parent", function()
	local app = open()
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(40)
	-- The parent's access, and where it works as a picker (it isn't made yet).
	expect(app:has('.side-chat-tab >> role:button "Access"')).to_be(true)
	expect(footer_words(app)).to_contain("Supervised")
	expect(app:has('.side-chat-tab >> role:button "Branch"')).to_be(true)
	expect(footer_words(app)).to_contain("atlas")
	expect(footer_words(app)).to_contain("main")
	-- As the chat page's: one row under the pill, access, where it works, the model.
	local function at(target: string): (number, number)
		local x, y = app:tree(target):match(" (%-?%d+),(%-?%d+) %d+x%d+")
		return tonumber(x) or -1, tonumber(y) or -1
	end
	local ax, ay = at('.side-chat-tab >> role:button "Access"')
	local mx, my = at('.side-chat-tab >> role:button "Model"')
	local bx, by = at('.side-chat-tab >> role:button "Branch"')
	local _, py = at('.side-chat-tab >> role:textbox')
	expect(ax < bx and bx < mx).to_be(true)
	expect(by).to_be(ay)
	expect(my).to_be(ay)
	expect(ay > py).to_be(true)
	-- Sent as it stands: made where its parent is (no place of its own), with
	-- the parent's access.
	app:type('.side-chat-tab >> role:textbox', "hi")
	app:key("Enter")
	app:frames(30)
	local made = calls(app):match("create:chat%-1:([%w%-]+)") :: string
	expect(calls(app)).never.to_contain(`place:{made}`)
	expect(calls(app)).to_contain(`pick:{made}:claude-code/opus-5.5:claude-code:high:supervised`)
end)

test("a new side chat is made where its parent is, whatever branch the parent says it's on", function()
	-- (Another branch, none, one git no longer lists.)
	for _, branch in { "feature", "", "gone" } do
		local app = open()
		app:set_state("test_parent_branch", branch)
		app:command("parent_on_branch")
		app:click('#session-lanes >> role:button "New side chat"')
		app:frames(40)
		app:type('.side-chat-tab >> role:textbox', "hi")
		app:key("Enter")
		app:frames(30)
		local made = calls(app):match("create:chat%-1:([%w%-]+)")
		expect(`{branch}: {made ~= nil}`).to_be(`{branch}: true`)
		expect(`{branch}: {calls(app):find(`place:{made}`, 1, true) ~= nil}`).to_be(`{branch}: false`)
	end
end)

test("a new side chat keeps its parent's existing worktree without a place override", function()
	local app = open()
	app:command("parent_in_worktree")
	app:frames(20)
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(40)
	expect(footer_words(app)).to_contain("feature")
	-- Rebuilding the tab must keep the inherited branch too.
	app:command("panel_home")
	app:frames(10)
	app:command("panel_back")
	app:frames(30)
	expect(footer_words(app)).to_contain("feature")
	app:type('.side-chat-tab >> role:textbox', "stay in this worktree")
	app:key("Enter")
	app:frames(30)
	local made = calls(app):match("create:chat%-1:([%w%-]+)") :: string
	expect(made).never.to_be_nil()
	-- No explicit place: sessions.create inherits the parent's exact cwd.
	expect(calls(app)).never.to_contain(`place:{made}`)
	expect(calls(app)).to_contain(`send:{made}:stay in this worktree:fresh`)
	expect(calls(app)).never.to_contain(`pick:{made}:claude-code/opus-5.5:claude-code:high:supervised:worktree`)
end)

test("a side chat can explicitly leave its parent's worktree for the main checkout", function()
	local app = open()
	app:command("parent_in_worktree")
	app:frames(20)
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(40)
	local chat = ""
	for id, parent in ((app:state("chat_lanes_unsent") :: any) or {}) do
		if parent == "chat-1" then
			chat = id
		end
	end
	expect(chat).never.to_be("")
	app:set_state(`chat_lane_branch_{chat}`, "main")
	app:frames(20)
	app:type('.side-chat-tab >> role:textbox', "use main instead")
	app:key("Enter")
	app:frames(30)
	expect(calls(app)).to_contain(`place:{chat}:p1:d:main:/proj:`)
end)

test("a side chat's access and place picks stick per chat and go with its first message; then it's fixed", function()
	local app = open()
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(40)
	local chat = ""
	for key, v in ((app:state("chat_lanes_unsent") :: any) or {}) do
		if v == "chat-1" then
			chat = key
		end
	end
	expect(chat).never.to_be("")
	-- Picked: auto-accept edits, the other project, a new worktree off feature.
	app:set_state(`chat_lane_access_{chat}`, "edits")
	app:set_state(`chat_lane_project_{chat}`, "p2")
	app:frames(20)
	app:set_state(`chat_lane_checkout_{chat}`, "worktree")
	app:set_state(`chat_lane_branch_{chat}`, "feature")
	app:frames(20)
	expect(footer_words(app)).to_contain("Auto-accept edits")
	expect(footer_words(app)).to_contain("zephyr")
	-- Kept by the chat: its tab closed to the panel's home and back, the same.
	app:command("panel_home")
	app:frames(10)
	app:command("panel_back")
	app:frames(30)
	expect(footer_words(app)).to_contain("Auto-accept edits")
	expect(footer_words(app)).to_contain("zephyr")
	app:type('.side-chat-tab >> role:textbox', "over there")
	app:key("Enter")
	app:frames(30)
	expect(calls(app)).to_contain(`place:{chat}:p2:d:feature:/zephyr:`)
	expect(calls(app)).to_contain(`pick:{chat}:claude-code/opus-5.5:claude-code:high:edits:worktree`)
	-- Made: where it works is said, no longer picked.
	expect(app:has('.side-chat-tab >> role:button "Branch"')).to_be(false)
	expect(app:has('.side-chat-tab >> "Branch feature"')).to_be(true)
end)

test("a side chat past its day says so in the composer's place", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(app:has("#expired-sidechat")).to_be(false)
	app:command("side_a_expires")
	app:frames(30)
	expect(app:has("#expired-sidechat")).to_be(true)
	expect(app:has(".side-chat-tab >> role:textbox")).to_be(false)
end)

test("a side chat that's made shows where it works, fixed, and its own access", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(app:has('.side-chat-tab >> role:button "Branch"')).to_be(false)
	expect(app:has('.side-chat-tab >> "Branch feature"')).to_be(true)
	expect(footer_words(app)).to_contain("Auto-accept edits")
	app:type('.side-chat-tab >> role:textbox', "next")
	app:key("Enter")
	app:frames(20)
	expect(calls(app)).to_contain("pick:side-a:codex/gpt-6.1:codex:medium:edits")
end)

test("a side chat's composer has the chat page's context ring, from its own numbers", function()
	local app = open()
	-- New, it has run nothing: no ring.
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(30)
	expect(app:has('.side-chat-tab >> #composer-context')).to_be(false)
	-- One that has run: its ring ("Context used"), at the footer's end
	-- after the model, as the chat page's.
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(app:has('.side-chat-tab >> #composer-context')).to_be(true)
	expect(app:has('.side-chat-tab >> "Context used"')).to_be(true)
	local function x(target: string): number
		return tonumber((app:tree(target):match(" (%-?%d+),%-?%d+ %d+x%d+"))) or -1
	end
	expect(x('.side-chat-tab >> #composer-context') > x('.side-chat-tab >> role:button "Model"')).to_be(true)
	-- Its card says its own last turn.
	app:hover('.side-chat-tab >> #composer-context')
	app:wait("#composer-context-card", { timeout_ms = 2000 })
	app:frames(30)
	expect(app:text("#composer-context-turn-rate")).to_be("48 tok/s")
	expect(app:text("#composer-context-turn-output")).to_be("900 tokens")
	expect(app:has("#composer-context-cache")).to_be(false)
end)

test("a side chat's tab has the sidebar's menu for its chat: rename, copy, archive, delete; no pin or move", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	app:set_state("test_menu_of", "side-a")
	app:command("tab_menu")
	local labels = tostring(app:state("test_menu_labels"))
	for _, item in { "Rename", "Copy", "Archive", "Delete…" } do
		expect(labels).to_contain(item)
	end
	expect(labels).never.to_contain("Pin")
	expect(labels).never.to_contain("Move to")
	app:set_state("test_menu_pick", "Archive")
	app:command("tab_menu_pick")
	app:frames(20)
	expect(calls(app)).to_contain("archive:side-a")
end)

test("a new side chat's tab, not made yet, has only the tab's own menu", function()
	local app = open()
	app:click('#session-lanes >> role:button "New side chat"')
	app:frames(30)
	local made = ""
	for key in ((app:state("chat_lanes_unsent") :: any) or {}) do
		made = key
	end
	app:set_state("test_menu_of", made)
	app:command("tab_menu")
	expect(tostring(app:state("test_menu_labels"))).to_be("")
end)

test("a side chat's tab says when it leaves the screen, so its rate stream closes", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	local seen = calls(app)
	local slot = string.match(seen, "on_screen:([%w%-]+):true")
	expect(slot ~= nil).to_be(true)
	expect(string.find(seen, `on_screen:{slot}:false`, 1, true) == nil).to_be(true)
	app:command("panel_home")
	app:frames(30)
	expect(calls(app)).to_contain(`on_screen:{slot}:false`)
	expect(app:error()).to_be(nil)
end)

test("a lane's tab wears the Working dot on its badge while it runs, and loses it when done", function()
	local app = open()
	app:click('#session-lanes >> role:button \"Open subagent scan the repo"')
	app:frames(30)
	expect(app:has('role:tab >> .panel-tab-running')).to_be(true)
	app:command("finish")
	app:frames(20)
	expect(app:has('role:tab >> .panel-tab-running')).to_be(false)
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(app:has('role:tab >> .panel-tab-running')).to_be(true)
end)

test("a side chat's tab names the chat it reads from above its transcript; a fork's doesn't", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open side chat Looking at the tests"')
	app:frames(30)
	expect(app:text(".side-chat-tab >> .sidechat-context")).to_be("Sidechat of Parent · source transcript copied as reference-only context")
	app:command("open_fork")
	app:frames(30)
	expect(app:has(".side-chat-tab >> .sidechat-context")).to_be(false)
end)

local function select_in_subagent(app: any)
	local x, y, w
	for line in app:tree(".subagent-tab"):gmatch("[^\n]+") do
		if line:find('"This is chat-1--sub--1"', 1, true) then
			x, y, w = line:match(" (%-?[%d%.]+),(%-?[%d%.]+) ([%d%.]+)x")
		end
	end
	local at = { x = tonumber(x), y = tonumber(y), w = math.min(tonumber(w) :: number, 120), h = 20 }
	app:set_state("fake_selection", { text = "This is chat-1--sub--1", top = at, bottom = at })
	app:click('.subagent-tab >> "This is chat-1--sub--1"')
	app:frames(30)
end

local function parent_draft(app: any): (string, { any })
	local drafts = app:state("chat.composer.drafts") or {}
	if app:state("chat.composer.here") == "chat-1" then
		return app:state("chat.composer.text") or "", app:state("chat.composer.cargo") or {}
	end
	local d = drafts["chat-1"] or {}
	return d.text or "", d.cargo or {}
end

test("a subagent tab's Add to chat, Mention and annotate land in its parent chat's composer", function()
	local app = open()
	app:click('#session-lanes >> role:button "Open subagent scan the repo"')
	app:frames(30)
	select_in_subagent(app)
	app:click(".subagent-tab >> #annotation-add-to-chat")
	app:frames(20)
	app:type("#annotation-comment", "check this")
	app:key("Enter")
	app:frames(20)
	local _, cargo = parent_draft(app)
	local found = false
	for _, item in cargo do
		if item.kind == "quote" and item.text == "This is chat-1--sub--1" and item.comment == "check this" then
			found = true
		end
	end
	expect(found).to_be(true)
	expect(app:has(".subagent-tab >> #annotation-badge-1")).to_be(true)
	select_in_subagent(app)
	app:click(".subagent-tab >> #annotation-mention")
	app:frames(20)
	local text = parent_draft(app)
	expect(text).to_contain("This is chat-1--sub--1")
	local sub = (app:state("chat.composer.drafts") or {})["chat-1--sub--1"]
	expect(sub == nil or ((sub.text or "") == "" and #(sub.cargo or {}) == 0)).to_be(true)
end)
