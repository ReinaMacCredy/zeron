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
	return { kind = "thread", id = id, target = "Fix the parser", thread = { ref = "th-parser", title = "Fix the parser" }, called = at }
end

test("activity log: a thread that reports back twice forks and merges each time; tool ids a later turn repeats keep their own rows", function()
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
	app:set_state("chat.messages", {
		{ role = "user", id = "u1", text = "Ship the checkout flow", created = 1 },
		{ role = "assistant", id = "a1", blocks = { { id = "g1", kind = "tools", tools = { thread("t1", 2), { kind = "exec", id = "x1", target = "cargo test -p checkout", exit_code = 1, called = 3 } } } } },
		{ role = "user", id = "w1", text = "Fix the parser reported back.", created = 4, reports = { { chat = "th-parser", note = "Fixed." } } },
		{ role = "assistant", id = "a2", blocks = { { id = "g1", kind = "tools", tools = { thread("t1", 5), { kind = "exec", id = "x1", target = "cargo test -p checkout", exit_code = 0, called = 6 } } } } },
		{ role = "user", id = "w2", text = "Fix the parser reported back.", created = 7, reports = { { chat = "th-parser", note = "Again." } } },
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
end)
