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

-- (A chat gone from the lists is asked of still: who takes its place?)
local leads: { [string]: string } = {}
-- Each lead with delegates on the lists: it, then them, as the lists have them.
M.groups = ui.computed(function(): { [string]: { string } }
	local listed: { [string]: boolean } = {}
	local chats = sessions.now:get().chats
	for _, c in chats do
		listed[c.id] = true
	end
	local out: { [string]: { string } } = {}
	for _, c in chats do
		local lead = M.lead(c.id)
		-- (Through a delegate put away since, to the lead it had.)
		if not listed[lead] and leads[lead] then
			lead = leads[lead]
		end
		if lead ~= c.id and listed[lead] then
			out[lead] = out[lead] or { lead }
			table.insert(out[lead], c.id)
			leads[c.id] = lead
		end
	end
	return out
end)
local group_of = ui.computed(function(): { [string]: string }
	local out: { [string]: string } = {}
	for lead, ids in M.groups:get() do
		for _, id in ids do
			out[id] = lead
		end
	end
	return out
end)

-- The lead whose group `id` is in (its own, for a lead); nil for a chat that works alone.
function M.group(id: string): string?
	return group_of:get()[id]
end
function M.group_now(id: string): string?
	return group_of:peek()[id]
end
function M.last_lead(id: string): string?
	return leads[id]
end

-- Its work is over: nothing runs or asks there, and it didn't fail. (Seen or not.)
function M.over(c: any): boolean
	local d = M.all:get()[c.id]
	return d ~= nil and d.over and (c.status == nil or c.status == "done") and not c.errored and (c.running_subagents or 0) == 0
end

return M
