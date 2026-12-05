local Draft = require("@app/screens/instructions/api")
local sessions = require("@account/sessions")
local shell = require("@app/shell_fixture")
local files = require("@app/screens/files/api") :: any

local calls = ui.state("test_instructions_calls", "")
local said: { string } = {}
local function note(what: string)
	table.insert(said, what)
	calls:set(table.concat(said, ","))
end

local checkout_now = "c1"
local disk: { [string]: string } = { ["README.md"] = "# Atlas\n" }
local shown_disk = ui.state("test_instructions_disk", disk)
local function hash(text: string): string
	return `h{#text}:{string.sub(text, 1, 12)}`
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
files.list = function(_target: any, _dir: string): any
	local entries = {}
	for path, text in disk do
		table.insert(entries, { name = path, path = path, dir = false, kind = "file", size = #text, ignored = false, readonly = false, rev = "r1" })
	end
	return settle({ checkout = checkout_now, can_move = true, can_delete = true, truncated = false, entries = entries })
end
local hold_reads = false
ui.command {
	id = "instructions.checkout_moves",
	title = "The folder's checkout moves",
	run = function()
		checkout_now = checkout_now .. "+"
	end,
}
local fail_agents_reads = false
ui.command {
	id = "instructions.fail_agents_reads",
	title = "Reads of AGENTS.md fail",
	run = function()
		fail_agents_reads = not fail_agents_reads
	end,
}
local fail_reads = false
ui.command {
	id = "instructions.fail_reads",
	title = "Reads of a file there fail",
	run = function()
		fail_reads = not fail_reads
	end,
}
local held_reads: { () -> () } = {}
local link = false
files.read = function(_target: any, path: string): any
	local text = disk[path]
	local function answer(): any
		if not text then
			return settle(nil, "file not found")
		elseif link and path == "CLAUDE.md" then
			return settle({ checkout = checkout_now, path = path, size = 9, readonly = "symlink", truncated = false, here = true })
		end
		return settle({ checkout = checkout_now, path = path, text = text, hash = hash(text), size = #text, encoding = "utf8", line_ending = "lf", truncated = false, here = true })
	end
	if fail_agents_reads and path == "AGENTS.md" then
		return settle(nil, "Permission denied (os error 13)")
	end
	if fail_reads and text then
		return settle(nil, "Permission denied (os error 13)")
	end
	if not hold_reads then
		return answer()
	end
	return {
		after = function(_, ok: (any) -> (), fail: ((any) -> ())?)
			table.insert(held_reads, function()
				answer():after(ok, fail)
			end)
		end,
	}
end
ui.command {
	id = "instructions.hold_reads",
	title = "Reads wait",
	run = function()
		hold_reads = true
	end,
}
ui.command {
	id = "instructions.release_reads",
	title = "Reads land",
	run = function()
		hold_reads = false
		local now = held_reads
		held_reads = {}
		for _, go in now do
			go()
		end
	end,
}
ui.command {
	id = "instructions.claude_link",
	title = "CLAUDE.md is a link to AGENTS.md",
	run = function()
		link = true
		disk["CLAUDE.md"] = disk["AGENTS.md"] or ""
		shown_disk:set(table.clone(disk))
	end,
}
local fail_writes = false
local hold_writes = false
local held_writes: { () -> () } = {}
ui.command {
	id = "instructions.hold_writes",
	title = "Writes wait",
	run = function()
		hold_writes = true
	end,
}
ui.command {
	id = "instructions.release_writes",
	title = "Writes land",
	run = function()
		local now = held_writes
		held_writes = {}
		for _, go in now do
			go()
		end
	end,
}
ui.command {
	id = "instructions.fail_writes",
	title = "Writes fail, or work again",
	run = function()
		fail_writes = not fail_writes
	end,
}
files.create = function(_target: any, path: string, _dir: boolean?, checkout: string?): any
	note(`create:{path}`)
	if checkout ~= checkout_now then
		return settle({ status = "rejected", reason = "workspaceChanged", message = "Workspace changed; refresh before creating" })
	end
	if disk[path] then
		return settle({ status = "rejected", reason = "destinationExists", message = "Something already has that name" })
	end
	disk[path] = ""
	shown_disk:set(table.clone(disk))
	return settle({ status = "applied" })
end
local function write_now(request: any): any
	local now = disk[request.path]
	if not now then
		return settle({ status = "conflict", reason = "deleted" })
	end
	if hash(now) ~= request.hash then
		return settle({ status = "conflict", reason = "changed", hash = hash(now) })
	end
	disk[request.path] = request.text
	shown_disk:set(table.clone(disk))
	return settle({ status = "written", hash = hash(request.text), size = #request.text })
end
files.write = function(_target: any, request: any): any
	note(`write:{request.path}`)
	if fail_writes then
		return settle(nil, "offline")
	end
	if request.checkout ~= checkout_now then
		return settle(nil, "Workspace changed since this file was opened. Switch back to save your edits.")
	end
	if hold_writes then
		local request_now = table.clone(request)
		return {
			after = function(_, ok: (any) -> (), fail: ((any) -> ())?)
				table.insert(held_writes, function()
					hold_writes = false
					write_now(request_now):after(ok, fail)
				end)
			end,
		}
	end
	return write_now(request)
end

ui.command {
	id = "instructions.agents_md",
	title = "The folder has an AGENTS.md",
	run = function()
		disk["AGENTS.md"] = "# Atlas\n\n## Build\n- Run make preview.\n- Run make test before you commit.\n  It needs the fake payment server.\n\n```sh\nmake test\n```\n"
		shown_disk:set(table.clone(disk))
	end,
}

local waiting: { { ok: (any) -> (), fail: (any) -> () } } = {}
local stub = Draft :: any
stub.draft = function(_target: any, file: string, id: string): any
	note(`draft:{file}`)
	return {
		after = function(_, ok: (any) -> (), fail: ((any) -> ())?)
			table.insert(waiting, { ok = ok, fail = fail or function() end })
		end,
	}
end
stub.stop = function(_target: any, id: string): any
	note("stop")
	return {
		after = function(_, ok: (any) -> ())
			ok(nil)
		end,
	}
end

ui.command {
	id = "instructions.draft_lands",
	title = "The draft lands",
	run = function()
		local now = waiting
		waiting = {}
		for _, w in now do
			w.ok({
				model = "Haiku 4.5",
				lines = {
					{ text = "Run make test before you commit.", source = "Makefile" },
					{ text = "Checkout lives in src/checkout/.", source = "README.md" },
				},
			})
		end
	end,
}

ui.command {
	id = "instructions.draft_lands_empty",
	title = "The draft lands with no lines",
	run = function()
		local now = waiting
		waiting = {}
		for _, w in now do
			w.ok({ model = "Haiku 4.5", lines = {} })
		end
	end,
}

ui.command {
	id = "instructions.draft_fails",
	title = "The draft fails",
	run = function()
		local now = waiting
		waiting = {}
		for _, w in now do
			w.fail({ message = "No agent on this device can draft instructions. Install Claude Code or Codex." })
		end
	end,
}

ui.command {
	id = "instructions.agents_md_changes",
	title = "Someone else changes AGENTS.md",
	run = function()
		disk["AGENTS.md"] = "# Atlas, changed elsewhere\n"
		shown_disk:set(table.clone(disk))
	end,
}

ui.command {
	id = "instructions.agents_md_restructured",
	title = "AGENTS.md gets a code block where a line was",
	run = function()
		disk["AGENTS.md"] = "# Atlas\n\n## Build\n```sh\nsecret code\n```\n- Run make test before you commit.\n"
		shown_disk:set(table.clone(disk))
	end,
}

ui.command {
	id = "instructions.agents_md_third",
	title = "AGENTS.md changes again",
	run = function()
		disk["AGENTS.md"] = "# Third version\n"
		shown_disk:set(table.clone(disk))
	end,
}

ui.command {
	id = "instructions.claude_md_appears",
	title = "The agent writes CLAUDE.md",
	run = function()
		disk["CLAUDE.md"] = "- From the agent.\n"
		shown_disk:set(table.clone(disk))
	end,
}

ui.command {
	id = "instructions.agents_md_deleted",
	title = "AGENTS.md is deleted",
	run = function()
		disk["AGENTS.md"] = nil
		shown_disk:set(table.clone(disk))
	end,
}

local turns = 1
ui.command {
	id = "instructions.turn_ends",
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
	id = "instructions.folders",
	title = "Chats get their folders",
	run = function()
		local now = table.clone(sessions.now:peek() :: any)
		local chats = {}
		for _, c in now.chats do
			local copy = table.clone(c)
			if copy.project == "atlas" then
				copy.cwd = "/work/atlas"
			end
			if copy.id == "a3" then
				copy.harness = "claude-code"
				copy.turn = "t1"
			end
			table.insert(chats, copy)
		end
		now.chats = chats
		sessions.now:set(now)
	end,
}

return shell
