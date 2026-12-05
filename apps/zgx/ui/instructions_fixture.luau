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
	return settle({ checkout = "c1", can_move = true, can_delete = true, truncated = false, entries = entries })
end
files.read = function(_target: any, path: string): any
	local text = disk[path]
	if not text then
		return settle(nil, "file not found")
	end
	return settle({ checkout = "c1", path = path, text = text, hash = hash(text), size = #text, encoding = "utf8", line_ending = "lf", truncated = false, here = true })
end
files.create = function(_target: any, path: string): any
	note(`create:{path}`)
	if disk[path] then
		return settle({ status = "rejected", reason = "destinationExists", message = "Something already has that name" })
	end
	disk[path] = ""
	shown_disk:set(table.clone(disk))
	return settle({ status = "applied" })
end
files.write = function(_target: any, request: any): any
	note(`write:{request.path}`)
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
