-- What a chat's composer offers as `@`, `/` and `$` are typed, for whichever
-- composer shows that chat (the chat page's, a side chat's): the files of where
-- it works, the agent's commands and skills, then Zeron's own.
--
--   local c = Completions.bind { key, text, agent, target, files, in_chat, run }
--   ds.Composer { mentions = c.lists, on_mention = c.on_mention,
--     mention_enabled = c.enabled, mention_empty = c.empty }
--   c.command_of(draft)   the Zeron command a whole draft is, if any
--
-- `key` names what it keeps (so a reload reads nothing again), `text` is the
-- draft, `agent` the harness its model runs on, `target` where its commands and
-- skills are read (`{ chat, device }`, or a new chat's `{ space, device }`),
-- `files` where `@` searches, `in_chat` whether the chat is made yet, and `run`
-- runs one of Zeron's commands. `task`: `/` and `$` keep only what a task's words
-- can carry (gpui's `SlashScope::Task`).

local files = require("@app/screens/files/api")
local sessions = require("@account/sessions")
local Carried = require("@app/screens/chat/carried")
local ChatLinks = require("@app/screens/chat/chat_links")
local locale = require("@ds/locale")
local mentions = require("@ds/composer_mentions")
local Draft = require("@ds/draft_text")
local prefs = require("@app/screens/settings/prefs")
local Invocations = require("@app/screens/chat/invocations")
local store = require("@app/screens/chat/store")
local tasks = require("@app/screens/tasks/store")
local ZeronCommands = require("@app/screens/chat/zeron_commands")

local M = {}

function M.agent_of(chosen: string?, session: any): string?
	if chosen then
		local cat = store.catalog:get()
		for _, m in (if cat then cat.models else nil) or {} do
			if m.value == chosen then
				return m.harness
			end
		end
	end
	if type(session) == "table" and type(session.agent) == "string" and session.agent ~= "" then
		return session.agent
	end
	return nil
end

export type Bind = {
	key: string,
	text: State<string>,
	agent: () -> string?,
	target: () -> Invocations.Target?,
	files: () -> any?,
	in_chat: () -> boolean,
	run: (name: string) -> (),
	task: boolean?,
	-- What the draft carries (its chips: `@` lists them), and the chat it's
	-- in (not listed among the chats `@` offers).
	cargo: (() -> { any })?,
	chat: (() -> string?)?,
}

-- `@`'s sections, in their order: the chat's files, its folders, other
-- chats, tasks, what the draft carries.
local SECTIONS = {
	{ id = "files", key = "chat.composer.mention_sections.files" },
	{ id = "folders", key = "chat.composer.mention_sections.folders" },
	{ id = "chats", key = "chat.composer.mention_sections.chats" },
	{ id = "tasks", key = "chat.composer.mention_sections.tasks" },
	{ id = "attachments", key = "chat.composer.mention_sections.attachments" },
}

local function word(name: string): string
	local w = string.gsub(string.gsub(name, "[^%w%._:%-]+", "-"), "^%-+", "")
	w = string.gsub(w, "%-+$", "")
	return if w ~= "" then w else "item"
end

function M.bind(b: Bind): { [string]: any }
	local sources = ui.state(`{b.key}_mentions`, { ["/"] = {}, ["$"] = {} } :: any)
	local function invocation_key(): string?
		return Invocations.key(b.agent(), b.target())
	end
	local function chats(): { any }
		local here = if b.chat then b.chat() else nil
		local now = sessions.now:get()
		if type(now) ~= "table" then
			return {}
		end
		local names: { [string]: string } = {}
		for _, p in now.projects or {} do
			if type(p) == "table" and type(p.id) == "string" and type(p.name) == "string" then
				names[p.id] = p.name
			end
		end
		local device_names: { [string]: string } = {}
		for _, d in now.devices or {} do
			if type(d) == "table" and type(d.id) == "string" and type(d.name) == "string" and d.name ~= "" then
				device_names[d.id] = d.name
			end
		end
		-- (Those at work first, then the latest moved.)
		local listed = {}
		for _, c in now.chats or {} do
			if type(c) == "table" then
				table.insert(listed, c)
			end
		end
		local function live(c: any): boolean
			return c.status == "working" or c.status == "waiting" or c.status == "input"
		end
		local function moved(c: any): number
			return if type(c.updated) == "number" then c.updated else 0
		end
		table.sort(listed, function(a: any, z: any): boolean
			if live(a) ~= live(z) then
				return live(a)
			end
			if moved(a) ~= moved(z) then
				return moved(a) > moved(z)
			end
			return tostring(a.id) < tostring(z.id)
		end)
		local out = {}
		for _, c in listed do
			if c.id ~= here and ChatLinks.valid(c.id) then
				local title = ChatLinks.title(c.title)
				table.insert(out, {
					section = "chats",
					value = word(title),
					label = title,
					side = if type(c.updated) == "number" then locale.ago_short(os.time() - c.updated) else nil,
					-- (Where it is: its project; its agent's mark, as its tab and
					-- the live pill draw it. None known: the side chat's glyph.)
					detail = if c.project then names[c.project] else nil,
					device = if now.here ~= nil and c.device ~= now.here
						then sessions.device_look(c.device) or { name = device_names[c.device] or locale.s("shell.sidebar.unknown_device"), icon = "laptop", ink = "$text.tertiary" }
						else nil,
					agent = if c.mark or c.agent or c.harness
						then { mark = c.mark or c.agent, icon = c.agent_icon, harness = c.harness }
						else nil,
					icon = "side-chat",
					link = ChatLinks.link(title, c.id),
				})
			end
		end
		return out
	end
	local function project(): string?
		local here = if b.chat then b.chat() else nil
		for _, c in (sessions.now:get() or {}).chats or {} do
			if c.id == here then
				return c.project
			end
		end
		local target = b.target()
		return if target then (target :: any).space else nil
	end
	local at_query = ui.computed(function(): string
		local t = Draft.end_token(b.text)
		return if t and t.trigger == "@" then t.query else ""
	end)
	local function task_rows(): { any }
		local rows = tasks.mentions(at_query:get(), project())
		for _, row in rows do
			row.section = "tasks"
			row.value = word(row.label)
		end
		return rows
	end
	local function attachments(): { any }
		local out = {}
		local carried: { any } = (if b.cargo then b.cargo() else nil) or {}
		for _, item in carried do
			local name = Carried.label(item)
			local link = Carried.mention(item)
			if name and link then
				local what, icon = Carried.kind(item)
				local picture = what == "image" or what == "appshot"
				table.insert(out, {
					section = "attachments",
					-- (Its token in the draft: a picture's its number's.)
					value = if picture and Carried.number(item) then `Image-{Carried.number(item)}` else word(name),
					label = name,
					-- (What it is: a picture, a file…)
					detail = ui.t(`chat.composer.attachment_kind.{what}`):get(),
					icon = icon,
					file_icon = if what == "file" then name else nil,
					link = link,
				})
			end
		end
		return out
	end
	local at_typed = ui.computed(function(): boolean
		return Draft.holds(b.text, "@")
	end)
	local lists = ui.computed(function(): any
		local base = sources:get()
		local given = if type(base) == "table" then table.clone(base) else { ["/"] = {}, ["$"] = {} }
		-- `@`: the files found, the folders, then the other chats, the tasks, then what's carried.
		-- (`@task …`: the tasks alone.)
		local at = {}
		local typed = at_typed:get() and not b.task
		if typed and string.lower(string.sub(at_query:get(), 1, 5)) == "task " then
			at = task_rows()
		else
			for _, f in given["@"] or {} do
				local item = table.clone(f)
				item.section = if f.dir then "folders" else "files"
				table.insert(at, item)
			end
			if typed then
				for _, c in chats() do
					table.insert(at, c)
				end
				for _, t in task_rows() do
					table.insert(at, t)
				end
			end
			for _, a in attachments() do
				table.insert(at, a)
			end
		end
		given["@"] = at
		local catalog = Invocations.catalog(invocation_key())
		given["/"] = Invocations.items(catalog, "command")
		given["$"] = Invocations.items(catalog, "skill")
		if b.task then
			for _, trigger in { "/", "$" } do
				local all = given[trigger]
				if all then
					local kept = {}
					for _, item in all do
						if item.in_task then
							table.insert(kept, item)
						end
					end
					given[trigger] = kept
				end
			end
		end
		-- No agent to ask, or nowhere to ask it: Zeron's own alone. Its list still coming: nil.
		if b.agent() == nil or invocation_key() == nil then
			given["/"] = {}
		elseif given["/"] == nil then
			return given
		end
		local slash = table.clone(given["/"] or {})
		local taken: { [string]: boolean } = {}
		for _, c in slash do
			taken[c.value] = true
		end
		if not prefs.completion(b.agent()).separate then
			for _, skill in given["$"] or {} do
				table.insert(slash, skill)
			end
		end
		-- Then Zeron's own (named clear of the agent's).
		for _, row in if b.task then {} else ZeronCommands.rows(taken, b.in_chat()) do
			table.insert(slash, row)
		end
		given["/"] = slash
		return given
	end)
	local invocations_open = ui.state(`{b.key}_invocations_open`, nil :: string?)
	ui.effect(function()
		local t = Draft.end_token(b.text)
		local wanted = t ~= nil and (t.trigger == "/" or (t.trigger == "$" and prefs.completion(b.agent()).dollar))
		local key = if wanted then invocation_key() else nil
		if key == invocations_open:peek() then
			return
		end
		invocations_open:set(key)
		local harness, target = b.agent(), b.target()
		if key and harness and target then
			Invocations.load(harness, target)
		end
	end)
	local searched = ui.state(`{b.key}_mention_searched`, nil :: string?)
	local search_gen = 0
	local pending_key: string? = nil
	ui.effect(function()
		local t = Draft.end_token(b.text)
		if not t or t.trigger ~= "@" then
			search_gen += 1
			pending_key = nil
			return
		end
		local target: any = b.files()
		if type(target) ~= "table" then
			search_gen += 1
			pending_key = nil
			-- (Nowhere to search: an empty list, not one loading for ever.)
			local now = sources:peek()
			if type(now) ~= "table" or now["@"] == nil then
				sources:set { ["@"] = {}, ["/"] = {}, ["$"] = {} }
			end
			return
		end
		local key = `{target.device or ""}:{target.chat or target.space or ""}:{t.query}`
		if key == searched:peek() then
			search_gen += 1
			pending_key = nil
			return
		end
		if key == pending_key then
			return
		end
		search_gen += 1
		local gen = search_gen
		pending_key = key
		ui.after(120, function()
			if gen ~= search_gen then
				return
			end
			local req = files.search(target, t.query)
			if not req then
				pending_key = nil
				return
			end
			req:after(function(found: any)
				if gen ~= search_gen then
					return
				end
				pending_key = nil
				searched:set(key)
				local items = {}
				for _, f in if type(found) == "table" then found else {} do
					if type(f) == "table" and type(f.path) == "string" and f.path ~= "" then
						local name = string.match(f.path, "([^/]+)/?$") or f.path
						local folder = string.match(f.path, "^(.*)/[^/]+/?$")
						table.insert(items, {
							value = f.path,
							label = name,
							detail = folder,
							file = not f.dir,
							dir = f.dir,
							link = require("@app/screens/chat/shared").file_link(f.path, f.dir),
						})
					end
				end
				sources:set { ["@"] = items, ["/"] = {}, ["$"] = {} }
			end, function()
				if gen ~= search_gen then
					return
				end
				pending_key = nil
				searched:set(nil)
				sources:set { ["@"] = {}, ["/"] = {}, ["$"] = {} }
			end)
		end)
	end)
	local sections = {}
	for _, s in SECTIONS do
		table.insert(sections, { id = s.id, label = ui.t(s.key) })
	end
	return {
		lists = lists,
		sections = { ["@"] = sections },
		on_mention = function(item: any, trigger: string, token: string)
			if item.zeron then
				b.run(item.zeron)
			elseif trigger == "@" then
				Invocations.remember(item, trigger, token)
			end
		end,
		enabled = function(trigger: string): boolean
			if trigger == "$" then
				return prefs.completion(b.agent()).dollar
			end
			return true
		end,
		empty = setmetatable({}, {
			__index = function(_, trigger: string): string?
				if trigger == "/" and not prefs.completion(b.agent()).separate then
					return ui.t("chat.composer.commands_or_skills"):get()
				end
				return nil
			end,
		}) :: any,
		command_of = function(draft: string): string?
			return ZeronCommands.of_text(draft, (lists:peek() or {})["/"] or {})
		end,
	}
end

return M
