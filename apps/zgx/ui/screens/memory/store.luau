--!strict
local sessions = require("@account/sessions")
local api = require("@app/screens/memory/api")

local M = {}

export type Note = { name: string, title: string, path: string, modified: number?, body: string?, hash: string? }
export type Edit = { name: string, text: string, hash: string, base: string }
export type Disk = { name: string, note: Note?, deleted: boolean? }
export type Chat = {
	known: boolean,
	folder: string?,
	notes: { Note },
	sel: string?,
	edit: Edit?,
	confirm: string?,
	confirm_hash: string?,
	conflict: Disk?,
	saving: boolean?,
	deleting: { [string]: boolean }?,
	unread: { [string]: string }?,
	error: string?,
	own: boolean?,
	count: number?,
	blocked: boolean?,
}

M.chats = ui.state("memory_chats", {} :: { [string]: Chat })
M.open = ui.state("memory_open", nil :: string?)
M.found = ui.state("memory_found", {} :: { [string]: { query: string, names: { [string]: boolean } } })

M.open:set(nil)
M.found:set({})
do
	local now: { [string]: Chat } = {}
	for id, c in M.chats:peek() do
		local copy = table.clone(c)
		copy.edit, copy.confirm, copy.confirm_hash, copy.conflict, copy.saving, copy.deleting, copy.error, copy.blocked = nil, nil, nil, nil, nil, nil, nil, nil
		now[id] = copy
	end
	M.chats:set(now)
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

function M.claude(c: sessions.Chat?): boolean
	return c ~= nil and c.harness == "claude-code"
end

local function target(id: string): any
	local c = M.chat(id)
	return if c then { chat = c.id, device = c.device } else nil
end

function M.of(id: string?): Chat?
	return if id then M.chats:get()[id] else nil
end

local function peek(id: string): Chat?
	return M.chats:peek()[id]
end

local function update(id: string, change: (c: Chat) -> ())
	local was = M.chats:peek()[id]
	local c: Chat = if was then table.clone(was) else { known = false, notes = {} }
	c.notes = table.clone(c.notes)
	change(c)
	M.chats:set_key(id, c)
end

local function message(err: any): string
	local m = if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
	return if m == "offline" then ui.t("files.workspace.offline"):get() else m
end

local function note_of(n: any): Note
	return {
		name = tostring(n.name),
		title = tostring(n.title or n.name),
		path = tostring(n.path or ""),
		modified = if type(n.modifiedMs) == "number" then n.modifiedMs / 1000 else nil,
		body = if type(n.body) == "string" then n.body else nil,
		hash = if type(n.hash) == "string" then n.hash else nil,
	}
end

local function set_pending(c: Chat, name: string, on: boolean)
	local now = table.clone(c.deleting or {})
	now[name] = if on then true else nil
	c.deleting = if next(now) then now else nil
end

local function set_unread(c: Chat, name: string, why: string?)
	local now = table.clone(c.unread or {})
	now[name] = why
	c.unread = if next(now) then now else nil
end

function M.pending(id: string?, name: string): boolean
	local c = M.of(id)
	return c ~= nil and c.deleting ~= nil and c.deleting[name] == true
end

function M.unread(id: string?, name: string): string?
	local c = M.of(id)
	return if c and c.unread then c.unread[name] else nil
end

local function index_of(notes: { Note }, name: string?): number?
	for i, n in notes do
		if n.name == name then
			return i
		end
	end
	return nil
end

function M.selected(id: string?): Note?
	local c = M.of(id)
	if not c then
		return nil
	end
	local i = index_of(c.notes, c.sel)
	return if i then c.notes[i] else nil
end

function M.count(id: string?): number?
	local c = M.of(id)
	return if c and c.known and c.folder then c.count or #c.notes else nil
end

function M.row_value(id: string?): string?
	local n = M.count(id)
	if not n then
		return nil
	elseif n == 0 then
		return ui.t("memory.row.none"):get()
	end
	return ui.t("memory.row.notes", { n = n }):get()
end

local function put(c: Chat, note: Note)
	local i = index_of(c.notes, note.name)
	if i then
		c.notes[i] = note
	else
		table.insert(c.notes, note)
	end
end

