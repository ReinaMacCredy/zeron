--!strict
local api = require("@app/screens/files/api")
local paths = require("@app/screens/files/paths")
local sessions = require("@account/sessions")
local Lines = require("@app/screens/instructions/lines")
local Draft = require("@app/screens/instructions/api")

local M = {}

M.FILES = { "AGENTS.md", "CLAUDE.md" }

export type Row = { key: string, text: string, source: string?, fresh: boolean? }
export type Disk = { file: any?, deleted: boolean? }
export type File = {
	exists: boolean,
	conflict: Disk?,
	unread: string?,
	epoch: number?,
	saved: string,
	text: string,
	hash: string?,
	encoding: string?,
	line_ending: string?,
	readonly: string?,
	mode: string,
	view: string,
	rows: { Row },
	drafted_by: string?,
	draft: string?,
	error: string?,
}
export type Chat = { known: boolean, mark: string?, checkout: string?, files: { [string]: File }, tab: string?, error: string?, saving: boolean? }

M.chats = ui.state("instructions_chats", {} :: { [string]: Chat })
M.open = ui.state("instructions_open", nil :: string?)
M.dismissed = ui.persist("instructions_nudge_dismissed", {} :: { [string]: boolean })
local counter = ui.state("instructions_counter", 0)

M.open:set(nil)
do
	local was = M.chats:peek()
	local now: { [string]: Chat } = {}
	local changed = false
	for id, c in was do
		local copy = c
		for name, f in c.files do
			if f.mode == "drafting" or c.saving then
				if copy == c then
					copy = table.clone(c)
					copy.files = table.clone(c.files)
					copy.saving = nil
				end
				if f.mode == "drafting" then
					local g = table.clone(f)
					g.mode = if #g.rows > 0 then "review" else "empty"
					g.draft = nil
					copy.files[name] = g
				end
			end
		end
		changed = changed or copy ~= c
		now[id] = copy
	end
	if changed then
		M.chats:set(now)
	end
end

local function next_key(prefix: string): string
	local n = counter:peek() + 1
	counter:set(n)
	return `{prefix}{n}`
end

function M.chat(id: string?): sessions.Chat?
	if not id then
		return nil
	end
	for _, c in sessions.now:get().chats do
		if c.id == id then
			return c
		end
	end
	return nil
end

local function project(c: sessions.Chat): sessions.Project?
	for _, p in sessions.now:get().projects do
		if p.id == c.project then
			return p
		end
	end
	return nil
end

function M.folder(c: sessions.Chat?): string?
	return if c then c.work_path or c.cwd else nil
end

function M.project_name(id: string): string
	local c = M.chat(id)
	local p = if c then project(c) else nil
	if p and p.name ~= "" then
		return p.name
	end
	local folder = M.folder(c)
	return if folder then string.match(folder, "[^/]+$") or folder else ""
end

function M.project_key(id: string): string?
	local c = M.chat(id)
	return if c then c.project or M.folder(c) else nil
end

function M.target(id: string): api.Target?
	local c = M.chat(id)
	if not c or not M.folder(c) then
		return nil
	end
	return paths.target_of(project(c), { id = c.id, device = c.device, cwd = M.folder(c) })
end

function M.harness_file(id: string): string
	local c = M.chat(id)
	return if c and c.harness == "claude-code" then "CLAUDE.md" else "AGENTS.md"
end

local function blank(view: string?): File
	return { exists = false, saved = "", text = "", mode = "empty", view = view or "lines", rows = {} }
end

function M.dirty(f: File?): boolean
	if not f then
		return false
	end
	if f.mode == "review" then
		for _, r in f.rows do
			if not Lines.empty(r.text) then
				return true
			end
		end
		return false
	end
	return f.mode == "file" and f.text ~= f.saved
end

function M.of(id: string?): Chat?
	return if id then M.chats:get()[id] else nil
end

function M.file(id: string, name: string): File
	local c = M.chats:get()[id]
	return (if c then c.files[name] else nil) or blank()
end

function M.peek_file(id: string, name: string): File
	local c = M.chats:peek()[id]
	return (if c then c.files[name] else nil) or blank()
end

function M.any_dirty(id: string?): boolean
	local c = M.of(id)
	if not c then
		return false
	end
	for _, name in M.FILES do
		if M.dirty(c.files[name]) then
			return true
		end
	end
	return false
