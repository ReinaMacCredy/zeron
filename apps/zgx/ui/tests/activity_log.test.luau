local SIDE = "#shell-sidebar"

local function eventually(app: any, ok: () -> boolean): boolean
	for _ = 1, 300 do
		if ok() then
			return true
		end
		app:frames(10)
	end
	return ok()
end

local function count(text: string, words: string): number
	local n, at = 0, 1
	while true do
		local s, e = string.find(text, words, at, true)
		if not s or not e then
			return n
		end
		n += 1
		at = e + 1
	end
end

local function thread(id: string, at: number): any
	return { kind = "thread", id = id, target = "Fix the parser", link = { ref = "th-parser", title = "Fix the parser" }, called = at }
end

test("activity log: a thread that reports back twice forks and merges each time; tool ids a later turn repeats keep their own rows; threads done without reporting back give their lanes up", function()
	local app = mount("memory_fixture.luau")
	app:resize(1400, 900)
	app:frames(30)
	app:click(`{SIDE} >> role:button "Tidy the tests"`)
	app:frames(20)
	app:click("#chat-toggle-card")
	expect(eventually(app, function(): boolean
		return app:has("#chat-card-view-activity") and not string.find(string.match(app:tree("#chat-card-view-activity"), "^[^\n]*") or "", " hidden", 1, true)
	end)).to_be(true)
	app:click("#chat-card-view-activity")
	app:set_state("chat.session", { id = "a3", state = "idle", harness = "claude-code" })
	app:set_state("chat.activity", {
		{ role = "user", id = "u1", text = "Ship the checkout flow" },
		{ role = "assistant", id = "a1", tools = { thread("t1", 2), { kind = "test", id = "x1", failed = true, called = 3 } } },
		{ role = "wake", id = "w1", created = 4, reports = { { chat = "th-parser", note = "Fixed." } } },
		{ role = "assistant", id = "a2", tools = { thread("t1", 5), { kind = "test", id = "x1", failed = false, called = 6 } } },
		{ role = "wake", id = "w2", created = 7, reports = { { chat = "th-parser", note = "Again." } } },
	})
	local text = ""
	expect(eventually(app, function(): boolean
		local ok, read = pcall(function(): string
			return app:tree("#agent-log-scroll")
		end)
		text = if ok then read else ""
		return count(text, "got back from Fix the parser") == 2
	end) or text).to_be(true)
	expect(count(text, "started a thread")).to_be(2)
	expect(count(text, "failed")).to_be(1)
	expect(count(text, "passed")).to_be(1)

	-- Thirty threads, done, none reporting back: each lets its lane go, so
	-- the rows keep to the card rather than a lane each pushing them past it.
	local tools = {}
	for i = 1, 30 do
		table.insert(tools, { kind = "thread", id = `j{i}`, target = `Job {i}`, link = { ref = `th-job-{i}`, title = `Job {i}`, status = "completed" }, called = 10 + i })
	end
	app:set_state("chat.activity", { { role = "user", id = "u9", text = "Fan out" }, { role = "assistant", id = "a9", tools = tools } })
	local box: string = ""
	expect(eventually(app, function(): boolean
		local ok, read = pcall(function(): string
			return app:tree("#agent-log-scroll")
		end)
		box = if ok then read else ""
		return string.find(box, "Job 30", 1, true) ~= nil
	end) or box).to_be(true)
	local sx, sw = string.match(box, "#agent%-log%-scroll scroll (%-?[%d%.]+),%-?[%d%.]+ ([%d%.]+)x")
	local rx, rw = string.match(box, "Job 30[^\n]-\" (%-?[%d%.]+),%-?[%d%.]+ ([%d%.]+)x")
	expect(sx ~= nil and rx ~= nil).to_be(true)
	expect(tonumber(rx) :: number + (tonumber(rw) :: number) <= (tonumber(sx) :: number) + (tonumber(sw) :: number)).to_be(true)
end)