local function forget(c: Chat, name: string)
	local i = index_of(c.notes, name)
	if not i then
		return
	end
	table.remove(c.notes, i)
	if c.edit and c.edit.name == name then
		c.edit, c.blocked = nil, nil
	end
	if c.confirm == name then
		c.confirm, c.confirm_hash = nil, nil
	end
	set_pending(c, name, false)
	set_unread(c, name, nil)
	if c.sel == name then
		local next = c.notes[i] or c.notes[i - 1]
		c.sel = if next then next.name else nil
	end
end

local function place(c: Chat, reply: any)
	c.known = true
	c.folder = if type(reply.folder) == "string" then reply.folder else nil
	c.own = reply.own == true
	c.count = if type(reply.count) == "number" then reply.count else 0
end

local counts: { [string]: number } = {}
local count_seq = 0
function M.recount(id: string)
	if not M.claude(M.chat(id)) then
		return
	end
	count_seq += 1
	local mine = count_seq
	counts[id] = mine
	local asked, counting = pcall(api.count, target(id))
	if not asked then
		counts[id] = nil
		return
	end
	counting:after(function(reply: any)
		if counts[id] ~= mine then
			return
		end
		counts[id] = nil
		update(id, function(c: Chat)
			place(c, reply)
		end)
	end, function()
		if counts[id] == mine then
			counts[id] = nil
		end
	end)
end

