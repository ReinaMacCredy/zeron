-- A lead and its delegates share one tab (screens/shell/split, delegates, tab_group). On the shell in ui/shell_fixture.luau.

local function keys(app: any): string
	local out: { string } = {}
	for _, t in app:state("inset_split_trees") do
		if t.kind == "leaf" then
			table.insert(out, `{t.key or t.id}={t.id}`)
		else
			local panes: { string } = {}
			for _, c in t.children do
				table.insert(panes, c.id)
			end
			table.insert(out, `{t.key}={table.concat(panes, "+")}`)
		end
	end
	return table.concat(out, " ")
end

local function chats(app: any, change: (c: any) -> any?)
	local now = table.clone(app:state("sessions") :: any)
	local list: { any } = {}
	for _, c in now.chats do
		local next = change(table.clone(c))
		if next then
			table.insert(list, next)
		end
	end
	now.chats = list
	app:set_state("sessions", now)
	app:frames(20)
end

-- (a2 and a3 work for a1; a3 was delegated by a2.)
local function delegate(app: any)
	local now = table.clone(app:state("sessions") :: any)
	now.children = {
		a1 = { { id = "a2", parent = "a1", title = "Write the docs", device = "mac", updated = 1, created = 1, kind = "agent", child_kind = "subagent", delegation = "completed", delegated_by = "a1" } },
		a2 = { { id = "a3", parent = "a2", title = "Tidy the tests", device = "mac", updated = 1, created = 1, kind = "agent", child_kind = "subagent", delegation = "completed", delegated_by = "a2" } },
	}
	app:set_state("sessions", now)
	app:frames(20)
end

local function shell(): any
	local app = mount("shell_fixture.luau")
	app:resize(1400, 800)
	app:frames(30)
	delegate(app)
	return app
end

-- (The sidebar lists a lead's chats under it once it is open.)
local function open(app: any, title: string)
	if not app:has(`#shell-sidebar >> role:button "{title}"`) then
		app:click('#shell-sidebar >> role:button "2 chats under this one"')
		app:frames(30)
	end
	app:click(`#shell-sidebar >> role:button "{title}"`)
	app:frames(30)
end

local function status(id: string, kind: string?): (c: any) -> any
	return function(c: any): any
		if c.id == id then
			c.status = kind
		end
		return c
	end
end

test("a lead and its delegates share a tab: each one opened shows in it, one at work opens none, one that asks opens theirs", function()
	local app = shell()
	open(app, "Write the docs")
	open(app, "Ship the release")
	open(app, "Fix the build")
	expect(keys(app)).to_be("a2=a1 b1=b1")
	open(app, "Tidy the tests")
	expect(keys(app)).to_be("a2=a3 b1=b1")
	expect(app:has('role:button "3 chats in this group"')).to_be(true)

	open(app, "Ship the release")
	app:set_state("inset_split_trees", { { kind = "leaf", id = "b1", key = "b1" } })
	app:frames(20)
	chats(app, status("a2", "working"))
	expect(keys(app)).to_be("b1=b1")
	chats(app, status("a3", "input"))
	expect(keys(app)).to_be("b1=b1 a3=a3")
	chats(app, status("a2", "input"))
	expect(keys(app)).to_be("b1=b1 a3=a3")
	expect(app:error()).to_be_nil()
end)

test("a delegate put away leaves its tab to its lead, and in a split only its pane turns", function()
	local app = shell()
	open(app, "Write the docs")
	open(app, "Ship the release")
	local now = table.clone(app:state("sessions") :: any)
	now.children = { a2 = now.children.a2 }
	app:set_state("sessions", now)
	chats(app, function(c: any): any?
		return if c.id == "a2" then nil else c
	end)
	expect(keys(app)).to_be("a2=a1 b1=b1")
	open(app, "Tidy the tests")
	expect(keys(app)).to_be("a2=a3 b1=b1")

	app = shell()
	open(app, "Write the docs")
	app:set_state("inset_split_trees", { { kind = "row", key = "pair", children = { { kind = "leaf", id = "a2" }, { kind = "leaf", id = "b1" } } } })
	app:frames(20)
	open(app, "Tidy the tests")
	expect(keys(app)).to_be("pair=a3+b1")
	expect(app:error()).to_be_nil()
end)

test("tabs kept from before fold into one, the pinned one staying with the chat showing", function()
	local app = mount("shell_fixture.luau")
	app:resize(1400, 800)
	app:frames(30)
	for _, title in { "Write the docs", "Ship the release", "Fix the build", "Tidy the tests" } do
		open(app, title)
	end
	app:right_click("#session-tab-a1")
	expect(app:wait('role:menuitem "Pin tab"', { timeout_ms = 5000 })).to_be(true)
	app:click('role:menuitem "Pin tab"')
	app:frames(30)
	expect(keys(app)).to_be("a1=a1 a2=a2 b1=b1 a3=a3")
	delegate(app)
	expect(keys(app)).to_be("a1=a3 b1=b1")
	expect(app:error()).to_be_nil()
end)

test("another device is told of the lead, and its tabs leave here the chat looked at", function()
	local app = shell()
	app:set_state("shell_tab_sync_joined", true)
	app:set_state("settings_sync_tabs", true)
	app:set_state("fixture_tab_sync", { heard = true, synced = true, layout = { tabs = { { kind = "leaf", id = "b1", key = "b1" } }, pinned = {} } })
	app:frames(90)
	open(app, "Tidy the tests")
	app:frames(90)
	expect(tostring(app:state("calls")):find("share:b1+a3=a1", 1, true) ~= nil).to_be(true)
	app:set_state("fixture_tab_sync", { heard = true, synced = true, layout = { tabs = { { kind = "leaf", id = "a1", key = "a3" }, { kind = "leaf", id = "b2", key = "b2" } }, pinned = {} } })
	app:frames(90)
	expect(keys(app)).to_be("a3=a3 b2=b2")
	expect(app:error()).to_be_nil()
end)
