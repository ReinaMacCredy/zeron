-- For fixtures only: the groups and sections `zeron_proto::threads` gives each lead in the app.
local M = {}

local ORDER = { "waiting", "review", "stopped", "working", "planned", "watching", "yours" }

local function group_of(r: any): string?
	local st = r.state
	if r.archived then
		return nil
	elseif st == "waitingOnYou" and not r.cut_off then
		return "waiting"
	elseif r.kind == "yours" then
		return "yours"
	elseif st == "waitingOnYou" or (st == "failed" and r.kind ~= "peer") then
		return "stopped"
	elseif st == "working" then
		return "working"
	elseif st == "done" or st == "skipped" or st == "cancelled" then
		return nil
	elseif r.kind == "peer" then
		return "watching"
	elseif st == "readyForReview" then
		return if r.reading then "working" else "review"
	end
	return "planned"
end

local function stem_of(title: string): string?
	local base = string.gsub(title, "%s*%b()%s*$", "")
	local s = string.gsub(base, "%s*#?%d+%s*$", "")
	return if s ~= base and s ~= "" then s else nil
end

local function key_of(r: any): string
	return if r.step then `step:{r.step}` else r.key
end

local function lead(entry: any): any
	local out = table.clone(entry)
	local rows, batches, by = {}, {} :: { [string]: any }, {} :: { [string]: any }
	local function grouped(list: { any }?): { any }
		local copy = {}
		for _, r in list or {} do
			local c = table.clone(r)
			c.group = group_of(r)
			table.insert(copy, c)
			table.insert(rows, c)
		end
		return copy
	end
	out.rows, out.yours = grouped(entry.rows), grouped(entry.yours)
	local function stem(r: any): string?
		local folds = r.kind ~= "peer" and (r.group == "review" or r.group == "stopped" or r.group == "working")
		return if folds then stem_of(r.title or "") else nil
	end
	for _, r in rows do
		local s = stem(r)
		if s then
			batches[s] = batches[s] or { rows = {}, gone = {} }
			table.insert(batches[s].rows, r)
		end
	end
	for _, a in entry.archived or {} do
		local b = batches[stem_of(a.title) or ""]
		if b then
			table.insert(b.gone, a.chat)
		end
	end
	for _, r in rows do
		local b = batches[stem(r) or ""]
		if b and #b.rows + #b.gone >= 3 then
			if b.rows[1] == r then
				local g, keys, at = "review", {}, 0
				for _, m in b.rows do
					g = if m.group == "working" or g == "working" then "working" elseif m.group == "stopped" then "stopped" else g
					at = math.max(at, m.updated or 0)
					table.insert(keys, key_of(m))
				end
				by[g] = by[g] or {}
				table.insert(by[g], { key = `batch:{stem(r)}`, title = stem(r), rows = keys, gone = b.gone, batch = true, at = at })
			end
		elseif r.group then
			by[r.group] = by[r.group] or {}
			table.insert(by[r.group], { key = key_of(r), title = r.title or "", rows = { key_of(r) }, gone = {}, batch = false, at = r.updated })
		end
	end
	for _, g in { "review", "stopped", "yours" } do
		if by[g] then
			table.sort(by[g], function(a: any, b: any): boolean
				return if a.at ~= b.at then (a.at or 0) > (b.at or 0) else a.key < b.key
			end)
		end
	end
	out.sections = {}
	for _, g in ORDER do
		if by[g] then
			table.insert(out.sections, { group = g, items = by[g] })
		end
	end
	return out
end

function M.leads(all: { [string]: any }): { [string]: any }
	local out = {}
	for id, entry in all do
		out[id] = if entry.rows then lead(entry) else entry
	end
	return out
end

return M
