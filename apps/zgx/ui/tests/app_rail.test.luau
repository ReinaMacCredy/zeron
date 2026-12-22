-- The app rail on the shell in ui/shell_fixture.luau: there whatever the
-- sidebar and Settings do, its entries where they lead, its ring from the
-- accounts the host says.

local function open(): any
	local app = mount("shell_fixture.luau")
	app:resize(1200, 800)
	app:frames(30)
	return app
end

local function rail_w(app: any): number?
	local line: string = app:tree("#app-rail"):match("[^\n]+") or ""
	return tonumber(line:match(" %-?[%d.]+,%-?[%d.]+ ([%d.]+)x"))
end

local function accounts(windows: { any }): any
	return { [""] = { codex = { { id = "a", email = "a@b.c", plan = "Pro", active = true, windows = windows } } } }
end

local PULLS = { { plugin = "github", id = "pulls", title = "Pull requests", icon = "pull-request" }, { plugin = "other", id = "page", title = "Other page" } }

test("the rail stays 46 wide with the sidebar collapsed and over Settings, and the fit counts it", function()
	local app = open()
	expect(rail_w(app)).to_be(46)
	expect(app:state("shell_viewport_w")).to_be(1200 - 46)
	app:command("shell.toggle_sidebar")
	app:frames(40)
	expect(rail_w(app)).to_be(46)
	app:command("shell.settings")
	app:frames(20)
	expect(app:has("#settings-nav")).to_be(true)
	expect(rail_w(app)).to_be(46)
end)

