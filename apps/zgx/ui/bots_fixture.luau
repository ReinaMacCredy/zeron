local node = require("./shell_fixture")
local store = require("@app/screens/bots/store")
local sessions = require("@account/sessions")
local chat_store = require("@app/screens/chat/store")

local said: { string } = {}
local calls = ui.state("bots_calls", "")
local function note(what: string)
	table.insert(said, what)
	calls:set(table.concat(said, ","))
end

chat_store.catalog:set({
	state = "ready",
	harnesses = { { id = "claude-code", label = "Claude Code", mark = "claude" } },
	models = {
		{ value = "claude-code/opus", label = "Opus", harness = "claude-code", efforts = { { value = "medium", label = "Medium" }, { value = "high", label = "High" } } },
	},
} :: any)

local function bot(id: string, name: string, extra: { [string]: any }?): any
	local b: { [string]: any } = {
		id = id,
		name = name,
		avatar = { frame = "round", color = "violet" },
		pinned = false,
		archived = false,
		unread = false,
		harness = "claude-code",
		model = "opus",
		reasoning = "high",
		draft = false,
		schedules = false,
		memory = false,
	}
	for k, v in extra or {} do
		b[k] = v
	end
	return b
end

local bots: { any } = {
	bot("k1", "Reviewer", {
		avatar = { frame = "shield", color = "blue" },
		instructions = "Review the diff like a strict reviewer: behaviour bugs, missing tests and security risks. Each finding comes with file:line and how to fix it. Never approve a change you have not read in full, and say plainly when a change is fine as it is.",
		project = "atlas",
		access = "supervised",
	}),
	bot("k2", "Researcher", { avatar = { frame = "flower", color = "violet" }, instructions = "Answer from the source, with file:line for every claim.", schedules = true, memory = true }),
	bot("k3", "Changelog writer", { avatar = { frame = "star", color = "green" }, draft = true }),
	bot("k4", "Old helper", { avatar = { frame = "cloud", color = "red" }, archived = true }),
}

local owners: { [string]: string } = { a1 = "k1", a3 = "k1", b1 = "k2" }
local a1_kids: { any } = {
	{ id = "a1-s0", parent = "a1", title = "Probe the pane tool", device = "mac", status = "input", updated = os.time(), created = os.time() - 120, kind = "agent", child_kind = "subagent", agent = "claude" },
	{ id = "a1-s3", parent = "a1", title = "Presence mockup", device = "mac", status = "input", updated = os.time(), created = os.time() - 60, kind = "agent", child_kind = "subagent", agent = "claude" },
}
ui.shared("chat.asks", {} :: { [string]: string }):set({ ["a1-s0"] = "question", ["a1-s3"] = "approval" })
local made_chats: { any } = {}
ui.effect(function()
	local now = sessions.now:get() :: any
	local changed = false
	local chats = {}
	local seen: { [string]: boolean } = {}
	for _, c in now.chats or {} do
		seen[c.id] = true
	end
	for _, c in made_chats do
		if not seen[c.id] then
			table.insert(chats, c)
			changed = true
		end
	end
	for _, c in now.chats or {} do
		local want = owners[c.id]
		if want and c.profile ~= want then
			c = table.clone(c)
			c.profile = want
			changed = true
		end
		table.insert(chats, c)
	end
	local children = now.children
	if not (children and children.a1) then
		children = table.clone(children or {})
		children.a1 = a1_kids
		changed = true
	end
	if changed then
		local next = table.clone(now)
		next.chats = chats
		next.children = children
		sessions.now:set(next)
	end
end)

local function publish()
	local out = {}
	for _, b in bots do
		table.insert(out, table.clone(b))
	end
	store.list:set({ state = "ready", bots = out })
end

local function done(v: any): any
	return {
		after = function(_self: any, ok: ((any) -> ())?)
			if ok then
				ok(v)
			end
		end,
	}
end

local KEYS = { "name", "instructions", "pinned", "archived", "unread", "draft", "schedules", "memory", "project" }
local function refused(why: string): any
	return {
		after = function(_self: any, _ok: any, bad: ((any) -> ())?)
			if bad then
				bad({ message = why })
			end
		end,
	}
end

