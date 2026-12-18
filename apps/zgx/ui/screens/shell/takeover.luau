local splits = require("@app/screens/shell/split")
local chat_shared = require("@app/screens/chat/shared")
local delegates = require("@app/screens/shell/delegates")

local M = {}

local TYPING_EVERY = 20

M.state = ui.shared("takeover", { managed = {}, person = {}, close = {} } :: any)

M.holder = ui.computed(function(): string?
	return M.state:get().holder
end)

M.managed = splits.tree.steady(function(): { [string]: boolean }
	local out: { [string]: boolean } = {}
	for _, id in M.state:get().managed or {} do
		out[id] = true
	end
	return out
end)

function M.has_draft(id: string): boolean
	local d = chat_shared.draft_of(id)
	return d.text ~= "" or #d.cargo > 0
end

function M.release()
	local ok, done = pcall(ui.call, "takeover.release", nil)
	if ok then
		done:after(function() end, function() end)
	end
end

local typed_at: { [string]: number } = {}
ui.effect(function()
	M.holder:get()
	typed_at = {}
end)
function M.typed(id: string)
	if M.state:peek().holder == nil then
		return
	end
	local now = os.time()
	if typed_at[id] and now - typed_at[id] < TYPING_EVERY then
		return
	end
	typed_at[id] = now
	pcall(ui.invoke, "takeover.typing", id)
end

local reported = ""
ui.effect(function()
	local open: { string }, pinned: { string }, viewing: { string } = {}, {}, {}
	local shown = splits.current_key()
	for _, key in splits.tabs:get() do
		local pin = splits.is_pinned(key)
		for _, id in splits.panes(key) do
			if id ~= splits.NEW then
				table.insert(open, id)
				if pin then
					table.insert(pinned, id)
				end
				if key == shown then
					table.insert(viewing, id)
				end
				-- (Its lead keeps the tab too, whichever of the group shows there.)
				local lead = delegates.group(id)
				if lead and lead ~= id and not table.find(open, lead) then
					table.insert(open, lead)
					if pin then
						table.insert(pinned, lead)
					end
				end
			end
		end
	end
	local said = `{table.concat(open, ",")}|{table.concat(pinned, ",")}|{table.concat(viewing, ",")}`
	if said ~= reported then
		reported = said
		pcall(ui.invoke, "takeover.tabs", { open = open, pinned = pinned, viewing = viewing })
	end
end)

local function close_tabs_of(ids: { string })
	for _, id in ids do
		-- (A delegate's tab is its lead's, and the lead's goes with whichever of the group it shows.)
		if (delegates.group_now(id) or id) ~= id then
			continue
		end
		for _, key in splits.tabs:peek() do
			local panes = splits.panes(key)
			local at = table.find(panes, id)
			for i, pane in panes do
				at = at or (if delegates.group_now(pane) == id then i else nil)
			end
			if at then
				local shows = panes[at]
				if not splits.is_pinned(key) and key ~= splits.current_key() and not M.has_draft(id) and not M.has_draft(shows) then
					if #panes >= 2 then
						splits.close(shows)
					else
						splits.close_tabs({ key })
					end
				end
				break
			end
		end
	end
end

local asked: { [string]: boolean } = {}
ui.effect(function()
	local now: { [string]: boolean } = {}
	local fresh: { string } = {}
	for _, id in M.state:get().close or {} do
		now[id] = true
		if not asked[id] then
			table.insert(fresh, id)
		end
	end
	asked = now
	if #fresh > 0 then
		ui.after(0, function()
			close_tabs_of(fresh)
		end)
	end
end)

return M