local loads: { [string]: number } = {}
local load_seq = 0
function M.load(id: string)
	if not M.claude(M.chat(id)) then
		return
	end
	load_seq += 1
	local mine = load_seq
	loads[id] = mine
	local asked, listing = pcall(api.list, target(id))
	if not asked then
		loads[id] = nil
		return
	end
	listing:after(function(reply: any)
		if loads[id] ~= mine then
			return
		end
		loads[id] = nil
		update(id, function(c: Chat)
			local was = c.notes
			place(c, reply)
			c.notes = {}
			for _, n in reply.notes or {} do
				local now = note_of(n)
				local i = index_of(was, now.name)
				if i and was[i].hash == now.hash and now.hash then
					now.body = was[i].body
				end
				table.insert(c.notes, now)
			end
			local held = if c.edit then c.edit.name elseif c.conflict then c.conflict.name else nil
			if held and not index_of(c.notes, held) then
				local kept = index_of(was, held)
				if kept then
					table.insert(c.notes, math.min(kept, #c.notes + 1), was[kept])
				end
			end
			if not index_of(c.notes, c.sel) then
				local at = index_of(was, c.sel) or 1
				local next = c.notes[at] or c.notes[#c.notes]
				c.sel = if next then next.name else nil
			end
			if c.confirm and not index_of(c.notes, c.confirm) then
				c.confirm, c.confirm_hash = nil, nil
			end
			for name in c.deleting or {} do
				if not index_of(c.notes, name) then
					set_pending(c, name, false)
				end
			end
			c.unread = nil
		end)
	end, function()
		if loads[id] == mine then
			loads[id] = nil
		end
	end)
end

local ensured: { [string]: string } = {}
function M.ensure(id: string, mark: string?)
	local want = mark or ""
	if ensured[id] == want then
		return
	end
	ensured[id] = want
	if M.open:peek() == id then
		M.load(id)
	else
		M.recount(id)
	end
end

function M.open_for(id: string)
	update(id, function(c: Chat)
		c.conflict, c.error = nil, nil
	end)
	M.load(id)
	M.open:set(id)
end

local function terms(query: string): { string }
	local out = {}
	for word in string.gmatch(string.lower(query), "%S+") do
		table.insert(out, word)
	end
	return out
end

local function normal(query: string): string
	return table.concat(terms(query), " ")
end

function M.signature(id: string): string
	local c = M.of(id)
	local parts = {}
	for _, n in (if c then c.notes else {}) do
		table.insert(parts, `{n.name}|{n.hash or ""}`)
	end
	return table.concat(parts, "\n")
end

local searches: { [string]: number } = {}
local search_seq = 0
function M.search(id: string, typed: string)
	local query = normal(typed)
	search_seq += 1
	local mine = search_seq
	searches[id] = mine
	if query == "" or not M.claude(M.chat(id)) then
		searches[id] = nil
		if M.found:peek()[id] then
			M.found:set_key(id, nil)
		end
		return
	end
	local asked, listing = pcall(api.list, target(id), query)
	if not asked then
		searches[id] = nil
		return
	end
	listing:after(function(reply: any)
		if searches[id] ~= mine then
			return
		end
		searches[id] = nil
		if reply.query ~= query then
			return
		end
		local names: { [string]: boolean } = {}
		for _, n in reply.notes or {} do
			names[tostring(n.name)] = true
		end
		M.found:set_key(id, { query = query, names = names })
	end, function()
		if searches[id] == mine then
			searches[id] = nil
		end
	end)
end

function M.matches(id: string, query: string): { Note }
	local c = M.of(id)
	local notes = if c then c.notes else {}
	local want = terms(query)
	if #want == 0 then
		return notes
	end
	local found = M.found:get()[id]
	local names = if found and found.query == normal(query) then found.names else nil
	local out = {}
	for _, n in notes do
		local hay = string.lower(`{n.title}\n{n.name}`)
		local hit = true
		for _, word in want do
			if not string.find(hay, word, 1, true) then
				hit = false
				break
			end
		end
		if hit or (names and names[n.name]) then
			table.insert(out, n)
		end
	end
	return out
end

function M.close(id: string)
	update(id, function(c: Chat)
		c.edit, c.confirm, c.confirm_hash, c.conflict, c.error, c.blocked = nil, nil, nil, nil, nil, nil
	end)
end

local reading: { [string]: string } = {}
function M.fetch(id: string, name: string)
	local c = peek(id)
	local i = if c then index_of(c.notes, name) else nil
	local n = if c and i then c.notes[i] else nil
	local key = `{id}|{name}`
	if not n or n.body or not n.hash or reading[key] == n.hash or (c and c.unread and c.unread[name]) then
		return
	end
	local hash = n.hash
	reading[key] = hash
	local function done()
		if reading[key] == hash then
			reading[key] = nil
		end
	end
	api.read(target(id), name):after(function(r: any)
		done()
		update(id, function(chat: Chat)
			set_unread(chat, name, nil)
			if r.status == "read" and r.note then
				put(chat, note_of(r.note))
			elseif not (chat.edit and chat.edit.name == name) then
				forget(chat, name)
			end
		end)
		if r.status ~= "read" then
			M.recount(id)
		end
	end, function(err: any)
		done()
		update(id, function(chat: Chat)
			set_unread(chat, name, message(err))
		end)
	end)
end

function M.retry(id: string, name: string)
	if not M.unread(id, name) then
		return
	end
	update(id, function(chat: Chat)
		set_unread(chat, name, nil)
	end)
	M.fetch(id, name)
end

function M.held(id: string?): boolean
	local c = M.of(id)
	local edit = c and c.edit
	if not c or not edit then
		return false
	end
	return edit.text ~= edit.base or c.conflict ~= nil or c.error ~= nil or not index_of(c.notes, edit.name)
end

function M.select(id: string, name: string)
	local c = peek(id)
	if not c then
		return
	end
	if c.sel == name and not c.edit and not c.confirm then
		M.retry(id, name)
		return
	end
	if c.edit and c.edit.name == name then
		return
	end
	if c.edit and M.held(id) then
		update(id, function(chat: Chat)
			chat.blocked = true
		end)
		return
	end
	update(id, function(chat: Chat)
		chat.sel = name
		chat.edit, chat.confirm, chat.confirm_hash, chat.conflict, chat.error, chat.blocked = nil, nil, nil, nil, nil, nil
	end)
end

function M.start_edit(id: string)
	local c = peek(id)
	local n = M.selected(id)
	if not c or not c.own or not n or M.pending(id, n.name) or not n.body or not n.hash then
		return
	end
	local body, hash = n.body, n.hash
	update(id, function(c: Chat)
		c.edit = { name = n.name, text = body, hash = hash, base = body }
		c.blocked = nil
		c.confirm, c.conflict, c.error = nil, nil, nil
	end)
end

function M.set_text(id: string, text: string)
	local c = peek(id)
	if not c or not c.edit or c.edit.text == text then
		return
	end
	update(id, function(chat: Chat)
		if chat.edit then
			chat.edit = { name = chat.edit.name, text = text, hash = chat.edit.hash, base = chat.edit.base }
		end
	end)
end

function M.cancel(id: string)
	local c = peek(id)
	if not c or (c.confirm and M.pending(id, c.confirm)) then
		return
	end
	update(id, function(chat: Chat)
		chat.edit, chat.confirm, chat.confirm_hash, chat.conflict, chat.error, chat.blocked = nil, nil, nil, nil, nil, nil
	end)
end

function M.ask_delete(id: string)
	local c = peek(id)
	local n = M.selected(id)
	if not c or not c.own or not n or M.pending(id, n.name) or not n.body or not n.hash then
		return
	end
	local hash = n.hash
	update(id, function(chat: Chat)
		chat.confirm, chat.confirm_hash = n.name, hash
		chat.edit, chat.error = nil, nil
	end)
end

function M.save(id: string)
	local c = peek(id)
	local edit = c and c.edit
	if not c or not c.own or not edit or edit.name ~= c.sel or c.saving or c.conflict then
		return
	end
	local name, text = edit.name, edit.text
	update(id, function(chat: Chat)
		chat.saving = true
		chat.error = nil
	end)
	api.write(target(id), name, text, edit.hash):after(function(r: any)
		update(id, function(chat: Chat)
			chat.saving = nil
			if r.status == "written" and r.note then
				put(chat, note_of(r.note))
				if chat.edit and chat.edit.name == name then
					chat.edit = if chat.edit.text == text then nil else { name = name, text = chat.edit.text, hash = r.note.hash, base = text }
					if not chat.edit then
						chat.blocked = nil
					end
				end
			elseif not (chat.edit and chat.edit.name == name) then
				return
			elseif r.status == "changed" and r.note then
				chat.conflict = { name = name, note = note_of(r.note) }
			else
				chat.conflict = { name = name, deleted = true }
			end
		end)
	end, function(err: any)
		update(id, function(chat: Chat)
			chat.saving = nil
			chat.error = message(err)
		end)
	end)
end

function M.keep_mine(id: string)
	update(id, function(c: Chat)
		local d = c.conflict
		local edit = c.edit
		if not d or not edit or d.deleted or not d.note or not d.note.hash then
			return
		end
		c.edit = { name = edit.name, text = edit.text, hash = d.note.hash, base = edit.base }
		c.conflict = nil
	end)
end

function M.reload(id: string)
	local c = peek(id)
	local d = c and c.conflict
	if not d then
		return
	end
	local name = d.name
	local function settle(note: Note?)
		update(id, function(chat: Chat)
			if not chat.conflict or chat.conflict.name ~= name then
				return
			end
			chat.conflict, chat.edit, chat.error, chat.blocked = nil, nil, nil, nil
			if note then
				put(chat, note)
			else
				forget(chat, name)
			end
		end)
		if not note then
			M.recount(id)
		end
	end
	if d.deleted then
		settle(nil)
		return
	end
	api.read(target(id), name):after(function(r: any)
		settle(if r.status == "read" and r.note then note_of(r.note) else nil)
	end, function(err: any)
		update(id, function(chat: Chat)
			chat.error = message(err)
		end)
	end)
end

function M.delete(id: string, on_gone: (name: string, finish: () -> ()) -> ())
	local c = peek(id)
	local name = c and c.confirm
	local hash = c and c.confirm_hash
	if not c or not name or not hash or c.sel ~= name or M.pending(id, name) then
		return
	end
	update(id, function(chat: Chat)
		set_pending(chat, name, true)
		chat.error = nil
	end)
	local function gone()
		local function finish()
			update(id, function(chat: Chat)
				forget(chat, name)
			end)
		end
		if M.open:peek() == id then
			on_gone(name, finish)
		else
			finish()
		end
	end
	api.delete(target(id), name, hash):after(function(r: any)
		if r.status == "deleted" or r.status == "missing" then
			M.recount(id)
			gone()
			return
		end
		update(id, function(chat: Chat)
			set_pending(chat, name, false)
			if chat.confirm == name then
				chat.confirm, chat.confirm_hash = nil, nil
			end
			if r.note then
				put(chat, note_of(r.note))
			end
			chat.error = ui.t(if r.unlisted then "memory.unlisted" else "memory.delete_changed", { name = name }):get()
		end)
	end, function(err: any)
		update(id, function(chat: Chat)
			set_pending(chat, name, false)
			chat.error = message(err)
		end)
	end)
end

return M