local refuse_update: string? = nil
store.host.update = function(args: any): any
	if refuse_update then
		local why = refuse_update
		refuse_update = nil
		return refused(why)
	end
	local parts = {}
	for _, key in KEYS do
		if args[key] ~= nil then
			table.insert(parts, `{key}={tostring(args[key])}`)
		end
	end
	if args.picks then
		table.insert(parts, `picks={tostring(args.picks.model)}/{tostring(args.picks.effort)}/{tostring(args.picks.access)}`)
	end
	if args.avatar then
		table.insert(parts, `avatar={tostring(args.avatar.frame)}/{tostring(args.avatar.color)}`)
	end
	note(`update:{args.id}:{table.concat(parts, "+")}`)
	for _, b in bots do
		if b.id == args.id then
			for _, key in KEYS do
				if args[key] ~= nil then
					b[key] = args[key]
				end
			end
			if args.project == "" then
				b.project = nil
			end
			if args.avatar then
				b.avatar = args.avatar
			end
			if args.picks then
				local h, m = string.match(args.picks.model or "", "^([^/]+)/(.*)$")
				b.harness = h or args.picks.harness
				b.model = if m ~= "" then m else nil
				b.reasoning = args.picks.effort
			end
		end
	end
	publish()
	return done(nil)
end
store.host.delete = function(args: any): any
	note(`delete:{args.id}`)
	for i, b in bots do
		if b.id == args.id then
			table.remove(bots, i)
			break
		end
	end
	publish()
	return done(nil)
end

local made = 0
local created = ui.state("bots_created", {} :: { [string]: any })
local refuse: string? = nil
store.host.create = function(args: any): any
	created:set({ name = args.name, instructions = args.instructions, schedules = args.schedules, memory = args.memory })
	if refuse then
		local why = refuse
		refuse = nil
		note(`create-refused:{args.name}`)
		return {
			after = function(_self: any, _ok: any, bad: ((any) -> ())?)
				if bad then
					bad({ message = why })
				end
			end,
		}
	end
	made += 1
	local id = `n{made}`
	local a = args.avatar or {}
	note(`create:{args.name}:draft={tostring(args.draft)}:{tostring(a.frame)}/{tostring(a.color)}`)
	table.insert(bots, bot(id, args.name, { avatar = a, draft = args.draft == true, project = args.project }))
	publish()
	return done({ id = id })
end

local away: string? = nil
local refuse_move: string? = nil
local held_move: (() -> ())? = nil
local hold_move = false
store.host.move = function(args: any): any
	note(`move:{args.id}:{args.device}`)
	if refuse_move then
		local why = refuse_move
		refuse_move = nil
		return refused(why)
	end
	local function land(ok: ((any) -> ())?)
		for _, b in bots do
			if b.id == args.id then
				b.home = args.device
			end
		end
		publish()
		if ok then
			ok(args.device)
		end
	end
	return {
		after = function(_self: any, ok: ((any) -> ())?)
			if hold_move then
				held_move = function()
					land(ok)
				end
			else
				land(ok)
			end
		end,
	}
end

local schedules: { any } = {
	{ id = "q1", kind = "cron", prompt = "Sweep new PRs\nand list the risky ones", time = "09:00", days = {}, enabled = true },
	{ id = "q2", kind = "cron", prompt = "Weekly digest", time = "09:00", days = { "mon", "fri" }, enabled = false },
	{ id = "q3", kind = "interval", prompt = "Check CI", everyMinutes = 30, enabled = true },
}
local refuse_schedule: string? = nil
store.host.schedule = function(args: any): any
	if away then
		return refused(away)
	elseif refuse_schedule then
		local why = refuse_schedule
		refuse_schedule = nil
		return refused(why)
	end
	if args.action ~= "list" then
		note(`schedule:{args.botId}:{args.action}:{tostring(args.id or args.prompt)}`)
	end
	if args.action == "create" then
		table.insert(schedules, { id = `q{#schedules + 1}`, kind = "cron", prompt = args.prompt, time = args.time, days = args.days, enabled = true })
	elseif args.action == "delete" then
		for i, s in schedules do
			if s.id == args.id then
				table.remove(schedules, i)
				break
			end
		end
	elseif args.action == "pause" or args.action == "resume" then
		for _, s in schedules do
			if s.id == args.id then
				s.enabled = args.action == "resume"
			end
		end
	end
	return done({ schedules = table.clone(schedules) })
end

