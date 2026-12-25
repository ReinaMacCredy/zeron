local MARKS = { "claude", "openai", "cursor", "grok", "pi", "devin" }
local made = 0
local function chat(id: string, status: string?, extra: any?): any
	made += 1
	local c = { id = id, title = id, device = "d", status = status, updated = 100, created = 100, harness = "mock", mark = MARKS[(made - 1) % #MARKS + 1] }
	for k, v in extra or {} do
		c[k] = v
	end
	return c
end

local ASK = {
	key = "asks:r1",
	chat = "asks",
	request = "r1",
	kind = "ask",
	ask = { kind = "question", question = { text = "3.1 or 3.0?", options = { { value = "3.1", label = "3.1" }, { value = "3.0", label = "3.0" } }, multi = false, page = 1, pages = 1 } },
	steps = {},
}
local RUN = {
	key = "runs:r3",
	chat = "runs",
	request = "r3",
	kind = "ask",
	ask = { kind = "approval", approval = { title = "Run this command?", command = "make release" } },
	steps = {},
}
local PLAN = { key = "plans:r2", chat = "plans", request = "r2", kind = "plan", ask = { kind = "approval", approval = { title = "Approve?" } }, steps = { "One", "Two" } }

local CAPPED = { condition = "Every cart test passes", turns = 9, last_reason = "Two reload tests still time out.", paused = "cap" }
local STOPPED = { condition = "Every cart test passes", turns = 2, last_reason = "Two reload tests still time out.", paused = "stopped" }

local function open(chats: { any }, waiting: { any }?): any
	local app = mount("live_pill_fixture.luau")
	app:resize(900, 700)
	app:set_state("chat.waiting", waiting or {})
	app:set_state("sessions", { state = "ready", devices = {}, projects = {}, chats = chats, archived = {}, places = { pinned = {}, sections = {} }, places_ready = true })
	app:frames(10)
	return app
end

test("nothing working or waiting shows no pill; working shows its count", function()
	local app = open({ chat("idle", nil), chat("seen", "done") })
	expect(app:has("#live-pill")).to_be(false)
	app:set_state("sessions", { state = "ready", devices = {}, projects = {}, chats = { chat("w1", "working"), chat("w2", "waiting") }, archived = {}, places = { pinned = {}, sections = {} }, places_ready = true })
	app:frames(10)
	expect(app:has('#live-pill >> "2 working"')).to_be(true)
	expect(app:has('role:button "2 working"')).to_be(true)
end)

test("what needs you is all it says once anything does; its name says what runs too", function()
	local app = open({ chat("w1", "working"), chat("asks", "input"), chat("plans", "input"), chat("broke", "failed"), chat("w2", "working"), chat("capped", "done", { goal = CAPPED }), chat("stopped", "done", { goal = STOPPED }) }, { ASK, PLAN })
	expect(app:has('#live-pill >> "4 need you"')).to_be(true)
	expect(app:has('role:button "4 need you · 2 working"')).to_be(true)
end)

test("the tray answers in place, approves a plan, and dismisses or retries a failed run", function()
	local app = open({ chat("asks", "input"), chat("runs", "input"), chat("plans", "input"), chat("broke", "failed"), chat("w1", "working"), chat("capped", "done", { goal = CAPPED }) }, { ASK, RUN, PLAN })
	app:click("#live-pill")
	app:frames(10)
	expect(app:tree("#live-row-capped")).to_contain("Goal paused · 9 checks")
	expect(app:has("#live-retry-capped")).to_be(false)
	expect(app:has('"Needs you"')).to_be(true)
	expect(app:has('"3.1 or 3.0?"')).to_be(true)
	expect(app:has("#live-options-asks")).to_be(false)
	app:click("#live-answer-asks")
	app:frames(10)
	app:click("#live-option-asks-2")
	app:frames(5)
	app:click("#live-answer-runs")
	app:frames(10)
	-- Allow stands under what it allows.
	expect(app:has('"make release"')).to_be(true)
	app:click("#live-option-runs-allow")
	app:frames(5)
	app:click("#live-approve-plans")
	app:click("#live-dismiss-broke")
	app:click("#live-retry-broke")
	app:click("#live-dismiss-capped")
	app:frames(5)
	expect(app:state("calls")).to_contain("seen:capped")
	expect(app:state("calls")).to_contain("answer:asks:r1:answer:3.0")
	expect(app:state("calls")).to_contain("answer:runs:r3:once:")
	expect(app:state("calls")).to_contain("answer:plans:r2:once:")
	expect(app:state("calls")).to_contain("seen:broke")
	expect(app:state("calls")).to_contain("send:broke:Resume without asking to continue.")
end)

test("a chat's plan waiting for approval is approved from the tray", function()
	local waiting = { key = "lead:plan", chat = "lead", request = "plan", title = "lead", kind = "plan_approval", mark = "s1", secret = false, steps = { "One", "Two", "Three" } }
	local app = open({ chat("lead", nil), chat("w1", "working") }, { waiting })
	expect(app:has('role:button "1 needs you · 1 working"')).to_be(true)
	app:click("#live-pill")
	app:frames(10)
	expect(app:has("#live-retry-lead")).to_be(false)
	app:click("#live-approve-lead")
	app:frames(5)
	expect(app:state("calls")).to_contain("answer:lead:plan:once:")
	app:set_state("chat_plans_dismissed", { lead = "s1" })
	app:frames(10)
	expect(app:has('role:button "1 working"')).to_be(true)
	expect(app:error()).to_be(nil)
end)

test("the tray asks for what its chats do only while it is open", function()
	local function working(ids: { string })
		local chats = {}
		for _, id in ids do
			table.insert(chats, chat(id, "working"))
		end
		return { state = "ready", devices = {}, projects = {}, chats = chats, archived = {}, places = { pinned = {}, sections = {} }, places_ready = true }
	end
	local app = open(working({ "w1", "w2", "w3" }).chats)
	app:click("#live-pill")
	app:frames(30)
	expect(app:state("calls")).to_be("watch:3")
	app:key("Escape")
	app:frames(30)
	expect(app:state("calls")).to_be("watch:3,watch:0")
	app:set_state("sessions", working({ "w1", "w2", "w3", "w4" }))
	app:frames(30)
	expect(app:state("calls")).to_be("watch:3,watch:0")
	app:click("#live-pill")
	app:frames(30)
	expect(app:state("calls")).to_be("watch:3,watch:0,watch:4")
end)

test("what a running chat does changes its row's words, and no row of the tray is built again", function()
	local list = { chat("w1", "working"), chat("w2", "working"), chat("broke", "failed"), chat("asks", "input") }
	local app = open(list, { ASK })
	app:click("#live-pill")
	app:click("#live-answer-asks")
	app:frames(30)
	local function rows(): string
		local out = {}
		for node in string.gmatch(app:tree("#live-tray"), "@%d+ #live%-[%w%-]+") do
			table.insert(out, node)
		end
		return table.concat(out, " ")
	end
	local before = rows()
	for i = 1, 5 do
		app:set_state("chat.roster_doing", { w1 = `Ran step {i}` })
		list[2] = table.clone(list[2])
		list[2].running_subagents = i
		app:set_state("sessions", { state = "ready", devices = {}, projects = {}, chats = list, archived = {}, places = { pinned = {}, sections = {} }, places_ready = true })
		app:frames(5)
		expect(app:tree("#live-row-w1")).to_contain(`Ran step {i}`)
		expect(app:tree("#live-row-w2")).to_contain(`{i} agent`)
	end
	expect(rows()).to_be(before)
end)

test("the last one to finish leaves All done for a moment", function()
	local app = open({ chat("a", "working"), chat("b", "working") })
	app:set_state("sessions", { state = "ready", devices = {}, projects = {}, chats = { chat("a", "working"), chat("b", "done") }, archived = {}, places = { pinned = {}, sections = {} }, places_ready = true })
	app:frames(5)
	expect(app:has('#live-pill >> "1 working"')).to_be(true)
	app:set_state("sessions", { state = "ready", devices = {}, projects = {}, chats = { chat("a", "done"), chat("b", "done") }, archived = {}, places = { pinned = {}, sections = {} }, places_ready = true })
	app:frames(5)
	expect(app:has('#live-pill >> "All done"')).to_be(true)
	app:frames(55)
	app:set_state("sessions", { state = "ready", devices = {}, projects = {}, chats = { chat("a", "done", { preview = "x" }), chat("b", "done") }, archived = {}, places = { pinned = {}, sections = {} }, places_ready = true })
	app:frames(60)
	expect(app:has('#live-pill >> "All done"')).to_be(true)
	app:frames(120)
	expect(app:has("#live-pill")).to_be(false)
end)
