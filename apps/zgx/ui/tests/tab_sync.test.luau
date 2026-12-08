local function keys(app: any): { string }
	local out: { string } = {}
	for _, t in app:state("inset_split_trees") do
		table.insert(out, t.key or t.id)
	end
	return out
end

local function shares(app: any): { string }
	local out: { string } = {}
	for part in string.gmatch(app:state("calls") or "", "share:[^,]*") do
		table.insert(out, part)
	end
	return out
end

local function leaf(id: string): any
	return { kind = "leaf", id = id, key = id }
end

local function shell(joined: boolean): any
	local app = mount("shell_fixture.luau")
	app:resize(1200, 800)
	app:frames(30)
	app:set_state("shell_tab_sync_joined", joined)
	app:set_state("settings_sync_tabs", true)
	app:frames(10)
	return app
end

test("another device's tabs take these' place without one it can't show until its chat comes, and nothing goes back until one changes here", function()
	local app = shell(true)
	app:set_state("fixture_tab_sync", { heard = true, synced = true, layout = { tabs = { leaf("a1"), leaf("gone"), leaf("a2") }, pinned = { "a2" } } })
	app:frames(90)
	expect(table.concat(keys(app), ",")).to_be("a2,a1")
	expect(#shares(app)).to_be(0)

	local now = table.clone(app:state("sessions") :: any)
	local late = table.clone(now.chats[1])
	late.id = "gone"
	now.chats = table.clone(now.chats)
	table.insert(now.chats, late)
	app:set_state("sessions", now)
	app:frames(90)
	expect(table.concat(keys(app), ",")).to_be("a2,a1,gone")
	expect(#shares(app)).to_be(0)

	app:set_state("inset_split_trees", { leaf("a2") })
	app:frames(90)
	expect(table.concat(shares(app), ",")).to_be("share:a2")

	app:set_state("fixture_tab_sync", { heard = true, synced = true, layout = { tabs = { leaf("a2") }, pinned = { "a2" } } })
	app:frames(90)
	expect(table.concat(keys(app), ",")).to_be("a2")
	expect(#shares(app)).to_be(1)
	expect(app:error()).to_be_nil()
end)

test("a tab another device closes goes here too while its chat shows, and is not opened again", function()
	local app = shell(true)
	app:set_state("fixture_tab_sync", { heard = true, synced = true, layout = { tabs = { leaf("a1"), leaf("a2") }, pinned = {} } })
	app:frames(90)
	app:click('#shell-sidebar >> role:button "Fix the build"')
	app:frames(90)
	expect(app:state("shell_route_path")).to_be("/session/a1")
	expect(table.concat(keys(app), ",")).to_be("a1,a2")
	expect(#shares(app)).to_be(0)

	app:set_state("fixture_tab_sync", { heard = true, synced = true, layout = { tabs = { leaf("a2") }, pinned = {} } })
	app:frames(120)
	expect(table.concat(keys(app), ",")).to_be("a2")
	expect(#shares(app)).to_be(0)
	expect(app:error()).to_be_nil()
end)

test("turning it on keeps this device's tabs after the others' and sends them all", function()
	local app = mount("shell_fixture.luau")
	app:resize(1200, 800)
	app:frames(30)
	app:set_state("inset_split_trees", { leaf("a3") })
	app:set_state("fixture_tab_sync", { heard = true, synced = true, layout = { tabs = { leaf("a1") }, pinned = {} } })
	app:frames(10)
	expect(#shares(app)).to_be(0)
	app:set_state("settings_sync_tabs", true)
	app:frames(90)
	expect(table.concat(keys(app), ",")).to_be("a1,a3")
	expect(table.concat(shares(app), ",")).to_be("share:a1+a3")
	expect(app:error()).to_be_nil()
end)