local memory: { [string]: string } = { ["MEMORY.md"] = "# Memory\n\n- Reina reads replies in English.", ["people.md"] = "Reina owns the fork." }
local refuse_memory: string? = nil
store.host.memory = function(args: any): any
	if away then
		return refused(away)
	elseif refuse_memory then
		local why = refuse_memory
		refuse_memory = nil
		return refused(why)
	end
	if args.action == "list" then
		return done({ notes = { "MEMORY.md", "people.md" } })
	elseif args.action == "read" then
		return done({ path = args.path, content = memory[args.path] or "" })
	elseif args.action == "write" then
		note(`memory:{args.botId}:write:{args.path}:{args.content}`)
		memory[args.path] = args.content
	end
	return done(nil)
end

store.host.image = function(args: any): any
	local name = string.match(args.path, "[^/\\]+$") or args.path
	note(`image:{name}`)
	return done("data:image/png;base64,")
end

local new_chats = 0
sessions.create = function(req: any): any
	new_chats += 1
	local id = `m{new_chats}`
	table.insert(made_chats, { id = id, title = "New chat", project = req.project, device = "mac", updated = os.time(), created = os.time(), agent = "claude" })
	local now = table.clone(sessions.now:peek()) :: any
	now.chats = table.clone(now.chats)
	table.insert(now.chats, made_chats[#made_chats])
	sessions.now:set(now)
	return done(id)
end

ui.command { id = "fixture.bots_refuse_create", title = "Fixture: the next create fails", menu = "Fixture", run = function()
	refuse = "The engine is busy"
end }

ui.command { id = "fixture.bots_devices", title = "Fixture: computers a Bot can and can't move to", menu = "Fixture", run = function()
	local now = table.clone(sessions.now:peek()) :: any
	now.devices = {
		{ id = "mac", name = "MacBook Pro", platform = "macos", here = true, online = true, version = "0.3.25", work = true },
		{ id = "box", name = "devbox", platform = "linux", here = false, online = true, version = "0.3.25", work = true },
		{ id = "lab", name = "Lab Mac", platform = "macos", here = false, online = true, version = "0.3.25", work = true, work_off = true },
		{ id = "studio", name = "Mac Studio", platform = "macos", here = false, online = true, version = "0.3.10" },
		{ id = "mini", name = "Mac mini", platform = "macos", here = false, online = false, seen = os.time() - 7200, version = "0.3.25", work = true },
		{ id = "pad", name = "iPad", platform = "ios", here = false, online = true, version = "0.3.25", work = true },
		{ id = "cloud-s1", name = "Cloud session", platform = "cloud", here = false, online = true, cloud = true },
	}
	sessions.now:set(now)
end }

ui.command { id = "fixture.bots_alone", title = "Fixture: this computer and a phone only", menu = "Fixture", run = function()
	local now = table.clone(sessions.now:peek()) :: any
	now.devices = {
		{ id = "mac", name = "MacBook Pro", platform = "macos", here = true, online = true, work = true },
		{ id = "pad", name = "iPad", platform = "ios", here = false, online = true, work = true },
	}
	sessions.now:set(now)
end }

ui.command { id = "fixture.bots_refuse_move", title = "Fixture: the next move is refused", menu = "Fixture", run = function()
	refuse_move = "This Bot is already moving."
end }

ui.command { id = "fixture.bots_refuse_memory", title = "Fixture: the next memory call fails", menu = "Fixture", run = function()
	refuse_memory = "The disk can't be read"
end }

ui.command { id = "fixture.bots_refuse_update", title = "Fixture: the next change to a Bot fails", menu = "Fixture", run = function()
	refuse_update = "The engine is busy"
end }

ui.command { id = "fixture.bots_refuse_schedule", title = "Fixture: the next schedule call fails", menu = "Fixture", run = function()
	refuse_schedule = "The engine is busy"
end }

ui.command { id = "fixture.bots_hold_move", title = "Fixture: moves wait until finished", menu = "Fixture", run = function()
	hold_move = true
end }

ui.command { id = "fixture.bots_finish_move", title = "Fixture: the waiting move lands", menu = "Fixture", run = function()
	hold_move = false
	local land = held_move
	held_move = nil
	if land then
		land()
	end
end }

ui.command { id = "fixture.bots_home_away", title = "Fixture: the Bot's home can't be reached", menu = "Fixture", run = function()
	away = "This Bot's memory and schedules are kept on devbox, which is offline."
	for _, b in bots do
		if b.id == "k2" then
			b.home = "box"
		end
	end
	publish()
end }

ui.command { id = "fixture.bots_none", title = "Fixture: no Bots", menu = "Fixture", run = function()
	bots = {}
	publish()
end }

publish()
return node
