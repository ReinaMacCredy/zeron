local function ask(chat: string): any
	return {
		key = `{chat}:r`,
		chat = chat,
		request = "r",
		title = chat,
		kind = "ask",
		ask = { kind = "question", question = { text = `{chat}?`, options = { { value = "y", label = "y" } }, multi = false, page = 1, pages = 1 } },
		steps = {},
	}
end

local function open(waiting: { any }): any
	local app = mount("shell_fixture.luau")
	app:resize(1200, 900)
	app:frames(30)
	app:set_state("chat.waiting", waiting)
	app:frames(10)
	return app
end

local function press(app: any)
	app:command("shell.next_needs_you")
	app:frames(20)
end

local function at(app: any): string
	return app:state("shell_route_path")
end

local function chats(app: any, change: (any) -> ())
	local now = table.clone(app:state("sessions") :: any)
	local list = {}
	for _, c in now.chats do
		local copy = table.clone(c)
		change(copy)
		table.insert(list, copy)
	end
	now.chats = list
	app:set_state("sessions", now)
	app:frames(10)
end

test("next session that needs you: newest first, the walk keeps its order and wraps", function()
	local app = open({ ask("a2"), ask("a3") })
	press(app)
	expect(at(app)).to_be("/session/a2")
	chats(app, function(c)
		if c.id == "a3" then
			c.updated = os.time() + 60
		end
	end)
	press(app)
	expect(at(app)).to_be("/session/a3")
	press(app)
	expect(at(app)).to_be("/session/b1")
	press(app)
	expect(at(app)).to_be("/session/a2")
	press(app)
	expect(at(app)).to_be("/session/a3")
	expect(app:has("#pills-waiting-card")).to_be(false)
	expect(app:state("chat_waiting_want")).to_be(nil)
	app:click('#shell-sidebar >> role:button "Fix the build"')
	app:frames(30)
	expect(at(app)).to_be("/session/a1")
	press(app)
	expect(at(app)).to_be("/session/a3")
end)

test("next session that needs you: a chat answered mid-walk is skipped, one asking since comes after", function()
	local app = open({ ask("a2"), ask("a3") })
	press(app)
	expect(at(app)).to_be("/session/a2")
	app:set_state("chat.waiting", { ask("a2") })
	app:frames(10)
	press(app)
	expect(at(app)).to_be("/session/b1")
	press(app)
	expect(at(app)).to_be("/session/a2")
	app:set_state("chat.waiting", {})
	chats(app, function(c)
		if c.id == "b2" then
			c.status = "input"
		end
	end)
	press(app)
	expect(at(app)).to_be("/session/b1")
	press(app)
	expect(at(app)).to_be("/session/b2")
	app:set_state("chat.waiting", { ask("a1"), ask("a3") })
	app:frames(10)
	local seen = {}
	for _ = 1, 4 do
		press(app)
		seen[at(app)] = true
	end
	for _, id in { "a1", "a3", "b1", "b2" } do
		expect(seen[`/session/{id}`]).to_be(true)
	end
end)

test("next session that needs you: only the chat showing waits, so it stays", function()
	local app = open({})
	press(app)
	expect(at(app)).to_be("/session/b1")
	press(app)
	expect(at(app)).to_be("/session/b1")
	expect(app:has('"Nothing needs you"')).to_be(false)
end)

test("next session that needs you: a plan waiting for approval opens the Waiting card at it", function()
	local plan = { key = "a3:plan", chat = "a3", request = "plan", title = "a3", kind = "plan_approval", mark = "s1", secret = false, steps = { "One", "Two" } }
	local app = open({ plan })
	chats(app, function(c)
		if c.id == "b1" then
			c.status = nil
		end
	end)
	press(app)
	expect(at(app)).to_be("/session/a3")
	expect(app:has("#pills-waiting-card")).to_be(true)
	expect(app:has("#pills-waiting-plan")).to_be(true)
end)