end

local function present(f: File?): boolean
	return f ~= nil and (f.exists or f.unread ~= nil)
end

function M.needs_import(id: string, name: string): boolean
	local c = M.of(id)
	if name ~= "CLAUDE.md" or not c then
		return false
	end
	local agents, claude = c.files["AGENTS.md"], c.files["CLAUDE.md"]
	return present(agents) and not (claude and claude.exists and (claude.readonly ~= nil or not Lines.empty(claude.saved)))
end

function M.first_tab(id: string): string
	local c = M.chats:get()[id]
	if c and c.tab then
		return c.tab
	end
	local name = M.harness_file(id)
	local files: { [string]: File } = if c then c.files else {}
	local claude, agents = files["CLAUDE.md"], files["AGENTS.md"]
	if name == "CLAUDE.md" and not (claude and claude.exists) and present(agents) then
		return "AGENTS.md"
	end
	return name
end

local function update(id: string, change: (c: Chat) -> ())
	local was = M.chats:peek()[id]
	local c: Chat = if was then table.clone(was) else { known = false, files = {} }
	c.files = table.clone(c.files)
	change(c)
	M.chats:set_key(id, c)
end

local function update_file(id: string, name: string, change: (f: File) -> ())
	update(id, function(c: Chat)
		local f = table.clone(c.files[name] or blank())
		f.rows = table.clone(f.rows)
		change(f)
		c.files[name] = f
	end)
end

function M.set_tab(id: string, name: string)
	update(id, function(c: Chat)
		c.tab = name
	end)
end

local function message(err: any): string
	local m = if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
	return if m == "offline" then ui.t("files.workspace.offline"):get() else m
end

local function read_into(f: any, was: File): File
	local text = f.text or ""
	local readonly = f.readonly or (if f.truncated then "truncated" elseif f.text == nil then "unreadable" else nil)
	return {
		exists = true,
		saved = text,
		text = text,
		hash = f.hash,
		encoding = f.encoding,
		line_ending = f.line_ending,
		readonly = readonly,
		mode = if Lines.empty(text) and not readonly then "empty" else "file",
		view = if readonly then "source" else was.view,
		rows = {},
	}
end

local function held(f: File): boolean
	return M.dirty(f) or f.mode == "drafting" or f.mode == "review" or f.conflict ~= nil
end

local function missing(err: any): boolean
	return string.find(string.lower(message(err)), "file not found", 1, true) ~= nil
end

local loads: { [string]: number } = {}
local load_seq = 0
function M.load(id: string, mark: string?)
	local target = M.target(id)
	if not target then
		return
	end
	local c = M.chat(id)
	local turn: string = mark or (if c then c.turn else nil) or ""
	load_seq += 1
	local mine = load_seq
	loads[id] = mine
	local found: { [string]: { file: any?, why: string? } } = {}
	local left = #M.FILES
	local function landed()
		left -= 1
		if left > 0 or loads[id] ~= mine then
			return
		end
		loads[id] = nil
		update(id, function(chat: Chat)
			chat.known = true
			chat.mark = turn
			for _, name in M.FILES do
				local got = found[name]
				if got.file and got.file.checkout and got.file.checkout ~= "" then
					chat.checkout = got.file.checkout
				end
				local was = chat.files[name] or blank()
				if not held(was) then
					local now = if got.file then read_into(got.file, was) else blank(was.view)
					now.unread = got.why
					local same = now.exists == was.exists and now.text == was.text and now.readonly == was.readonly and now.unread == was.unread
					now.epoch = if same then was.epoch else (was.epoch or 0) + 1
					chat.files[name] = now
				end
			end
		end)
	end
	for _, name in M.FILES do
		local asked, reading = pcall(api.read, target, name)
		if not asked then
			loads[id] = nil
			return
		end
		reading:after(function(f: any)
			found[name] = { file = f }
			landed()
		end, function(err: any)
			found[name] = { why = if missing(err) then nil else message(err) }
			landed()
		end)
	end
end

function M.dismiss(id: string)
	local key = M.project_key(id)
	if key then
		M.dismissed:set_key(key, true)
	end
end

local ensured: { [string]: string } = {}
function M.ensure(id: string, mark: string?)
	local want = mark or ""
	if ensured[id] == want then
		return
	end
	ensured[id] = want
	M.load(id, want)
