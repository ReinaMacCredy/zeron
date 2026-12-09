-- Each host action runs under `pcall`: an old host has none.

export type Avatar = { frame: string?, color: string?, image: string? }
export type Bot = {
	id: string,
	name: string,
	chat: string?,
	avatar: Avatar,
	pinned: boolean,
	archived: boolean,
	unread: boolean,
	harness: string?,
	model: string?,
	reasoning: string?,
	access: string?,
	instructions: string?,
	draft: boolean?,
	project: string?,
	schedules: boolean?,
	memory: boolean?,
	created: number?,
	home: string?,
}

local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local locale = require("@ds/locale")
local avatar = require("@app/screens/bots/avatar")
local chat_store = require("@app/screens/chat/store")
local toast = require("@ds/toast")

local M = {}

M.list = ui.shared("bots.list", { state = "idle", bots = {} } :: { state: string, bots: { Bot } })

M.raw_call = ui.call
local function call(name: string, args: any): any
	local ok, p = pcall(M.raw_call, name, args)
	return if ok then p else nil
end

M.host = {
	create = function(args: any): any
		return call("bots.create", args)
	end,
	update = function(args: any): any
		return call("bots.update", args)
	end,
	delete = function(args: any): any
		return call("bots.delete", args)
	end,
	image = function(args: any): any
		return call("bots.image", args)
	end,
	memory = function(args: any): any
		return call("bots.memory", args)
	end,
	schedule = function(args: any): any
		return call("bots.schedule", args)
	end,
	move = function(args: any): any
		return call("bots.move", args)
	end,
}

local function all(): { Bot }
	return (M.list:get().bots or {}) :: { Bot }
end

function M.active(): { Bot }
	local pinned: { Bot }, rest: { Bot } = {}, {}
	for _, b in all() do
		if not b.archived then
			table.insert(if b.pinned then pinned else rest, b)
		end
	end
	for _, b in rest do
		table.insert(pinned, b)
	end
	return pinned
end

function M.pinned(): { Bot }
	local out: { Bot } = {}
	for _, b in M.active() do
		if b.pinned then
			table.insert(out, b)
		end
	end
	return out
end

function M.loose(): { Bot }
	local out: { Bot } = {}
	for _, b in M.active() do
		if not b.pinned then
			table.insert(out, b)
		end
	end
	return out
end

function M.slot(id: string): number?
	for i, b in M.active() do
		if b.id == id then
			return i
		end
	end
	return nil
end

function M.archived(): { Bot }
	local out: { Bot } = {}
	for _, b in all() do
		if b.archived then
			table.insert(out, b)
		end
	end
	return out
end

function M.find(id: string?): Bot?
	for _, b in all() do
		if b.id == id then
			return b
		end
	end
	return nil
end

M.started = ui.state("bots_started", {} :: { [string]: string })

local owners = ui.computed(function(): { [string]: Bot }
	local by: { [string]: Bot } = {}
	local out: { [string]: Bot } = {}
	for _, b in all() do
		by[b.id] = b
		if b.chat then
			out[b.chat] = b
		end
	end
	for chat, bot in M.started:get() do
		if by[bot] then
			out[chat] = by[bot]
		end
	end
	for _, c in sessions.now:get().chats do
		local b = if c.profile then by[c.profile] else nil
		if b then
			out[c.id] = b
		end
	end
	return out
end)

function M.of_chat(chat: string?): Bot?
	return if chat then owners:get()[chat] else nil
end

function M.chats_of(bot: Bot): { sessions.Chat }
	local mine = owners:get()
	local out: { sessions.Chat } = {}
	for _, c in sessions.now:get().chats do
		local b = mine[c.id]
		if b and b.id == bot.id then
			table.insert(out, c)
		end
	end
	table.sort(out, function(a: sessions.Chat, b: sessions.Chat): boolean
		if a.updated ~= b.updated then
			return a.updated > b.updated
		end
		return a.id < b.id
	end)
	return out
end

function M.tree_of(bot: Bot): { any }
	local kids = sessions.now:get().children or {}
	local out: { any } = {}
	local seen: { [string]: boolean } = {}
	local function walk(parent: string, depth: number, through: { number })
		local list: { any } = {}
		for _, k in kids[parent] or {} do
			if not seen[k.id] then
				seen[k.id] = true
				table.insert(list, k)
			end
		end
		table.sort(list, function(a: any, b: any): boolean
			if a.created ~= b.created then
				return (a.created or 0) < (b.created or 0)
			end
			return a.id < b.id
		end)
		for i, k in list do
			local row = table.clone(k) :: any
			row.depth = depth
			row.last = i == #list
			row.through = through
			table.insert(out, row)
			local under = through
			if not row.last then
				under = table.clone(through)
				table.insert(under, depth)
			end
			walk(k.id, depth + 1, under)
		end
	end
	for _, c in M.chats_of(bot) do
		if not seen[c.id] then
			seen[c.id] = true
			table.insert(out, c)
			walk(c.id, 1, {})
		end
	end
	return out
