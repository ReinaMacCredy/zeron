-- A reply's work (ds/activity) whose rows open to what each tool did
-- (ds/tool_detail), for tests/tool_detail.test.luau: an edit (its files'
-- counts, its whole diff in the sidecar), a command (a 30-line summary, its
-- whole output in the sidecar), a read, and an older doc's edit carrying
-- its diff; then commands with a short output, a failed one (Claude Code's
-- "Exit code 2" leading it, colours and a progress line's carriage
-- returns in it), a huge one, one still running whose output is
-- `test_tool_stream`, and one whose output the chat cut to its last ten
-- lines (of 300), the whole of it read from its host as
-- `test_tool_whole` says: "ok", "hold" (it comes when `test_tool_release`
-- moves), or a failure's word ("offline", "update", "unavailable"). Fetches are stubbed (`test_tool_fetches`, one line
-- each; the output's first fetch fails while `test_tool_fail` is set). The
-- work is made again, as a reload makes it, when `test_tool_generation`
-- moves; it is the reply's live tail while `test_tool_live` is set. A file
-- opened from a row is `test_tool_opened` ("path@line-end").
-- Here, beside app.luau, as a mounted script loads modules from its own
-- directory down.

ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local Activity = require("@ds/activity")
local ToolDetail = require("@ds/tool_detail")

local fetches = ui.state("test_tool_fetches", "")
local fail = ui.state("test_tool_fail", false)
local generation = ui.state("test_tool_generation", 1)
local stream = ui.state("test_tool_stream", "Compiling zeron\n")
local whole = ui.state("test_tool_whole", "ok")
local release = ui.state("test_tool_release", 0)
local live = ui.state("test_tool_live", false)
local opened = ui.state("test_tool_opened", "")

local function settled(value: any, err: any?): any
	return {
		after = function(_self: any, ok: (any) -> (), bad: (any) -> ())
			if err then
				bad(err)
			else
				ok(value)
			end
		end,
	}
end

local THIRTY = {}
for i = 1, 30 do
	table.insert(THIRTY, `line {i}`)
end

ToolDetail.fetch = function(blob_ref: string): any
	fetches:set(fetches:peek() .. blob_ref .. "\n")
	if blob_ref == "c/p1.diff" then
		local lines = {
			{ kind = "hunk", text = "@@ -1,43 +1,43 @@" },
			{ kind = " ", old = 1, new = 1, text = "fn main() {" },
			{ kind = "-", old = 2, text = "    old_call();" },
			{ kind = "+", new = 2, text = "    new_call();" },
		}
		for i = 3, 42 do
			table.insert(lines, { kind = " ", old = i, new = i, text = `    step({i});` })
		end
		table.insert(lines, { kind = " ", old = 43, new = 43, text = "}" })
		return settled({
			kind = "diff",
			path = "src/app.rs",
			added = 1,
			removed = 1,
			lines = lines,
		})
	end
	if fail:peek() then
		fail:set(false)
		return settled(nil, "offline")
	end
	return settled({ kind = "output", lines = THIRTY, more = 0 })
end

local THREE_HUNDRED: { string } = {}
for i = 1, 300 do
	table.insert(THREE_HUNDRED, `case {i} ok`)
end
local WHOLE = table.concat(THREE_HUNDRED, "\n")

local held: { () -> () } = {}
ui.effect(function()
	if release:get() == 0 then
		return
	end
	local now = held
	held = {}
	for _, go in now do
		go()
	end
end)

ToolDetail.fetch_output = function(chat: string, id: string): any
	fetches:append(`whole:{chat}/{id}\n`)
	local how = whole:peek()
	local value = { kind = "output", text = WHOLE, trimmed = false, exit_code = 0 }
	if how == "hold" then
		return {
			after = function(_self: any, ok: (any) -> (), _bad: (any) -> ())
				table.insert(held, function()
					ok(value)
				end)
			end,
		}
	elseif how ~= "ok" then
		return settled(nil, how)
	end
	return settled(value)
end

local HUGE = {}
for i = 1, 5000 do
	table.insert(HUGE, `row {i}`)
end

local TOOLS = {
	{ id = "p1", kind = "edit", verb = "Edited", target = "app.rs", path = "src/app.rs", added = 1, removed = 1, stats = { { path = "src/app.rs", added = 1, removed = 1 } }, diff_ref = "c/p1.diff" },
	{ id = "p2", kind = "exec", verb = "Ran", target = "cargo test", output = table.concat(THIRTY, "\n"), output_ref = "c/p2", output_bytes = 12345 },
	{ id = "p3", kind = "read", verb = "Read", target = "notes.md", call = "docs/notes.md", output = "# Notes\nThe first line." },
	{
		id = "p4",
		kind = "edit",
		verb = "Edited",
		target = "old.txt",
		diff = { kind = "diff", path = "old.txt", lines = { { kind = "hunk", text = "@@ -1 +1 @@" }, { kind = "-", old = 1, text = "before" }, { kind = "+", new = 1, text = "after" } } },
	},
	{ id = "p5", kind = "exec", verb = "Ran", target = "echo ok", output = "ok\n" },
	{
		id = "p6",
		kind = "exec",
		verb = "Ran",
		target = "make",
		failed = true,
		output = "Exit code 2\n\27[1;31merror\27[0m: \27]0;title\7missing \27[4mtarget\27[24m\nfetch 10%\rfetch 100%\n",
	},
	{ id = "p7", kind = "exec", verb = "Ran", target = "seq 5000", output = table.concat(HUGE, "\n") },
	{
		id = "p9",
		kind = "exec",
		verb = "Ran",
		target = "cargo test --workspace",
		call = "cargo test --workspace",
		copy_command = "cargo test --workspace",
		output = table.concat(THREE_HUNDRED, "\n", 291, 300),
		output_truncated = true,
		output_lines = 300,
		output_bytes = #WHOLE,
		exit_code = 0,
		chat = "c1",
		execution_key = "ek-p9",
	},
}

local function tools(): { any }
	local all = table.clone(TOOLS)
	table.insert(all, { id = "p8", kind = "exec", verb = "Ran", target = "cargo build", output = stream:get() })
	return all
end

return ui.column {
	w_full = true,
	h_full = true,
	p = "$space.4",
	ui.presence(function(): string
		return tostring(generation:get())
	end, function(): Node
		return ui.scroll {
			w_full = true,
			h_full = true,
			Activity {
				key = "work-1",
				tools = tools,
				live = function(): boolean
					return live:get()
				end,
				open_file = function(path: string, at: Activity.At?)
					opened:set(if at then `{path}@{at.line}{if at.end_line then `-{at.end_line}` else ""}` else path)
				end,
				file_opens = function(): boolean
					return true
				end,
			},
		}
	end),
}