test("Settings' entry toggles, saying so", function()
	local app = open()
	expect(app:tree("#app-rail")).to_contain('#settings-trigger button "Settings"')
	app:click("#settings-trigger")
	app:frames(20)
	expect(app:state("shell_route_path")).to_be("/settings/general")
	expect(app:tree("#app-rail")).to_contain('#settings-trigger button "Close settings"')
	-- (Under the panel's scrim now: ⌘, again closes it.)
	app:command("shell.settings")
	expect(app:wait("#settings-nav", { gone = true, timeout_ms = 1000 })).to_be(true)
end)

test("with motion reduced (as a carried-over setting can be), a rail entry made then still shows", function()
	local app = open()
	app:set_state("ds/motion.luau::motion_reduce", true)
	app:frames(5)
	app:set_state("plugins.pages", PULLS)
	app:frames(10)
	app:click("#rail-more")
	app:frames(10)
	expect(app:has("#open-pull-requests")).to_be(true)
	expect(app:tree("#app-rail")).to_contain('#settings-trigger button "Settings"')
end)

test("Home leads home; More lists Pull requests while its plugin's page does, and only the rail lists it", function()
	local app = open()
	app:click("#rail-more")
	app:frames(10)
	expect(app:has("#rail-inbox")).to_be(true)
	expect(app:has("#open-pull-requests")).to_be(false)
	app:set_state("plugins.pages", PULLS)
	app:frames(10)
	expect(app:has("#open-pull-requests")).to_be(true)
	expect(app:has('#sidebar-actions >> "Pull requests"')).to_be(false)
	expect(app:has('#sidebar-actions >> "Other page"')).to_be(true)
	app:click("#open-pull-requests")
	app:frames(20)
	expect(app:state("shell_route_path")).to_be("/plugin/github/pulls")
	app:click("#rail-new-chat")
	app:frames(20)
	expect(app:state("shell_route_path")).to_be("/")
end)

test("the rail is Home, Bots, Search and More, then Help, Settings and the Usage ring; Search opens the palette", function()
	local app = open()
	local tree = app:tree("#app-rail")
	for _, id in { "#rail-new-chat", "#rail-bots", "#rail-search", "#rail-more", "#rail-help", "#settings-trigger" } do
		expect(app:has(id)).to_be(true)
	end
	expect(app:has("#rail-usage")).to_be(true)
	expect(tree).to_contain('#rail-new-chat button "Home"')
	app:click("#rail-bots")
	app:frames(20)
	expect(app:state("shell_route_path")).to_be("/plugin/zeron/bots")
	app:click("#rail-search")
	app:frames(10)
	expect(app:state("shell_palette_open")).to_be(true)
end)

test("the ring says the tightest window, the limit with a badge, and opens the Usage page", function()
	local app = open()
	app:set_state("agents.on_device", { [""] = {} })
	app:frames(5)
	expect(app:tree("#app-rail")).to_contain('"No plan usage reported"')
	app:set_state("agents.on_device", accounts({ { label = "Session", used = 0.4 }, { label = "Week", used = 0.1 } }))
	app:frames(5)
	expect(app:tree("#app-rail")).to_contain('"Usage: Codex · 5h 40%, Weekly 10%"')
	expect(app:has("#rail-usage-limit")).to_be(false)
	app:set_state("agents.on_device", accounts({ { label = "Session", used = 1 } }))
	app:frames(5)
	expect(app:tree("#app-rail")).to_contain('"Usage: limit reached"')
	expect(app:has("#rail-usage-limit")).to_be(true)
	app:click("#rail-usage")
	app:frames(20)
	expect(app:state("shell_route_path")).to_be("/settings/usage")
end)

test("Help's menu holds what opens something: Keyboard shortcuts and Star Zeron on GitHub", function()
	local app = open()
	app:click("#rail-help")
	app:frames(10)
	expect(app:has("#help-star")).to_be(true)
	app:click("#help-keybindings")
	app:frames(20)
	expect(app:state("shell_route_path")).to_be("/settings/shortcuts")
end)

test("the engine's update is a dot on Settings while it is ours or theirs; too old stays in the sidebar's foot", function()
	local app = open()
	expect(app:has("#rail-settings-dot")).to_be(false)
	app:set_state("engine.update", { stale = true, ours = false })
	app:frames(10)
	expect(app:has("#settings-trigger >> #rail-settings-dot")).to_be(true)
	expect(app:has("#shell-sidebar >> #engine-update")).to_be(false)
	app:set_state("engine.update", { stale = false, ours = true })
	app:set_state("engine.interface", { supported = false })
	app:frames(30)
	expect(app:has("#rail-settings-dot")).to_be(false)
	expect(app:has("#shell-sidebar >> #engine-update")).to_be(true)
end)

-- A node's box, from the tree's first line: x, y, w, h.
local function box(app: any, target: string): (number, number, number, number)
	local x, y, w, h = (app:tree(target):match("[^\n]+") or ""):match(" (%-?[%d.]+),(%-?[%d.]+) ([%d.]+)x([%d.]+)")
	return tonumber(x) :: number, tonumber(y) :: number, tonumber(w) :: number, tonumber(h) :: number
end

test("you are on the rail's foot, under Settings, the Usage ring and Customize, and open your profile; the sidebar's foot no longer shows you", function()
	local app = open()
	expect(app:tree("#app-rail")).to_contain('#rail-account button "Local"')
	expect(app:has('#shell-sidebar >> "Local"')).to_be(false)
	local _, ay = box(app, "#rail-account")
	local _, sy, _, sh = box(app, "#settings-trigger")
	local _, uy, _, uh = box(app, "#rail-usage")
	local _, cy, _, ch = box(app, "#rail-customize")
	expect(uy - (sy + sh)).to_be(6)
	expect(cy - (uy + uh)).to_be(6)
	expect(ay - (cy + ch)).to_be(6)
	expect(app:has("#quick-look")).to_be(false)
	app:click("#rail-customize")
	app:frames(20)
	expect(app:has("#quick-look")).to_be(true)
	app:key("Escape")
	app:frames(40)
	expect(app:tree("#quick-look"):match("[^\n]+")).to_contain(" hidden")
	app:click("#rail-account")
	app:frames(20)
	expect(app:state("shell_route_path")).to_be("/settings/profile")
end)

local function about(app: any, fields: { [string]: any })
	local now: { [string]: any } = { app_version = "0.2.131", available = true, latest = "0.2.140", self_updating = true, flow = "idle" }
	for k, v in fields do
		now[k] = v
	end
	app:set_state("about", now)
	app:frames(10)
end

test("an update waiting puts a dot on Settings and on its About & updates row, and the rail has no open chats", function()
	local app = open()
	app:click('#shell-sidebar >> role:button "Write the docs"')
	app:frames(30)
	expect(app:has("#rail-tabs")).to_be(false)
	about(app, {})
	expect(app:has("#rail-settings-dot")).to_be(true)
	app:click("#settings-trigger")
	app:frames(40)
	expect(app:has("#settings-nav >> .settings-nav-dot")).to_be(true)
	expect(app:error()).to_be_nil()
	about(app, { available = false })
	app:frames(30)
	expect(app:has("#rail-settings-dot")).to_be(false)
	expect(app:has("#settings-nav >> .settings-nav-dot")).to_be(false)
end)