end

local NEEDS: { [string]: boolean } = { input = true, approval = true }
local asks = ui.shared("chat.asks", {} :: { [string]: string })
local AT_REST: { [string]: boolean } = { [""] = true, done = true, waiting = true }

function M.needs_of(bot: Bot): { sessions.Chat }
	local rows = M.tree_of(bot)
	local status: { [string]: string } = {}
	for _, c in rows do
		status[c.id] = c.status or ""
	end
	local asked = asks:get()
	local out: { sessions.Chat } = {}
	for _, c in rows do
		local st = c.status or ""
		-- A child's question goes to its parent first while that parent is at work (the sidebar's asked_under).
		local need = if (c.depth or 0) == 0 then NEEDS[st] else st == "input" and (asked[c.id] == "approval" or AT_REST[status[c.parent] or ""])
		if need then
			table.insert(out, c)
		end
	end
	return out
end

function M.unread_of(bot: Bot): boolean
	if bot.unread then
		return true
	end
	for _, c in M.chats_of(bot) do
		if c.status == "done" then
			return true
		end
	end
	return false
end

function M.latest(bot: Bot): { text: string?, working: boolean, at: number? }
	for _, c in M.tree_of(bot) do
		if c.status == "working" then
			return { text = nil, working = true, at = nil }
		end
	end
	local chats = M.chats_of(bot)
	local c = chats[1]
	if not c then
		return { text = string.match(bot.instructions or "", "^%s*([^\n]*)"), working = false, at = nil }
	end
	local said = string.match(c.preview or "", "^[%s#>*%-]*([^\n]*)") or ""
	said = string.gsub(said, "[*`]", "")
	return { text = if said ~= "" then said else c.title, working = false, at = c.updated }
end

function M.note_started(chat: string, bot: string)
	local now = table.clone(M.started:peek())
	now[chat] = bot
	M.started:set(now)
end

local function root_of(chat: string): string
	local up: { [string]: string } = {}
	for parent, kids in sessions.now:get().children or {} do
		for _, k in kids do
			up[k.id] = parent
		end
	end
	local at = chat
	for _ = 1, 16 do
		local parent = up[at]
		if not parent then
			break
		end
		at = parent
	end
	return at
end

M.selected = ui.state("bots_selected", nil :: string?)
M.editing = ui.state("bots_editing", false)
M.dock_at = ui.state("bots_dock_at", 0)
M.view = ui.state("bots_view", "home")
M.creating = ui.state("bots_creating", nil :: { template: string? }?)

M.open = ui.computed(function(): Bot?
	local c = route.current:get()
	return if c.name == "session" then M.of_chat(root_of(c.session)) else nil
end)

M.on_page = ui.computed(function(): boolean
	local c = route.current:get() :: any
	return c.name == "plugin" and c.plugin == "zeron" and c.page == "bots"
end)

M.mode = ui.computed(function(): boolean
	return M.on_page:get() or M.open:get() ~= nil
end)

M.shown = ui.computed(function(): Bot?
	return M.find(M.selected:get())
end)

M.home = ui.computed(function(): Bot?
	local b = M.shown:get()
	return if b and M.on_page:get() and not M.editing:get() and M.view:get() == "home" then b else nil
end)

M.unfolded = ui.computed(function(): string?
	if M.on_page:get() then
		local b = M.shown:get()
		return if b and M.view:get() == "home" then b.id else nil
	end
	local b = M.open:get()
	return if b then b.id else nil
end)

local function show(bot: Bot, edit: boolean)
	ui.batch(function()
		M.selected:set(bot.id)
		M.editing:set(edit)
		M.view:set("home")
	end)
	if bot.unread then
		M.host.update { id = bot.id, unread = false }
	end
	route.plugin_page("zeron", "bots")
end

function M.go(bot: Bot)
	show(bot, false)
end

function M.edit(bot: Bot)
	show(bot, true)
end

function M.page()
	route.plugin_page("zeron", "bots")
end

function M.show(view: string)
	ui.batch(function()
		M.view:set(view)
		M.editing:set(false)
	end)
	M.page()
end

function M.new(template: string?)
	M.creating:set({ template = template })
	if not M.on_page:peek() then
		M.page()
	end
end

function M.image(path: string): any
	return M.host.image { path = path }
end

M.ACCESS = { supervised = "supervised", ["auto-accept-edits"] = "edits", ["auto-review"] = "auto" }

function M.access_of(bot: Bot): string
	return M.ACCESS[bot.access or ""] or "full"
end

function M.picks_of(bot: Bot): { [string]: any }
	return {
		model = if bot.harness and bot.model then `{bot.harness}/{bot.model}` else nil,
		effort = bot.reasoning,
		access = M.access_of(bot),
	}
