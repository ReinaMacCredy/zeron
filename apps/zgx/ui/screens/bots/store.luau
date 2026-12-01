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
}

local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local locale = require("@ds/locale")
local avatar = require("@app/screens/bots/avatar")
local chat_store = require("@app/screens/chat/store")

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
	return if b and M.on_page:get() and not M.editing:get() then b else nil
end)

M.unfolded = ui.computed(function(): string?
	if M.on_page:get() then
		local b = M.shown:get()
		return if b then b.id else nil
	end
	local b = M.open:get()
	return if b then b.id else nil
end)

local function show(bot: Bot, edit: boolean)
	ui.batch(function()
		M.selected:set(bot.id)
		M.editing:set(edit)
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

function M.new_draft(): any
	local defaults = chat_store.new_defaults:peek()
	local model = defaults.model
	if model == nil then
		local first = chat_store.catalog:peek().models[1]
		model = first and first.value
	end
	local project = defaults.project
	local p = M.host.create {
		name = locale.s("bots.new_name"),
		avatar = avatar.random(),
		picks = { model = model, effort = defaults.effort, access = defaults.access, fast = defaults.fast },
		project = if project ~= nil and project ~= "none" then project else nil,
		draft = true,
	}
	if p then
		p:after(function(made: any)
			if type(made) == "table" and type(made.id) == "string" then
				ui.batch(function()
					M.selected:set(made.id)
					M.editing:set(true)
				end)
				M.page()
			end
		end, function() end)
	end
	return p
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

function M.delete(id: string): any
	if M.selected:peek() == id then
		M.selected:set(nil)
		M.editing:set(false)
	end
	return M.host.delete { id = id }
end

return M
