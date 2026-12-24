-- The live card of a turn in the browser or in the Mac's apps
-- (ds/control_card), on ui/chat_fixture.luau's `control_turn`; the test gives
-- the engine's record, as src/control_session.rs shares it.

local ROW, CARD = "#control-row-ctl-a", "#control-card-ctl-a"
local LABELS = { "Opened shop.example", "Read the page", "Clicked “Add to cart”" }

local function session(state: string, done: number, doing: string?): any
	local steps = {}
	for i = 1, done do
		table.insert(steps, { seq = i - 1, label = LABELS[i], at = "shop.example", outcome = "ok", startedMs = i * 1000, endedMs = i * 1000 + 800, picture = true })
	end
	if doing then
		table.insert(steps, { seq = done, label = doing, at = "shop.example", outcome = "running", startedMs = (done + 1) * 1000, picture = false })
	end
	return { chatId = "s2", turn = "ctl-u", version = 1, state = state, place = { kind = "browser", tab = "t1", origin = "https://shop.example" }, steps = steps, dropped = 0 }
end
local function set(app: any, now: any?, live: boolean?)
	app:set_state("control_sessions", { s2 = { heard = true, live = if now and live ~= false then "ctl-u" else nil, away = false, outdated = false, turns = { ["ctl-u"] = now or false } } })
	app:frames(30)
end
local function opened(): any
	local app = mount("chat_fixture.luau")
	app:resize(1100, 1600)
	app:command("go_s2")
	app:frames(20)
	app:command("control_turn")
	app:frames(20)
	return app
end
local function pass(app: any, ms: number)
	app:wait("#never-shown", { timeout_ms = ms })
	app:frames(30)
end

test("a run in the browser: asked first it is a row alone, then a card with the step, Take over and Stop, and it is watched while its row is up", function()
	local app = opened()
	expect(app:state("calls")).to_contain("control_follow:s2:ctl-u:browser")
	set(app, session("asking", 0))
	expect(app:tree(ROW)).to_contain("Waiting for your answer")
	expect(app:has(CARD)).to_be(false)
	set(app, session("running", 0, "Opening shop.example"))
	expect(app:has(CARD)).to_be(false)
	expect(app:tree(ROW)).to_contain("Opening shop.example")
	expect(app:has("#control-stop-ctl-a")).to_be(true)
	set(app, session("running", 2, "Clicking “Add to cart”"))
	expect(app:tree(ROW)).to_contain("shop.example")
	expect(app:tree(ROW)).to_contain("2 steps")
	expect(app:tree(CARD)).to_contain("Clicking “Add to cart”")
	expect(app:state("calls")).to_contain("control_picture:s2:ctl-u:1")
	-- One long scroll is one step that goes on: its picture stays until the next one, taken at its new end.
	app:set_state("control_pictures", { ["control/s2/ctl-u/0/1800"] = { w = 1000, h = 620 }, ["control/s2/ctl-u/1/2800"] = { w = 1000, h = 1240 } })
	app:frames(10)
	local function picture(): string?
		return string.match(app:tree("#control-screen-ctl-a"), "img %S+ (%S+)")
	end
	local tall = picture()
	expect(tall ~= nil).to_be(true)
	local on = session("running", 1, "Scrolling")
	set(app, on)
	expect(picture()).to_be(tall)
	on.steps[2].outcome, on.steps[2].endedMs, on.steps[2].picture = "ok", 3800, true
	set(app, on)
	expect(app:state("calls")).to_contain("control_picture:s2:ctl-u:1:3800")
	set(app, session("running", 2, "Clicking “Add to cart”"))
	app:click("#control-over-ctl-a")
	app:click("#control-end-ctl-a")
	app:frames(5)
	expect(app:state("calls")).to_contain("control_hold:s2:true")
	expect(app:state("calls")).to_contain("control_stop:s2")
	set(app, session("held", 2))
	app:click(`{CARD} >> role:button "Give back"`)
	app:frames(5)
	expect(app:state("calls")).to_contain("control_hold:s2:false")
	expect(app:error()).to_be(nil)
end)

test("hidden, the run is one row with its step, the count and Stop, and stays so until it is shown again", function()
	local app = opened()
	set(app, session("running", 1, "Reading the page"))
	app:click("#control-hide-ctl-a")
	pass(app, 400)
	expect(app:has(CARD)).to_be(false)
	set(app, session("running", 2, "Clicking “Add to cart”"))
	expect(app:tree(ROW)).to_contain("Clicking “Add to cart”")
	expect(app:tree(ROW)).to_contain("2 steps")
	expect(app:has("#control-stop-ctl-a")).to_be(true)
	expect(app:has(CARD)).to_be(false)
	app:click("#control-show-ctl-a")
	app:frames(30)
	expect(app:has(CARD)).to_be(true)
	expect(app:has("#control-stop-ctl-a")).to_be(false)
end)

test("a Mac app's run has its card while the panel shows a tab the agent used earlier", function()
	local app = opened()
	local now = session("running", 1, "Clicking cell C3")
	now.place = { kind = "app", name = "Numbers", bundleId = "com.apple.Numbers" }
	app:set_state("control_places", { s2 = "panel" })
	set(app, now)
	expect(app:has(CARD)).to_be(true)
	expect(app:has("#control-end-ctl-a")).to_be(true)
	app:click("#control-hide-ctl-a")
	pass(app, 400)
	expect(app:has(CARD)).to_be(false)
end)

test("done, the card folds by itself after a moment, and opens again to go through the steps", function()
	local app = opened()
	set(app, session("running", 2, "Clicking “Add to cart”"))
	set(app, session("done", 3))
	expect(app:tree(CARD)).to_contain("Done, 3 steps")
	expect(app:tree(ROW)).to_contain("Used shop.example")
	pass(app, 2400)
	expect(app:has(CARD)).to_be(false)
	expect(app:tree(ROW)).to_contain("3 steps · 2s")
	app:click("#control-show-ctl-a")
	pass(app, 2400)
	expect(app:has(CARD)).to_be(true)
	app:click(`#control-replay-ctl-a >> role:button "{LABELS[1]}"`)
	app:frames(10)
	expect(app:tree("#control-bar-ctl-a")).to_contain(LABELS[1])
	expect(app:state("calls")).to_contain("control_picture:s2:ctl-u:0")
end)

test("a turn that ended before this window looked is a folded row, its engine gone mid-turn or not", function()
	local app = opened()
	set(app, session("running", 2), false)
	expect(app:has(CARD)).to_be(false)
	expect(app:tree(ROW)).to_contain("Used shop.example")
	expect(app:has("#control-panel-ctl-a")).to_be(false)
end)

test("a turn the engine has no record of shows its calls as rows, once it ends", function()
	local app = opened()
	set(app, nil)
	expect(app:has('#transcript >> "Browser · 2 steps"')).to_be(false)
	app:command("control_turn_ends")
	app:frames(20)
	expect(app:has('#transcript >> ~"Browser · 2 steps"')).to_be(true)
	expect(app:has(ROW)).to_be(false)
end)