end

function M.row_value(id: string): any
	if M.any_dirty(id) then
		return { kind = "tone", text = ui.t("instructions.row.unsaved"):get(), color = "$warning" }
	end
	local c = M.of(id)
	if not c or not c.known then
		return nil
	end
	local present: { string } = {}
	for _, name in M.FILES do
		local f = c.files[name]
		if f and f.unread then
			return nil
		elseif f and f.exists then
			table.insert(present, name)
		end
	end
	local text = if #present == 0 then ui.t("instructions.row.add"):get() elseif #present == 1 then present[1] else ui.t("instructions.row.files", { n = #present }):get()
	return { kind = "text", text = text }
end

function M.start_draft(id: string, name: string)
	local target = M.target(id)
	if not target then
		return
	end
	local draft = string.format("%x-%x-%s", os.time(), math.random(1, 0x3fffffff), next_key("d"))
	update_file(id, name, function(f: File)
		f.mode = "drafting"
		f.draft = draft
		f.error = nil
	end)
	Draft.draft(target, name, draft):after(function(reply: any)
		if M.file(id, name).draft ~= draft then
			return
		end
		update_file(id, name, function(f: File)
			f.draft = nil
			f.mode = "review"
			f.drafted_by = reply.model
			f.rows = {}
			for _, line in reply.lines or {} do
				table.insert(f.rows, { key = next_key("r"), text = line.text, source = line.source, fresh = true })
			end
			if #f.rows == 0 then
				f.mode = "empty"
				f.error = ui.t("instructions.draft_empty"):get()
			end
		end)
	end, function(err: any)
		if M.file(id, name).draft ~= draft then
			return
		end
		update_file(id, name, function(f: File)
			f.draft = nil
			f.mode = "empty"
			f.error = message(err)
		end)
	end)
end

function M.stop_draft(id: string, name: string)
	local f = M.chats:peek()[id] and M.chats:peek()[id].files[name]
	if not f or f.mode ~= "drafting" then
		return
	end
	local target = M.target(id)
	if target and f.draft then
		Draft.stop(target, f.draft):after(function() end, function() end)
	end
	update_file(id, name, function(g: File)
		g.mode = "empty"
		g.draft = nil
	end)
end

function M.stop_drafts(id: string)
	for _, name in M.FILES do
		M.stop_draft(id, name)
	end
end

function M.add_row(id: string, name: string, text: string)
	if Lines.empty(text) then
		return
	end
	update_file(id, name, function(f: File)
		f.mode = "review"
		f.error = nil
		table.insert(f.rows, { key = next_key("r"), text = text })
	end)
end

function M.set_row(id: string, name: string, key: string, text: string)
	update_file(id, name, function(f: File)
		for i, r in f.rows do
			if r.key == key then
				f.rows[i] = { key = r.key, text = text, source = r.source }
			end
		end
	end)
end

function M.settle_rows(id: string, name: string)
	update_file(id, name, function(f: File)
		for i, r in f.rows do
			if r.fresh then
				f.rows[i] = { key = r.key, text = r.text, source = r.source }
			end
		end
	end)
end

function M.remove_row(id: string, name: string, key: string)
	update_file(id, name, function(f: File)
		if f.mode ~= "review" then
			return
		end
		for i, r in f.rows do
			if r.key == key then
				table.remove(f.rows, i)
				if #f.rows == 0 then
					f.mode = "empty"
					f.drafted_by = nil
				end
				return
			end
		end
	end)
end

local docs: { [string]: { doc: Lines.Doc, text: string } } = {}
local parses = 0
function M.doc(id: string, name: string, text: string): Lines.Doc
	local k = `{id}:{name}`
	local d = docs[k]
	if not d or d.text ~= text then
		parses += 1
		d = { doc = Lines.parse(text, `p{parses}.l`), text = text }
		docs[k] = d
	end
	return d.doc
end

local function change_doc(id: string, name: string, change: (doc: Lines.Doc) -> ())
	local f = M.file(id, name)
	local doc = M.doc(id, name, f.text)
	change(doc)
	local text = Lines.serialize(doc)
	docs[`{id}:{name}`].text = text
	update_file(id, name, function(g: File)
		g.text = text
	end)
end

