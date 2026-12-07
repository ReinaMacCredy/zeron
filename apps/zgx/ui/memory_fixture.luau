local api = require("@app/screens/memory/api") :: any
local sessions = require("@account/sessions")
local shell = require("@app/shell_fixture")

local calls = ui.state("test_memory_calls", "")
local said: { string } = {}
local function note(what: string)
	table.insert(said, what)
	calls:set(table.concat(said, ","))
end

local FOLDER = "~/.claude/projects/-work-atlas/memory"
local reported = false
local edits = 0
local disk: { { name: string, title: string, body: string, edit: number } } = {
	{ name = "prices-in-cents.md", title = "Prices are stored in cents", body = "Prices are integers in cents. Convert with toDisplay() only at the edge of the UI.", edit = 0 },
	{ name = "fake-payment-server.md", title = "Tests use the fake payment server", body = "make test needs the fake payment server. make dev starts it on port 4010.", edit = 0 },
	{ name = "dist-is-generated.md", title = "Do not edit files under dist/, regenerate them with make build", body = "Everything under dist/ is generated. Change the source and run make build.", edit = 0 },
}
local shown_disk = ui.state("test_memory_disk", {} :: { [string]: string })
local function show()
	local out = {}
	for _, n in disk do
		out[n.name] = n.body
	end
	shown_disk:set(out)
end
show()

local function hash(n: any): string
	return `h{n.edit}:{#n.body}`
end
local function wire(n: any): any
	return { name = n.name, title = n.title, path = `{FOLDER}/{n.name}`, modifiedMs = (os.time() - 7200) * 1000, body = n.body, hash = hash(n) }
end
local function find(name: string): (any, number?)
	for i, n in disk do
		if n.name == name then
			return n, i
		end
	end
	return nil, nil
end
local function settle(value: any, err: string?): any
	return {
		after = function(_, ok: (any) -> (), fail: ((any) -> ())?)
			ui.after(0, function()
				if err then
					if fail then
						fail({ message = err })
					end
				else
					ok(value)
				end
			end)
		end,
	}
end

local foreign = false
local function where(): any
	return { folder = FOLDER, own = not foreign, count = #disk }
end
api.count = function(_target: any): any
	note("count")
	return settle(if reported then where() else { count = 0, notes = {} })
end
api.list = function(_target: any, query: string?): any
	note(if query then `search:{query}` else "list")
	if not reported then
		return settle({ count = 0, notes = {}, query = query })
	end
	local notes = {}
	for _, n in disk do
		local hay = string.lower(`{n.title}\n{n.name}\n{n.body}`)
		local hit = true
		for word in string.gmatch(string.lower(query or ""), "%S+") do
			hit = hit and string.find(hay, word, 1, true) ~= nil
		end
		if hit then
			local w = wire(n)
			w.body = nil
			table.insert(notes, w)
		end
	end
	local out = where()
	out.notes = notes
	out.query = query
	return settle(out)
end
local fail_reads = false
ui.command {
	id = "memory.fail_reads",
	title = "Reads of a note fail, or work again",
	run = function()
		fail_reads = not fail_reads
	end,
}
api.read = function(_target: any, name: string): any
	note(`read:{name}`)
	if fail_reads then
		return settle(nil, "Permission denied (os error 13)")
	end
	local n = find(name)
	return settle(if n then { status = "read", note = wire(n) } else { status = "missing" })
end
api.write = function(_target: any, name: string, body: string, expected: string): any
	note(`write:{name}`)
	local n = find(name)
	if not n then
		return settle({ status = "missing" })
	elseif hash(n) ~= expected then
		return settle({ status = "changed", note = wire(n) })
	end
	edits += 1
	n.body = body
	n.edit = edits
	show()
	local w = wire(n)
	w.modifiedMs = os.time() * 1000
	return settle({ status = "written", note = w })
end
local hold_deletes = false
local held_deletes: { () -> () } = {}
local function delete_now(name: string, expected: string): any
	local n, i = find(name)
	if not n or not i then
		return settle({ status = "missing" })
	elseif hash(n) ~= expected then
		return settle({ status = "changed", note = wire(n) })
	end
	table.remove(disk, i)
	show()
	return settle({ status = "deleted" })
end
api.delete = function(_target: any, name: string, expected: string): any
	note(`delete:{name}`)
	if not hold_deletes then
		return delete_now(name, expected)
	end
	return {
		after = function(_, ok: (any) -> (), fail: ((any) -> ())?)
			table.insert(held_deletes, function()
				delete_now(name, expected):after(ok, fail)
			end)
		end,
	}
end

ui.command {
	id = "memory.hold_deletes",
	title = "Deletes wait",
	run = function()
		hold_deletes = true
	end,
}

ui.command {
	id = "memory.release_deletes",
	title = "Deletes land",
	run = function()
		hold_deletes = false
		local now = held_deletes
		held_deletes = {}
		for _, go in now do
			go()
		end
	end,
}

ui.command {
	id = "memory.foreign",
	title = "Claude's memory is set to a folder of its own choosing",
	run = function()
		foreign = true
	end,
}

ui.command {
	id = "memory.claude",
	title = "Tidy the tests runs on Claude Code",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		local chats = {}
		for _, c in now.chats do
			local copy = table.clone(c)
			if copy.id == "a3" then
				copy.harness = "claude-code"
				copy.cwd = "/work/atlas"
				copy.turn = "t1"
			end
			table.insert(chats, copy)
		end
		now.chats = chats
		sessions.now:set(now)
	end,
}

local turns = 1
ui.command {
	id = "memory.turn_ends",
	title = "A turn ends",
	run = function()
		turns += 1
		local now = table.clone(sessions.now:peek() :: any)
		local chats = {}
		for _, c in now.chats do
			local copy = table.clone(c)
			if copy.id == "a3" then
				copy.turn = `t{turns}`
			end
			table.insert(chats, copy)
		end
		now.chats = chats
		sessions.now:set(now)
	end,
}

ui.command {
	id = "memory.reported",
	title = "Claude reports its memory folder",
	run = function()
		reported = true
	end,
}

ui.command {
	id = "memory.note_changes",
	title = "Claude in the terminal changes the fake payment server note",
	run = function()
		local n = find("fake-payment-server.md")
		if n then
			edits += 1
			n.body = "make dev starts the fake payment server on port 4011."
			n.edit = edits
			show()
		end
	end,
}

return shell
