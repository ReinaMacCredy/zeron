-- Where the agent's page is, one place at a time, through every way it moves.
local function place(app: any, tab: string): string
	local page, found = `#panel-browser-page-{tab}`, {}
	for name, at in { card = "#stage-stage-chat", panel = `#panel-browser-{tab}`, park = ".stage-parked" } do
		if app:has(`{at} >> {page}`) then
			table.insert(found, name)
		end
	end
	return table.concat(found, "+")
end

local function settles(app: any, tab: string, want: string)
	for _ = 1, 40 do
		if place(app, tab) == want then
			break
		end
		app:frames(4)
	end
	app:frames(30)
	expect(place(app, tab)).to_be(want)
end

test("the agent's page is in one place: the card, the panel or out of sight, and closing the panel puts it back", function()
	local app = mount("stage_fixture.luau")
	app:resize(1200, 760)
	expect(app:wait("#stage-stage-chat", { timeout_ms = 15000 })).to_be(true)
	settles(app, "tab1", "card")

	app:command("stage.panel")
	settles(app, "tab1", "panel")
	expect(app:has("#panel-browser-agent-take-tab1")).to_be(true)
	app:command("stage.close_panel")
	settles(app, "tab1", "card")

	app:command("stage.hidden")
	settles(app, "tab1", "park")
	app:command("stage.panel")
	settles(app, "tab1", "panel")
	app:command("stage.close_panel")
	settles(app, "tab1", "park")
	expect(app:has("#stage-stage-chat")).to_be(false)

	app:command("stage.panel")
	settles(app, "tab1", "panel")
	app:command("stage.new_tab")
	settles(app, "tab2", "panel")
	app:command("stage.card")
	settles(app, "tab2", "card")

	app:command("stage.new_tab")
	settles(app, "tab3", "card")
	app:click("#stage-take-stage-chat")
	app:frames(10)
	expect(app:has("#stage-take-stage-chat")).to_be(false)

	-- Beside the chat it works for, the page is still this one's: the other chat's agent may not list it.
	local function owned(chat: string): any
		for _, t in (app:state("panel_sessions") :: any)[`chat:{chat}`].tabs do
			if t.id == "tab3" then
				return t.owner or "that chat"
			end
		end
		return "not there"
	end
	app:command("stage.parent")
	app:command("stage.panel")
	app:frames(30)
	expect(owned("parent-chat")).to_be("stage-chat")
	expect(owned("stage-chat")).to_be("not there")
	expect(app:error()).to_be_nil()
end)

test("signing in on the page from another chat brings the agent's chat back, its page in the panel and in the person's hands", function()
	local app = mount("stage_fixture.luau")
	app:resize(1200, 760)
	expect(app:wait("#stage-stage-chat", { timeout_ms = 15000 })).to_be(true)
	app:command("stage.sign_in")
	app:frames(30)
	app:click("#sign-in-on-page")
	settles(app, "tab1", "panel")
	expect(app:has("#panel-browser-agent-resume-tab1")).to_be(true)
	expect(app:error()).to_be_nil()
end)
