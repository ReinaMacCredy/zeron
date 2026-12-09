local sessions = require("@account/sessions")
local splits = require("@app/screens/shell/split")
local prefs = require("@app/screens/settings/prefs")
local toast = require("@ds/toast")

local M = {}

local SEND_AFTER = 700

M.remote = ui.shared("tab_sync.state", { heard = false, synced = false, layout = nil } :: any)
local joined = ui.persist("shell_tab_sync_joined", false)

local function canon(v: any): string
	if type(v) == "string" then
		return string.format("%q", v)
	elseif type(v) ~= "table" then
		return tostring(v)
	elseif next(v) == nil or #v > 0 then
		local parts: { string } = {}
		for _, x in v do
			table.insert(parts, canon(x))
		end
		return `[{table.concat(parts, ",")}]`
	end
	local keys: { string } = {}
	for k in v do
		table.insert(keys, tostring(k))
	end
	table.sort(keys)
	local parts: { string } = {}
	for _, k in keys do
		table.insert(parts, `{k}={canon(v[k])}`)
	end
	return "{" .. table.concat(parts, ",") .. "}"
end
M.canon = canon

local agreed: string? = nil
local heard: string? = nil
local settled = false
local applying = false
local pending = false
local waiting = 0
local missing: { string } = {}

local function forget()
	agreed, heard, settled, pending = nil, nil, false, false
	missing = {}
	waiting += 1
end

local function known(): (id: string) -> boolean
	local now = sessions.now:peek()
	local ids: { [string]: boolean } = {}
	for _, c in now.chats do
		ids[c.id] = true
	end
	for _, list in now.children or {} do
		for _, c: any in list do
			ids[c.id] = true
		end
	end
	return function(id: string): boolean
		return ids[id] == true
	end
end

function M.share(layout: splits.Layout): any
	return ui.call("tab_sync.share", { layout = layout })
end

local function send()
	local layout = splits.layout_now()
	local said = canon(layout)
	agreed, heard = said, said
	M.share(layout):after(function() end, function(err: any)
		if agreed == said then
			agreed = nil
		end
		local words = if type(err) == "table" then err.message elseif err ~= nil then tostring(err) else nil
		toast.show { title = ui.t("settings.general.sync_tabs.failed"):get(), body = if type(words) == "string" then words else nil, tone = "danger" }
	end)
end

local function adopt(layout: any, merge: boolean)
	applying = true
	missing = splits.adopt(layout, known(), merge)
	applying = false
	agreed = canon(splits.layout_now())
	if #missing > 0 then
		sessions.now:get()
	end
end

-- (Their tabs can come before the chats in them: take theirs again once one of those arrives.)
local function arrived(): boolean
	if #missing == 0 then
		return false
	end
	sessions.now:get()
	local here = known()
	for _, id in missing do
		if here(id) then
			return true
		end
	end
	return false
end

local ready = ui.computed(function(): boolean
	return sessions.now:get().state == "ready"
end)

ui.effect(function()
	local on = prefs.sync_tabs:get()
	local r = M.remote:get()
	if not on then
		forget()
		if joined:peek() then
			joined:set(false)
		end
		return
	end
	if not (r.heard and r.synced and ready:get()) then
		return
	end
	local theirs = if type(r.layout) == "table" then r.layout else nil
	local said = if theirs then canon(theirs) else nil
	if settled and said == heard and not arrived() then
		return
	end
	heard = said
	if pending then
		return
	end
	if not joined:peek() then
		if theirs then
			adopt(theirs, true)
		end
		joined:set(true)
		settled = true
		send()
		return
	end
	settled = true
	if theirs then
		adopt(theirs, false)
	else
		send()
	end
end)

ui.effect(function()
	local said = canon(splits.layout:get())
	if applying or not settled or said == agreed or not prefs.sync_tabs:peek() then
		return
	end
	waiting += 1
	pending = true
	local mine = waiting
	ui.after(SEND_AFTER, function()
		if mine == waiting then
			pending = false
			if settled and prefs.sync_tabs:peek() then
				send()
			end
		end
	end)
end)

return M
