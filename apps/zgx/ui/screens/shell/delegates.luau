-- The chats another chat delegated, and the lead each works for.

local sessions = require("@account/sessions")

local M = {}

export type Delegate = { id: string, by: string, over: boolean }

-- (A thread an agent opened for the person, a fork and a side chat aren't: nobody's work but their own.)
M.all = ui.computed(function(): { [string]: Delegate }
	local out: { [string]: Delegate } = {}
	for parent, list in sessions.now:get().children or {} do
		for _, c: any in list do
			if not c.side and c.compare == nil and (c.delegation ~= nil or c.child_kind == "subagent") then
				local going = c.delegation == "running" or c.delegation == "pending"
				out[c.id] = { id = c.id, by = c.delegated_by or parent, over = not going and c.delegation ~= "failed" and not c.errored }
			end
		end
	end
	return out
end)

function M.is(id: string): boolean
	return M.all:get()[id] ~= nil
end

-- The chat a delegate works for in the end: its opener's opener, up to one nobody delegated.
function M.lead(id: string): string
	local all = M.all:get()
	local at, seen = id, {}
	while all[at] and not seen[at] do
		seen[at] = true
		at = all[at].by
	end
	return at
end

-- Its work is over: nothing runs or asks there, and it didn't fail. (Seen or not.)
function M.over(c: any): boolean
	local d = M.all:get()[c.id]
	return d ~= nil and d.over and (c.status == nil or c.status == "done") and not c.errored and (c.running_subagents or 0) == 0
end

return M