end

function M.agent_of(harness: string?): any?
	for _, a in chat_store.catalog:get().harnesses do
		if a.id == harness then
			return a
		end
	end
	return nil
end

function M.models_of(harness: string?): { any }
	local out = {}
	for _, m in chat_store.catalog:get().models do
		if m.harness == harness then
			table.insert(out, m)
		end
	end
	return out
end

function M.model_of(bot: Bot): any?
	local value = `{bot.harness or ""}/{bot.model or ""}`
	for _, m in M.models_of(bot.harness) do
		if m.value == value then
			return m
		end
	end
	return nil
end

function M.effort_label(bot: Bot): string?
	local m = M.model_of(bot)
	for _, l in (if m then m.efforts else nil) or {} do
		if l.value == bot.reasoning then
			return l.label
		end
	end
	return bot.reasoning
end

function M.identity(bot: Bot): string
	local parts: { string } = {}
	local a = M.agent_of(bot.harness)
	local label = if a then a.label else bot.harness
	if label then
		table.insert(parts, label)
	end
	local m = M.model_of(bot)
	local model = if m then m.label else bot.model
	if model then
		table.insert(parts, model)
	end
	local effort = M.effort_label(bot)
	if effort then
		table.insert(parts, effort)
	end
	return table.concat(parts, " · ")
end

function M.create(spec: { name: string, avatar: Avatar, instructions: string?, schedules: boolean?, memory: boolean? }): any
	local defaults = chat_store.new_defaults:peek()
	local model = defaults.model
	if model == nil then
		local first = chat_store.catalog:peek().models[1]
		model = first and first.value
	end
	local project = defaults.project
	local p = M.host.create {
		name = spec.name,
		avatar = spec.avatar,
		instructions = spec.instructions,
		schedules = spec.schedules,
		memory = spec.memory,
		picks = { model = model, effort = defaults.effort, access = defaults.access, fast = defaults.fast },
		project = if project ~= nil and project ~= "none" then project else nil,
	}
	if p then
		p:after(function(made: any)
			if type(made) == "table" and type(made.id) == "string" then
				ui.batch(function()
					M.selected:set(made.id)
					M.editing:set(false)
					M.view:set("home")
				end)
				M.page()
			end
		end, function() end)
	end
	return p
end

M.INSTRUCTIONS_MAX = 3500

function M.append(bot: Bot, text: string): (any, string?)
	local had = bot.instructions or ""
	local whole = if had == "" then text else `{had}\n\n{text}`
	if #whole > M.INSTRUCTIONS_MAX then
		return nil, locale.s("bots.templates.too_long", { name = bot.name, max = M.INSTRUCTIONS_MAX })
	end
	return M.host.update { id = bot.id, instructions = whole }, nil
end

function M.update(id: string, patch: { [string]: any }): any
	local args = table.clone(patch)
	args.id = id
	return M.host.update(args)
end

function M.pin(id: string, pinned: boolean): any
	return M.host.update { id = id, pinned = pinned }
end

function M.archive(id: string, archived: boolean): any
	if archived and M.selected:peek() == id then
		M.selected:set(nil)
		M.editing:set(false)
	end
	return M.host.update { id = id, archived = archived }
end

function M.home_of(bot: Bot): string?
	return bot.home or sessions.here:get()
end

function M.kept_on(bot: Bot): sessions.Device?
	if not bot.home or bot.home == sessions.here:get() then
		return nil
	end
	for _, d in sessions.devices:get() do
		if d.id == bot.home then
			return d
		end
	end
	return nil
end

M.moving = ui.state("bots_moving", {} :: { [string]: string })

local function set_moving(id: string, device: string?)
	local now = table.clone(M.moving:peek())
	now[id] = device
	M.moving:set(now)
end

function M.moving_to(bot: Bot): sessions.Device?
	local to = M.moving:get()[bot.id]
	if not to then
		return nil
	end
	for _, d in sessions.devices:get() do
		if d.id == to then
			return d
		end
	end
	return nil
end

function M.move(bot: Bot, device: sessions.Device)
	if M.moving:peek()[bot.id] then
		return
	end
	local p = M.host.move { id = bot.id, device = device.id }
	if not p then
		return
	end
	set_moving(bot.id, device.id)
	p:after(function()
		set_moving(bot.id, nil)
		toast.show { title = locale.s("bots.move.moved", { name = bot.name, device = device.name }), tone = "success" }
	end, function(err: any)
		set_moving(bot.id, nil)
		toast.show { title = locale.s("bots.move.failed", { name = bot.name }), body = sessions.work_words(err), tone = "danger" }
	end)
end

function M.delete(id: string): any
	if M.selected:peek() == id then
		M.selected:set(nil)
		M.editing:set(false)
	end
	return M.host.delete { id = id }
end

return M
