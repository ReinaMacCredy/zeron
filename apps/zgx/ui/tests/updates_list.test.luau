local function row(device: string, name: string, harness: string, action: string?, connected: boolean?): any
	return {
		id = `{device}:{harness}`,
		device = device,
		device_name = device,
		here = device == "here",
		connected = connected ~= false,
		kind = "agent",
		harness = harness,
		name = name,
		mark = "claude",
		phase = "available",
		installed = "1.0",
		latest = "1.1",
		action = action,
		active = false,
	}
end

local function open(rows: { any }): any
	local app = mount("updates_fixture.luau")
	app:resize(900, 700)
	app:set_state("updates", { rows = rows })
	app:frames(10)
	return app
end

test("nothing to update shows nothing", function()
	local app = open({})
	expect(app:has("#updates-dot")).to_be(false)
	expect(app:has("#updates-all")).to_be(false)
end)

test("the list goes by device, and offers what each row can do", function()
	local app = open({
		row("here", "Claude Code", "claude-code", "update"),
		row("metal", "Codex", "codex", "steps"),
		row("metal", "Grok", "grok", "update", false),
	})
	expect(app:has('"metal"')).to_be(true)
	expect(app:has('role:button "Update · Claude Code"')).to_be(true)
	expect(app:has('role:button "View steps · Codex"')).to_be(true)
	expect(app:has('"Offline"')).to_be(true)
end)

test("another device's Zeron says when it updates there, and what stopping costs", function()
	local app = open({
		{
			id = "mac:zeron",
			device = "mac",
			device_name = "mac",
			here = false,
			connected = true,
			kind = "zeron",
			phase = "available",
			installed = "1.0",
			latest = "1.1",
			active = false,
		},
		{
			id = "metal:zeron",
			device = "metal",
			device_name = "metal",
			here = false,
			connected = true,
			kind = "zeron",
			phase = "available",
			installed = "1.0",
			latest = "1.1",
			action = "update",
			active = false,
		},
	})
	expect(app:has('"1.0 → 1.1 · update from that device"')).to_be(true)
	expect(app:has('role:button "Update · Zeron"')).to_be(true)
end)

test("Update all says what it will do first, and what it can't reach", function()
	local app = open({
		row("here", "Claude Code", "claude-code", "update"),
		row("metal", "Grok", "grok", "update"),
		row("metal", "Codex", "codex", "steps"),
		row("away", "Pi", "pi", "update", false),
	})
	app:click("#updates-all")
	app:frames(20)
	expect(app:has("#updates-review")).to_be(true)
	expect(app:has('"Update all?"')).to_be(true)
	expect(app:has('"2 updates across 2 devices"')).to_be(true)
	expect(app:has('"Not included"')).to_be(true)
	expect(app:has('"away · Offline"')).to_be(true)
	expect(app:has('"Agents wait for what\'s running to finish"')).to_be(true)
	app:click('role:button "Cancel"')
	app:wait('"never shown, only waited past"', { timeout_ms = 200 })
	app:frames(10)
	expect(not app:has("#updates-review") or string.find(app:tree("#updates-review"), " hidden", 1, true) ~= nil).to_be(true)
end)

test("a device that says it can't update from here says why, and offers what to run", function()
	local app = open({
		{
			id = "box:zeron",
			device = "box",
			device_name = "box",
			here = false,
			connected = true,
			kind = "zeron",
			phase = "available",
			installed = "1.0",
			latest = "1.1",
			why_not = "It was started by hand",
			manual_command = "zeron update",
			action = "copy",
			active = false,
		},
	})
	expect(app:has('"It was started by hand"')).to_be(true)
	expect(app:has('role:button "Copy command · Zeron"')).to_be(true)
end)

test("an update waiting says why in the engine's words, or its own", function()
	local waiting = row("metal", "Codex", "codex", "cancel")
	waiting.phase = "waiting"
	waiting.active = true
	waiting.message = "Waiting for running chats to finish."
	local plain = row("metal", "Claude Code", "claude-code", "cancel")
	plain.phase = "waiting"
	plain.active = true
	local app = open({ waiting, plain })
	expect(app:has('"Waiting for running chats to finish."')).to_be(true)
	expect(app:has('"Waiting for the current run"')).to_be(true)
end)