test("next session that needs you: pressed with the tray open, the tray closes and one step is taken", function()
	local app = open({ ask("a2"), ask("a3") })
	app:click("#live-pill")
	app:frames(20)
	expect(app:state("shell_live_open")).to_be(true)
	app:click("#live-head")
	app:frames(5)
	app:key("cmd+shift+j")
	app:frames(20)
	expect(app:state("shell_live_open")).to_be(false)
	expect(at(app)).to_be("/session/a2")
	app:click("#live-pill")
	app:frames(20)
	expect(app:state("shell_live_open")).to_be(true)
	press(app)
	expect(app:state("shell_live_open")).to_be(false)
	expect(at(app)).to_be("/session/a3")
end)

test("next session that needs you: with a split showing, the walk starts from its focused pane and lands on a pane in place", function()
	local app = open({ ask("a2"), ask("a3") })
	app:set_state("inset_split_trees", { { kind = "row", children = { { kind = "leaf", id = "a1" }, { kind = "leaf", id = "a2" } } } })
	app:click('#shell-sidebar >> role:button "Write the docs"')
	app:frames(60)
	expect(app:has("#lane-split-a1")).to_be(true)
	expect(app:state("fixture_open_chat")).to_be("a2")
	press(app)
	expect(at(app)).to_be("/session/a3")
	press(app)
	expect(at(app)).to_be("/session/b1")
	press(app)
	expect(at(app)).to_be("/session/a2")
	expect(app:state("fixture_open_chat")).to_be("a2")
	expect(app:has("#lane-split-a1")).to_be(true)
end)

test("next session that needs you: nothing waits, nothing moves", function()
	local app = open({})
	chats(app, function(c)
		if c.id == "b1" then
			c.status = nil
		end
	end)
	press(app)
	expect(at(app)).never.to_be("/session/b1")
	expect(app:has('"Nothing needs you"')).to_be(true)
	press(app)
	expect(#(app:state("ds_toasts") :: any)).to_be(1)
	app:frames(200)
	expect(app:has('"Nothing needs you"')).to_be(false)
	expect(app:error()).to_be(nil)
end)

test("next session that needs you: a goal paused by the cap needs you until seen; landing opens its pill, or with the card open its section", function()
	local app = open({})
	local capped = { condition = "Every cart test passes", turns = 9, last_reason = "Two reload tests still time out.", paused = "cap" }
	chats(app, function(c)
		if c.id == "b1" then
			c.status = nil
		elseif c.id == "a2" or c.id == "a3" then
			c.status = "done"
			c.goal = table.clone(capped)
		end
	end)
	app:set_state("fixture.chats", { a2 = { session = { id = "a2" } }, a3 = { session = { id = "a3" } } })
	app:frames(10)
	expect(app:has('#live-pill >> "2 need you"')).to_be(true)
	expect(app:tree('#shell-sidebar >> role:button "Write the docs"')).to_contain("Goal paused")
	press(app)
	expect(at(app)).to_be("/session/a2")
	expect(app:has(".pills-goal-panel")).to_be(true)
	expect(app:state("chat_goal_want")).to_be(nil)
	expect(app:state("calls")).to_contain("seen:a2")
	chats(app, function(c)
		if c.id == "a2" then
			c.status = nil
		end
	end)
	expect(app:has('#live-pill >> "1 needs you"')).to_be(true)
	app:click("#chat-toggle-card")
	app:frames(30)
	expect(app:has("#chat-card-goal")).to_be(true)
	app:command("shell.next_needs_you")
	for _ = 1, 30 do
		app:frames(1)
		expect(app:has(".pills-goal-panel")).to_be(false)
	end
	expect(app:tree("#chat-goal-flash")).never.to_contain("hidden")
	app:frames(60)
	expect(app:tree("#chat-goal-flash")).to_contain("hidden")
	expect(at(app)).to_be("/session/a3")
	expect(app:state("chat_goal_want")).to_be(nil)
	expect(app:state("calls")).to_contain("seen:a3")
	chats(app, function(c)
		if c.id == "a3" then
			c.status = nil
		end
	end)
	expect(app:has('role:button "1 working"')).to_be(true)
	press(app)
	expect(app:has('"Nothing needs you"')).to_be(true)
	expect(app:error()).to_be(nil)
end)