function M.edit_item(id: string, name: string, key: string, text: string)
	change_doc(id, name, function(doc: Lines.Doc)
		Lines.set_text(doc, key, text)
	end)
end

function M.remove_item(id: string, name: string, key: string)
	change_doc(id, name, function(doc: Lines.Doc)
		Lines.remove(doc, key)
	end)
end

function M.add_item(id: string, name: string, text: string)
	change_doc(id, name, function(doc: Lines.Doc)
		Lines.add(doc, text)
	end)
end

function M.set_text(id: string, name: string, text: string)
	update_file(id, name, function(f: File)
		f.text = text
	end)
end

function M.set_view(id: string, name: string, view: string)
	update_file(id, name, function(f: File)
		f.view = view
	end)
end

function M.contents(id: string, name: string): string
	local f = M.file(id, name)
	if f.mode ~= "review" then
		return f.text
	end
	local texts: { string } = {}
	for _, r in f.rows do
		table.insert(texts, r.text)
	end
	return Lines.compose(texts, if M.needs_import(id, name) then "AGENTS.md" else nil)
end

function M.conflicted(id: string?): string?
	local c = M.of(id)
	if not c then
		return nil
	end
	for _, name in M.FILES do
		local f = c.files[name]
		if f and f.conflict then
			return name
		end
	end
	return nil
end

function M.blocked(d: Disk?): boolean
	return d ~= nil and d.file ~= nil and (d.file.hash == nil or d.file.readonly ~= nil or d.file.truncated == true)
end

local unfinished: { [string]: (keep_open: boolean) -> () } = {}
local function finish(id: string)
	local done = unfinished[id]
	if done and not M.any_dirty(id) and not M.conflicted(id) then
		unfinished[id] = nil
		done(true)
	end
end

function M.keep_mine(id: string, name: string)
	update_file(id, name, function(f: File)
		local d = f.conflict
		if not d or M.blocked(d) then
			return
		end
		f.conflict = nil
		if d.deleted or not d.file then
			f.exists = false
			f.hash = nil
		else
			f.exists = true
			f.hash = d.file.hash
			f.encoding = d.file.encoding or f.encoding
			f.line_ending = d.file.line_ending or f.line_ending
		end
	end)
end

function M.take_disk(id: string, name: string)
	local d = M.peek_file(id, name).conflict
	local target = M.target(id)
	if not d then
		return
	end
	local function settle(g: any?, why: string?)
		update(id, function(c: Chat)
			local was = c.files[name]
			if not was or not was.conflict then
				return
			end
			local now = if g then read_into(g, was) else blank(was.view)
			now.unread = why
			now.epoch = (was.epoch or 0) + 1
			if g and g.checkout and g.checkout ~= "" then
				c.checkout = g.checkout
			end
			c.files[name] = now
		end)
		finish(id)
	end
	if not target then
		settle(d.file)
		return
	end
	api.read(target, name):after(function(g: any)
		settle(g)
	end, function(err: any)
		if missing(err) then
			settle(nil)
		else
			update_file(id, name, function(f: File)
				f.error = message(err)
			end)
		end
	end)
end