test("a Mac another device updated offers to reopen on the new version", function()
	local app = mount("updates_fixture.luau")
	app:resize(900, 700)
	app:set_state("about", { app_version = "0.2.0", moved_on_to = "0.3.0", flow = "idle" })
	app:frames(10)
	expect(app:has('role:button "Restart · Zeron"')).to_be(true)
end)

local function some(n: number): { any }
	local out = {}
	for i = 1, n do
		table.insert(out, row("here", `Agent {i}`, `agent-{i}`, "update"))
	end
	return out
end

test("skipping a row hides it until a newer version, and Undo brings it back", function()
	local list = some(2)
	local app = open(list)
	app:click("#update-skip-here:agent-1")
	app:frames(10)
	expect(app:has("#update-row-here:agent-1")).to_be(false)
	expect(app:has("#update-row-here:agent-2")).to_be(true)
	expect(app:tree("#updates-waiting")).to_contain("1 update")
	app:click('role:button "Undo"')
	app:frames(10)
	expect(app:tree("#updates-waiting")).to_contain("2 updates")
	expect(app:has("#update-row-here:agent-1")).to_be(true)
	app:click("#update-skip-here:agent-1")
	app:frames(10)
	local newer = some(2)
	app:set_state("updates", { rows = newer })
	app:frames(10)
	expect(app:tree("#updates-waiting")).to_contain("1 update")
	newer[1].latest = "1.2"
	app:set_state("updates", { rows = newer })
	app:frames(10)
	expect(app:tree("#updates-waiting")).to_contain("2 updates")
end)

test("skipping them all from the dialog puts the dot and the list away", function()
	local app = open(some(3))
	app:click("#updates-all")
	app:frames(20)
	app:click('role:button "Skip all"')
	app:wait('"never shown, only waited past"', { timeout_ms = 300 })
	app:frames(30)
	expect(app:has("#updates-dot")).to_be(false)
	expect(app:has("#update-row-here:agent-1")).to_be(false)
	expect(app:tree("role:dialog")).to_contain("hidden")
end)

test("what's under way can't be skipped", function()
	local going = row("here", "Codex", "codex", "cancel")
	going.phase = "downloading"
	going.active = true
	local app = open({ going })
	expect(app:has("#update-skip-here:codex")).to_be(false)
end)

test("a long line fades at its end, beside Skip and its action", function()
	local long = row("here", "Muse Code", "muse", "retry")
	long.phase = "failed"
	long.message = "verification returned something much longer than this row has any room for"
	local app = open({ long })
	expect(app:has("#update-skip-here:muse")).to_be(true)
	expect(app:has("#update-action-here:muse")).to_be(true)
	local width = string.match(app:tree("#update-row-here:muse"), 'text "verification.-" %-?%d+,%-?%d+ (%d+)x')
	expect((tonumber(width) or 0) > 340).to_be(true)
end)

test("Skip sits before a row's action, and actions keep the row's end", function()
	local long = row("here", "Muse Code", "muse", "retry")
	long.phase = "failed"
	long.message = "it failed"
	local going = row("here", "Grok", "grok", "cancel")
	going.phase = "downloading"
	going.active = true
	local app = open({ row("here", "Codex", "codex", "update"), long, going })
	local function span(sel: string): (number, number)
		local x, w = string.match(string.match(app:tree(sel), "[^\n]+") or "", " (%-?%d+),%-?%d+ (%d+)x")
		return tonumber(x) or 0, (tonumber(x) or 0) + (tonumber(w) or 0)
	end
	local _, skip_end = span("#update-skip-here:codex")
	local action_start, action_end = span("#update-action-here:codex")
	expect(skip_end <= action_start).to_be(true)
	local _, muse_end = span("#update-action-here:muse")
	local _, grok_end = span("#update-action-here:grok")
	expect(muse_end).to_be(action_end)
	expect(grok_end).to_be(action_end)
	expect(app:has("#update-skip-here:grok")).to_be(false)
end)