function M.save(id: string, done: (keep_open: boolean) -> ())
	local c = M.chats:peek()[id]
	local target = M.target(id)
	if not c or not target or c.saving then
		return
	end
	if M.conflicted(id) then
		return
	end
	local todo: { string } = {}
	for _, name in M.FILES do
		if M.dirty(c.files[name]) then
			table.insert(todo, name)
		end
	end
	if #todo == 0 then
		return
	end
	unfinished[id] = nil
	update(id, function(chat: Chat)
		chat.saving = true
		chat.error = nil
	end)
	local wrote = false
	local function fail(name: string, why: string)
		update(id, function(chat: Chat)
			chat.saving = false
			chat.error = ui.t("instructions.save_failed", { name = name, why = why }):get()
		end)
	end
	local function ask(name: string, disk: Disk)
		update(id, function(chat: Chat)
			chat.saving = false
			chat.error = nil
			chat.tab = name
			if disk.file and disk.file.checkout and disk.file.checkout ~= "" then
				chat.checkout = disk.file.checkout
			end
			local f = table.clone(chat.files[name] or blank())
			f.conflict = disk
			if disk.file then
				f.exists = true
			end
			chat.files[name] = f
		end)
		if wrote then
			unfinished[id] = done
		end
	end
	local i = 0
	local checked_agents = false
	local refreshed = false
	local function step()
		i += 1
		local name = todo[i]
		if not name then
			update(id, function(chat: Chat)
				chat.saving = false
			end)
			done(false)
			return
		end
		local agents = M.peek_file(id, "AGENTS.md")
		if name == "CLAUDE.md" and agents.unread and not held(agents) and not checked_agents and M.peek_file(id, name).mode == "review" then
			checked_agents = true
			api.read(target, "AGENTS.md"):after(function(g: any)
				update(id, function(chat: Chat)
					local was = chat.files["AGENTS.md"] or blank()
					local now = read_into(g, was)
					now.epoch = (was.epoch or 0) + 1
					chat.files["AGENTS.md"] = now
				end)
				i -= 1
				step()
			end, function(err: any)
				if missing(err) then
					update(id, function(chat: Chat)
						local was = chat.files["AGENTS.md"] or blank()
						local now = blank(was.view)
						now.epoch = (was.epoch or 0) + 1
						chat.files["AGENTS.md"] = now
					end)
				end
				i -= 1
				step()
			end)
			return
		end
		local f = M.file(id, name)
		local text = M.contents(id, name)
		local checkout = M.chats:peek()[id].checkout or ""
		local function moved(why: string, again: () -> ())
			if refreshed or not string.find(string.lower(why), "workspace changed", 1, true) then
				fail(name, why)
				return
			end
			refreshed = true
			local function retry(now: string?)
				if not now or now == "" then
					fail(name, why)
					return
				end
				checkout = now
				update(id, function(chat: Chat)
					chat.checkout = now
				end)
				again()
			end
			api.read(target, name):after(function(g: any)
				retry(g.checkout)
			end, function()
				api.list(target, ""):after(function(listing: any)
					retry(listing.checkout)
				end, function()
					fail(name, why)
				end)
			end)
		end
		local function write(hash: string)
			api.write(target, { path = name, text = text, hash = hash, checkout = checkout, encoding = f.encoding, line_ending = f.line_ending }):after(function(r: any)
				if r.status == "written" then
					wrote = true
				end
				if r.status ~= "written" then
					if r.reason == "deleted" then
						ask(name, { deleted = true })
						return
					end
					api.read(target, name):after(function(g: any)
						ask(name, { file = g })
					end, function(err: any)
						fail(name, message(err))
					end)
					return
				end
				local later = M.contents(id, name)
				update_file(id, name, function(g: File)
					g.exists = true
					g.saved = text
					if g.mode == "review" then
						g.text = later
					end
					g.hash = r.hash
					g.mode = if Lines.empty(text) and Lines.empty(g.text) then "empty" else "file"
					g.rows = {}
					g.drafted_by = nil
					g.error = nil
				end)
				step()
			end, function(err: any)
				moved(message(err), function()
					write(hash)
				end)
			end)
		end
		local function onto_disk()
			api.read(target, name):after(function(g: any)
				if g.checkout and g.checkout ~= "" then
					checkout = g.checkout
				end
				if g.text ~= nil and Lines.empty(g.text) and not g.readonly then
					write(g.hash or "")
				else
					ask(name, { file = g })
				end
			end, function(err: any)
				fail(name, message(err))
			end)
		end
		if f.exists and f.hash then
			write(f.hash)
			return
		elseif f.exists then
			onto_disk()
			return
		end
		if checkout == "" then
			api.list(target, ""):after(function(listing: any)
				if listing.checkout and listing.checkout ~= "" then
					update(id, function(chat: Chat)
						chat.checkout = listing.checkout
					end)
					i -= 1
					step()
				else
					fail(name, ui.t("files.workspace.not_read_yet"):get())
				end
			end, function(err: any)
				fail(name, message(err))
			end)
			return
		end
		local function create()
			api.create(target, name, false, checkout):after(function(r: any)
				if r.status == "applied" then
					update_file(id, name, function(g: File)
						g.exists = true
						g.hash = nil
					end)
				elseif r.reason == "workspaceChanged" then
					moved(r.message or "Workspace changed", create)
					return
				elseif r.reason ~= "destinationExists" then
					fail(name, r.message or "")
					return
				end
				onto_disk()
			end, function(err: any)
				moved(message(err), create)
			end)
		end
		create()
	end
	step()
end

return M
