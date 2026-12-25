--

local ds = require("@ds")
local ContextMenu = require("@ds/context_menu")
local SessionRow = require("@ds/session_row")
local motion = require("@ds/motion")
local TabStrip = require("@ds/tab_strip")
local HoverCard = require("@ds/hover_card")
local PinTile = require("@ds/pin_tile")
local status = require("@ds/status")
local look = require("@app/screens/shell/project_look")
local route = require("@app/screens/shell/route")
local sessions = require("@account/sessions")
local Roster = require("@app/screens/chat/roster")
local splits = require("@app/screens/shell/split")
local frame = require("@app/screens/shell/frame")
local art = require("@app/screens/shell/art")
local top_bar = require("@app/screens/shell/top_bar")
local chat_shared = require("@app/screens/chat/shared")
local Threads = require("@ds/transcript_threads")
local Menu = require("@ds/menu")
local Figure = require("@ds/figure")
local takeover = require("@app/screens/shell/takeover")
local bots = require("@app/screens/bots/store")
local bot_avatar = require("@app/screens/bots/avatar")
local delegates = require("@app/screens/shell/delegates")
local Group = require("@app/screens/shell/tab_group")
require("@app/screens/shell/tab_rules")
require("@app/screens/shell/tab_sync")

local M = {}

local TAB_H, SLOT, TILE = 30, 24, 20
local MARK = 14
local TAB_MAX, TAB_MIN, TAB_GAP = 176, 128, 4
local KEY_W, KEY_MARK, KEY_WORD = 40, 14, 34
local KEY_TEXT = ui.raw(9, "a folded tab's word")
local CARD_REST, CARD_BUTTON = 350, 32
local TAB_RADIUS = "$zeron.corner.10"
local TITLE_SIZE = ui.raw(12, "Zeron's tab title, at any text size")
local BAR, LIFT = 42, 30
local DROP = (BAR - TAB_H) / 2
local FOLD_MS = 240
local PIN_PITCH = top_bar.PIN_W + top_bar.PIN_GAP
local FALL = 20
local NO_WALL = 100000
local THUMB_W, THUMB_H = 150, 92
local LIFT_MORPH_MS = 160
local SLIDE = { duration = 150, ease = "out(3)" }
local FADE, FADE_RATE = 36, 12
local STACK = 3
local FAN = { { x = 0, turn = -3 }, { x = 6, turn = 3 }, { x = 10, turn = 7 } }
local DRAFT = "draft"

local asked = ui.shared("chat.asks", {} :: { [string]: string })
local function standing(id: string, status: string?): string?
	return if status == "input" and asked:get()[id] == "approval" then "approval" else status
end

local rows = splits.tree.steady(function(): { [string]: any }
	local out: { [string]: any } = {}
	for _, c in sessions.now:get().chats do
		out[c.id] = {
			id = c.id,
			title = c.title,
			status = standing(c.id, if sessions.goal_waits(c) then "input" else c.status),
			updated = c.updated,
			started = (c :: any).started,
			agent = c.agent,
			mark = (c :: any).mark,
			harness = c.harness,
			agent_icon = (c :: any).agent_icon,
			project = c.project,
			device = c.device,
			branch = c.branch,
			tree = (c :: any).tree,
			pr = (c :: any).pr,
			fan = (c :: any).fan,
			settle = (c :: any).settle,
			last_message = (c :: any).last_message,
		}
	end
	for _, list in sessions.now:get().children or {} do
		for _, c: any in list do
			if Roster.is_thread(c) then
				out[c.id] = { id = c.id, title = c.title, status = standing(c.id, c.status), agent = c.agent, mark = c.mark, harness = c.harness, agent_icon = c.agent_icon, project = c.project, device = c.device, last_message = c.last_message }
			end
		end
	end
	return out
end)

local function chat_of(id: string): any
	return rows:get()[id]
end
local catalog = ui.shared("chat.catalog", { state = "looking", harnesses = {}, models = {} } :: any)
local function harness_mark(harness: string?): string?
	for _, h in catalog:get().harnesses or {} do
		if h.id == harness then
			return h.mark
		end
	end
	return nil
end
local function project_of(c: any): any
	if not c or not c.project then
		return nil
	end
	for _, p in sessions.projects:get() do
		if p.id == c.project then
			return p
		end
	end
	return nil
end

local recent = ui.persist("shell_session_tabs_recent", {} :: { string })

local shown = ui.computed(function(): { string }
	local live = rows:get()
	local out: { string } = {}
	local seen: { [string]: boolean } = {}
	for _, key in splits.tabs:get() do
		if not seen[key] then
			for _, id in splits.panes(key) do
				if live[id] then
					seen[key] = true
					table.insert(out, key)
					break
				end
			end
		end
	end
	return out
end)
M.shown = shown
M.recent = recent
M.DRAFT = DRAFT

local function tab_of(key: string): string
	return if key == "" then DRAFT else `{DRAFT}:{key}`
end
local function draft_in(tab: string?): string?
	if tab == DRAFT then
		return ""
	end
	return if tab and string.sub(tab, 1, #DRAFT + 1) == `{DRAFT}:` then string.sub(tab, #DRAFT + 2) else nil
end
M.tab_of = tab_of
M.draft_in = draft_in
local draft_put_away = ui.state("shell_session_tabs_drafts_away", {} :: { [string]: boolean })
local drafts = ui.computed(function(): { string }
	local home = route.chat:get().name == "home" and splits.focused:get() ~= splits.NEW
	local active = route.draft:get()
	local away = draft_put_away:get()
	local held = splits.new_draft:get()
	local out: { string } = {}
	for _, key in chat_shared.new_drafts() do
		if key ~= held and (not away[key] or (home and key == active)) then
			table.insert(out, key)
		end
	end
	if home and not table.find(out, active) then
		table.insert(out, active)
		table.sort(out, chat_shared.new_before)
	end
	return out
end)
M.drafts = drafts
local strip = ui.computed(function(): { string }
	local out = table.clone(shown:get())
	for _, key in drafts:get() do
		table.insert(out, tab_of(key))
	end
	return out
end)
local rest = ui.computed(function(): { string }
	local out: { string } = {}
	for _, key in strip:get() do
		if not splits.is_pinned(key) then
			table.insert(out, key)
		end
	end
	return out
end)
ui.effect(function()
	if route.chat:get().name ~= "home" then
		return
	end
	local key = route.draft:get()
	local away = draft_put_away:peek()
	if away[key] then
		local left = table.clone(away)
		left[key] = nil
		draft_put_away:set(left)
	end
end)

local function selected_key(): string?
	local name = route.current:get().name
	if name == "session" or (name == "home" and splits.focused:get() == splits.NEW) then
		return splits.current_key()
	end
	return if name == "home" then tab_of(route.draft:get()) else nil
end

type Drag = { key: string, w: number, order: { string }, grab: number?, out: boolean }
local drag = ui.state("shell_session_tab_drag", nil :: Drag?)
local rider_x = ui.state("shell_session_tab_rider", 0)
local slot_w = ui.state("shell_session_tab_slot", 0)
-- (The rider isn't hovered: the pointer's its own.)
local rider_hover = ui.state("shell_session_tab_rider_hover", false)
-- A pin pulled down past the bar (`tear`), let go there to unpin; `pull`, how far it follows the pointer.
local tear = ui.state("shell_session_tab_tear", false)
local pull = ui.state("shell_session_tab_pull", 0)
local landed = false
-- (Frozen for a drag, or the strip would shrink as the slot closes.)
local tab_w = ui.state("shell_session_tab_w", TAB_MAX)
local SHADE_PARAMS = { "layerParam0", "layerParam1", "layerParam2", "layerParam3", "layerParam4", "layerParam5", "layerParam6", "layerParam7", "layerParam8", "layerParam9" }
local PAD = 8
-- (A dragged tab carries its own fill, so the card rises into none.)
local carved = ui.computed(function(): string?
	local key = selected_key()
	local d = drag:get()
	return if key and not (d and d.key == key) then key else nil
end)

local pins = ui.computed(function(): number
	local n = 0
	for _, key in shown:get() do
		if splits.is_pinned(key) then
			n += 1
		end
	end
	return n
end)
ui.effect(function()
	top_bar.pins:set(pins:get())
end)
-- (Pinned or unpinned here, not on another device: its icon comes in, or its tab's words drop from the tray.)
local coming: { [string]: boolean }, dropping: { [string]: boolean } = {}, {}
local function pin(id: string, on: boolean)
	if splits.is_pinned(id) == on or (on and not splits.can_pin(id)) then
		return
	end
	(if on then coming else dropping)[id] = true
	splits.pin(id, on)
end

-- (Only a tab with a New chat in its split shows its chats one by one: other splits keep their stacked tiles.)
local function new_in(key: string): boolean
	return table.find(splits.panes(key), splits.NEW) ~= nil
end
local function parts_of(key: string): number
	return if new_in(key) then #splits.panes(key) else 1
end
-- The lead whose delegates share this tab.
local function group_of(key: string): string?
	if new_in(key) then
		return nil
	end
	for _, id in splits.panes(key) do
		local lead = delegates.group(id)
		if lead then
			return lead
		end
	end
	return nil
end
local function full_w(key: string, w: number): number
	return w * parts_of(key) + (if group_of(key) then Group.COUNT_W else 0)
end
local function managed(key: string): boolean
	if takeover.holder:get() == nil then
		return false
	end
	local set = takeover.managed:get()
	local panes = splits.panes(key)
	for _, id in panes do
		if not set[delegates.group(id) or id] then
			return false
		end
	end
	return #panes > 0
end
local function folded(key: string): boolean
	if not managed(key) or splits.is_pinned(key) or key == splits.current_key() then
		return false
	end
	for _, id in splits.panes(key) do
		if takeover.has_draft(id) then
			return false
		end
	end
	return true
end
local function loose_w(key: string): number
	return if folded(key) then KEY_W else full_w(key, tab_w:get())
end
local function width_of(key: string): number
	return if splits.is_pinned(key) then PinTile.W else loose_w(key)
end
local function joined(key: string, step: number): boolean
	local list = shown:get()
	local at = table.find(list, key)
	local next_key = if at then list[at + step] else nil
	return next_key ~= nil and folded(key) and folded(next_key)
end
local function outline_box(props: { [any]: any }): Node
	props.absolute = true
	props.top = 0
	props.h = TAB_H
	props.left = props.left or 0
	props.right = props.right or 0
	props.pointer_events = "none"
	props.border = 1
	props.border_color = function(): string
		return frame.row_token("outline")
	end
	return ui.div(props)
end

local function stack_of(key: string): { string }
	local peers = splits.panes(key)
	local out: { string } = {}
	for _, r in recent:get() do
		if #out < STACK and table.find(peers, r) and chat_of(r) then
			table.insert(out, r)
		end
	end
	for _, peer in peers do
		if #out < STACK and not table.find(out, peer) and chat_of(peer) then
			table.insert(out, peer)
		end
	end
	return out
end

local function tab_state(key: string): string?
	local lead = group_of(key)
	if lead and #splits.panes(key) == 1 then
		return Group.pressing(lead, chat_of)
	end
	local best: string? = nil
	for _, id in splits.panes(key) do
		local c = chat_of(id)
		local kind = if c then c.status else nil
		if kind and SessionRow.URGENCY[kind] and (not best or SessionRow.URGENCY[kind] < SessionRow.URGENCY[best]) then
			best = kind
		end
	end
	return best
end

local function face(key: string): string
	local first = stack_of(key)[1]
	if first then
		return first
	end
	for _, id in splits.panes(key) do
		if id ~= splits.NEW then
			return id
		end
	end
	return key
end
M.face = face

local function carried(payload: any): string?
	if type(payload) ~= "table" or payload.session_tab then
		return nil
	end
	return splits.dragged(payload)
end

ui.effect(function()
	local s = route.session:get()
	if not s then
		return
	end
	local was = recent:peek()
	if was[1] ~= s.id then
		local now = { s.id }
		for _, r in was do
			if r ~= s.id and #now < 64 then
				table.insert(now, r)
			end
		end
		recent:set(now)
	end
end)

local function neighbour(key: string): string?
	local list = strip:peek()
	local at = table.find(list, key)
	if not at then
		return nil
	end
	return list[at + 1] or list[at - 1]
end

local function go_to(key: string?)
	local draft = draft_in(key)
	if draft then
		route.open_draft(draft)
	elseif not key then
		route.new_chat()
	else
		route.open_session(face(key))
	end
end

local function close(key: string)
	if splits.is_pinned(key) then
		return
	end
	local was_showing = route.current:peek().name == "session" and splits.current_key() == key
	local next_key = if was_showing then neighbour(key) else nil
	splits.close_tabs({ key })
	if was_showing then
		go_to(next_key)
	end
end

-- A draft written in is put away (its sidebar row stays); an empty one just goes.
local function close_draft(key: string)
	local showing = route.current:peek().name == "home" and route.draft:peek() == key
	local next_tab = if showing then neighbour(tab_of(key)) else nil
	if showing and not next_tab then
		return
	end
	if chat_shared.has_words(key) then
		local away = table.clone(draft_put_away:peek())
		away[key] = true
		draft_put_away:set(away)
	end
	if next_tab then
		go_to(next_tab)
	end
end

local function discard_draft(key: string)
	chat_shared.discard_draft_of(key)
	if draft_put_away:peek()[key] then
		local away = table.clone(draft_put_away:peek())
		away[key] = nil
		draft_put_away:set(away)
	end
end

function M.carried_in_strip(): boolean
	local d = drag:get()
	return d ~= nil and not d.out
end

function M.close_showing(): boolean
	local name = route.current:peek().name
	if name == "home" and splits.focused:peek() == splits.NEW then
		splits.close(splits.NEW)
		return true
	elseif name == "home" then
		close_draft(route.draft:peek())
		return true
	end
	local key = splits.current_key()
	if name ~= "session" or not key then
		return false
	end
	close(key)
	return true
end

local function close_many(list: { string }, keep: string)
	if #list == 0 then
		return
	end
	local was_showing = route.current:peek().name == "session" and table.find(list, splits.current_key() or "") ~= nil
	splits.close_tabs(list)
	if was_showing then
		go_to(keep)
	end
end

local function others(id: string, side: string?): { string }
	local list = shown:peek()
	local me = table.find(list, id) or 0
	local out: { string } = {}
	for i, other in list do
		if other ~= id and not splits.is_pinned(other) and (side == nil or (side == "left" and i < me) or (side == "right" and i > me)) then
			table.insert(out, other)
		end
	end
	return out
end

local function idle_tabs(): { string }
	local showing = selected_key()
	local out: { string } = {}
	for _, key in shown:peek() do
		local panes = splits.panes(key)
		local c = rows:peek()[panes[1] or ""]
		local lead = group_of(key)
		local at_rest = if lead then Group.at_rest(lead, chat_of) else c ~= nil and (c.status == nil or c.status == "done")
		if key ~= showing and #panes == 1 and at_rest and not splits.is_pinned(key) then
			table.insert(out, key)
		end
	end
	return out
end

local tile_enter = { opacity = { 0, 1 }, scale = { 0.6, 1 }, duration = 220, ease = "outBack(1.6)" }
local tile_exit = { opacity = 0, scale = 0.6, duration = 120, ease = "inQuad" }

local function pane_tile(id: string, place: number): Node
	return ui.presence(function(): string
		local chat = stack_of(id)[place]
		if not chat then
			return ""
		end
		return if project_of(chat_of(chat)) then chat else `{chat}\0loose`
	end, function(which: string): Node
		local chat = string.match(which, "^[^%z]*") or ""
		if which ~= chat then
			return ds.Tile { size = TILE, inside = ds.Icon { name = "side-chat", size = 14 } }
		end
		local function now(): any
			return project_of(chat_of(chat))
		end
		return ds.Tile {
			size = TILE,
			label = function(): string?
				local p = now()
				return if p then p.name else "Chat"
			end,
			hue = function(): string?
				local p = now()
				return if p then look.of(p).hue else nil
			end,
			src = function(): string?
				local p = now()
				return if p then look.of(p).src else nil
			end,
			emoji = function(): string?
				local p = now()
				return if p then look.of(p).emoji else nil
			end,
			project = function(): string?
				local p = now()
				return if p then p.id else nil
			end,
		}
	end, { w = TILE, h = TILE, shrink = 0, enter = tile_enter, exit = tile_exit })
end

local function tile(id: string): Node
	local function count(): number
		return #stack_of(id)
	end
	local function stacked(): boolean
		return count() >= 2
	end
	local function place(at: number): Node
		local fan = FAN[at]
		return ui.div {
			id = `session-tab-{id}-tile-{at}`,
			absolute = true,
			top = 0,
			left = fan.x,
			w = TILE,
			h = TILE,
			rounded = "$radius.sm",
			rotate = motion.tween(ui.computed(function(): number
				return if stacked() then fan.turn else 0
			end), SLIDE),
			bg = function(): string
				return if stacked() then "$zeron.menu.solid" else "#00000000"
			end,
			shadow = function(): any
				return if stacked() and at == 1 then "$shadow.sm" else false
			end,
			pane_tile(id, at),
		}
	end
	local shown_places: { any } = {
		relative = true,
		shrink = 0,
		h = TILE,
		w = motion.tween(ui.computed(function(): number
			return TILE + FAN[math.clamp(count(), 1, STACK)].x
		end), SLIDE),
	}
	for at = STACK, 2, -1 do
		table.insert(shown_places, ui.show(function(): boolean
			return count() >= at
		end, place(at)))
	end
	table.insert(shown_places, place(1))
	return ui.div(shown_places)
end

local function own(c: any): any
	if not c or not (c.agent or c.mark or c.harness) then
		return nil
	end
	return { mark = c.mark or c.agent or harness_mark(c.harness), agent = c.agent, harness = c.harness, agent_icon = c.agent_icon }
end

local function own_of(id: string): any
	return own(chat_of(face(id)))
end

local function always(): boolean
	return true
end

-- Model maker first, as the roster marks its agents.
local function chat_mark(get: () -> any, size: number?): Node
	return SessionRow.mark(function(): any
		local c = get() or {}
		return { agent = c.mark, harness = c.harness, agent_icon = c.agent_icon }
	end, always, size)
end

local function own_mark(id: string, size: number?): Node
	local function bot(): any
		local c = chat_of(face(id))
		return if c then bots.of_chat(c.id) else nil
	end
	local px = size or 14
	return ui.presence(function(): string
		local b = bot()
		return if b then b.id else ""
	end, function(owner: string): Node
		if owner == "" then
			return chat_mark(function(): any
				return own_of(id)
			end, size)
		end
		return bot_avatar.Avatar {
			size = px,
			look = function(): any
				local b = bot()
				return if b then b.avatar else {}
			end,
		}
	end, { shrink = 0 })
end

local function part_title(pane: string): string
	if pane == splits.NEW then
		return ui.t("shell.palette.new_chat"):get()
	end
	local c = chat_of(pane)
	return if c then c.title else ""
end

local function title(id: string): string
	return part_title(face(id))
end

local function lead(id: string): Node
	return ui.presence(function(): string
		if #stack_of(id) >= 2 then
			return "stack"
		end
		return tab_state(id) or (if takeover.holder:get() == face(id) then "holder" else "mark")
	end, function(which: string): Node
		if which == "stack" then
			return tile(id)
		elseif which == "mark" then
			return own_mark(id)
		elseif which == "holder" then
			return ui.div { id = `session-tab-{id}-holder`, ds.Icon { name = "zeron-logo", size = MARK } }
		end
		return ui.div { id = `session-tab-{id}-state`, SessionRow.state(which :: any, chat_of(face(id))) }
	end, {
		shrink = 0,
		-- (Stacked, as wide as its fan: the title starts after it, not under it.)
		w = function(): number
			local n = #stack_of(id)
			return if n >= 2 then TILE + FAN[math.clamp(n, 1, STACK)].x else 16
		end,
		h = 16,
		items = "center",
		justify = "center",
	})
end

local function pen(shows: () -> boolean): Node
	return ui.show(shows, ui.div { shrink = 0, color = "$warning", ds.Icon { name = "pen", size = 13 } })
end

local function close_button(on_click: () -> ()): Node
	return ds.IconButton {
		label = ui.t("shell.tabs.close"),
		tooltip = false,
		size = "sm",
		tone = "quiet",
		w = SLOT,
		h = SLOT,
		rounded = "$radius.sm",
		on_click = on_click,
		ds.Icon { name = "close", size = 14 },
	}
end

local function group_host(key: () -> string): Group.Host
	return {
		lead = function(): string?
			return group_of(key())
		end,
		chat = chat_of,
		mark = function(chat: string): Node
			return chat_mark(function(): any
				return own(chat_of(chat))
			end)
		end,
	}
end
local function group_count(id: string): Node
	return ui.show(function(): boolean
		return group_of(id) ~= nil
	end, function(): Node
		return Group.Count(id, group_host(function(): string
			return id
		end))
	end)
end

local function corner(id: string, hovered: any): Node
	return ui.show(function(): boolean
		return hovered:get() or #splits.panes(id) >= 2
	end, ui.row {
		w = SLOT,
		h = SLOT,
		shrink = 0,
		items = "center",
		justify = "center",
		ui.presence(function(): string
			local state = if #splits.panes(id) >= 2 then tab_state(id) or "" else ""
			if hovered:get() then
				return if new_in(id) then "" else "close"
			end
			return state
		end, function(which: string): Node
			if which == "" then
				return ui.div {}
			elseif which == "close" then
				return close_button(function()
					close(id)
				end)
			end
			return ui.div { id = `session-tab-{id}-state`, SessionRow.state(which :: any, chat_of(face(id))) }
		end, { shrink = 0 }),
	})
end

-- A chat on another device: that device's glyph in its hue, after the title.
local function device_badge(id: string): Node
	return ui.presence(function(): string
		local panes = splits.panes(id)
		local c = if #panes == 1 then chat_of(panes[1]) else nil
		local look = if c then sessions.device_look(c.device) else nil
		return if look then `{c.device}|{look.offline}` else ""
	end, function(key: string): Node
		local look = if key ~= "" then sessions.device_look(string.match(key, "^(.*)|") :: string) else nil
		if not look then
			return ui.div {}
		end
		local tip = ds.Locale.s(if look.offline then "ds.device.on_offline" else "ds.device.on", { name = look.name })
		return ui.div {
			id = `session-tab-{id}-device`,
			shrink = 0,
			ml = ui.raw(6, "Zeron's tab's gaps"),
			tooltip = tip,
			label = tip,
			ds.DeviceMark.Glyph { look = look },
		}
	end, { shrink = 0 })
end

local function new_chat_mark(): Node
	return ui.presence(function(): string
		local m = require("@app/screens/chat/store").new_chat_model(nil)
		return (if m then harness_mark(m.harness) else nil) or ""
	end, function(name: string): Node
		if name == "" then
			return ds.Icon { name = "side-chat", size = 14 }
		end
		return SessionRow.mark(function(): any
			return { agent = name }
		end, always)
	end, { shrink = 0, w = 16, h = 16, items = "center", justify = "center" })
end

local function pane_mark(pane: string): Node
	return ui.presence(function(): string
		local c = chat_of(pane)
		return if c and SessionRow.URGENCY[c.status or ""] then c.status else "mark"
	end, function(which: string): Node
		if which == "mark" then
			return chat_mark(function(): any
				return own(chat_of(pane))
			end)
		end
		return SessionRow.state(which :: any, chat_of(pane))
	end, { shrink = 0, w = 16, h = 16, items = "center", justify = "center" })
end

local function part(key: string, pane: string, hovered: any, active: () -> boolean): Node
	return ui.row {
		id = `session-tab-{key}-part-{pane}`,
		grow = 1,
		basis = 0,
		min_w = 0,
		h_full = true,
		items = "center",
		gap = ui.raw(6, "Zeron's tab's gaps"),
		ui.show(function(): boolean
			return splits.panes(key)[1] ~= pane
		end, ui.div {
			shrink = 0,
			w = 1,
			h = 12,
			mr = ui.raw(2, "the rule between a split's parts"),
			bg = function(): string
				return frame.row_token("rule")
			end,
		}),
		if pane == splits.NEW then new_chat_mark() else pane_mark(pane),
		ds.FadeText {
			function(): string
				return part_title(pane)
			end,
			grow = 1,
			min_w = 0,
			text_size = TITLE_SIZE,
			color = function(): string
				if not active() then
					return frame.strip_token("ink")
				end
				return if splits.focused:get() == pane then "$text.primary" else "$text.secondary"
			end,
		},
		ui.row {
			w = SLOT,
			h = SLOT,
			shrink = 0,
			items = "center",
			justify = "center",
			ui.show(function(): boolean
				return hovered:get() or active()
			end, ds.IconButton {
				id = `session-tab-{key}-close-{pane}`,
				label = ui.t("shell.tabs.close_part", { title = function(): string
					return part_title(pane)
				end }),
				tooltip = false,
				size = "sm",
				tone = "quiet",
				w = SLOT,
				h = SLOT,
				rounded = "$radius.sm",
				on_click = function()
					splits.close(pane)
				end,
				ds.Icon { name = "close", size = 14 },
			}),
		},
	}
end

local function face_row(id: string, hovered: any, active: () -> boolean): { any }
	local function split(): boolean
		return new_in(id)
	end
	local panes = ui.computed(function(): { string }
		return splits.panes(id)
	end)
	return {
		ui.show(function(): boolean
			return not split()
		end, lead(id)),
		pen(function(): boolean
			return #splits.panes(id) == 1 and chat_shared.draft_of(face(id)).text ~= ""
		end),
		ui.show(split, ui.row {
			grow = 1,
			min_w = 0,
			h_full = true,
			items = "center",
			ui.each(panes, function(pane: string): Node
				return part(id, pane, hovered, active)
			end, {
				key = function(pane: string): string
					return pane
				end,
				direction = "row",
				grow = 1,
				min_w = 0,
				h_full = true,
				items = "center",
			}),
		}),
		-- (Together: an empty badge would take a gap from the title.)
		ui.show(function(): boolean
			return not split()
		end, ui.row {
			grow = 1,
			min_w = 0,
			items = "center",
			ds.FadeText {
				function(): string
					return title(id)
				end,
				grow = 1,
				min_w = 0,
				text_size = TITLE_SIZE,
			},
			device_badge(id),
		}),
		-- (Before the count, which stays where the pointer is.)
		corner(id, hovered),
		group_count(id),
	}
end

local hover_key = ui.state("shell_session_tab_hover", nil :: string?)
-- The tab pressed since the pointer came to it: its card is gone. (An interactive one would stay, and a tab pulled down over its own card is over that, not the strip.)
local pressed = ui.state("shell_session_tab_pressed", nil :: string?)
local function hover(key: string, inside: boolean)
	if inside then
		hover_key:set(key)
		pressed:set(nil)
	elseif hover_key:peek() == key then
		hover_key:set(nil)
	end
end

local function tab_box(props: { [any]: any }, active: () -> boolean, washed: () -> boolean): { [any]: any }
	props.h = TAB_H
	props.shrink = 0
	props.relative = true
	props.pl = props.pl or ui.raw(8, "a tab's start")
	props.pr = props.pr or ui.raw(4, "a tab's end")
	props.gap = ui.raw(8, "Zeron's tab's gaps")
	props.items = "center"
	props.cursor = "pointer"
	props.rounded = TAB_RADIUS
	props.color = function(): string
		return if active() then "$text.primary" else frame.strip_token("ink")
	end
	table.insert(props, 1, ui.div {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		rounded = TAB_RADIUS,
		border = 1,
		bg = function(): string
			return frame.row_token(if active() then "selected" else "hover")
		end,
		border_color = function(): string
			return if active() then frame.row_token("rim") else "#00000000"
		end,
		opacity = ui.tween(ui.computed(function(): number
			return if (washed() and not active()) or (active() and carved:get() == nil) then 1 else 0
		end), { duration = math.max(motion.ms(120), 1), ease = "out(3)" }),
	})
	return props
end

-- (The first word whole, clipped by width: a byte cut would split a character.)
local function first_word(id: string): string
	return string.match(title(id), "^%s*(%S+)") or ""
end

local function state_word(id: string): string?
	local kind = tab_state(id)
	return if kind and status.KINDS[kind :: status.Kind] then status.KINDS[kind :: status.Kind].long else nil
end

local function group_row(id: string, el: any): Node
	return ui.show(function(): boolean
		return group_of(id) ~= nil
	end, ui.column {
		w_full = true,
		gap = 0,
		Menu.Rule {},
		Menu.Row {
			id = `session-tab-{id}-group-open`,
			icon = "lucide-list-tree",
			label = function(): string
				return ui.t("shell.tabs.group.count", { n = #Group.members(group_of(id)) }):get()
			end,
			on_click = function()
				Group.show(id, el:peek())
			end,
		},
	})
end

-- What the pointer resting on a folded tab shows: its chat's title and state.
local function tile_card(id: string, el: any): Node
	return HoverCard.Card {
		id = `session-tab-{id}-card`,
		p = "$space.1",
		gap = 0,
		min_w = ui.raw(128, "a tile's card"),
		ui.row {
			px = "$space.2",
			py = "$space.1",
			gap = "$space.2",
			items = "baseline",
			ui.text { function(): string
				return title(id)
			end, literal = true, color = "$text.primary" },
			ui.text {
				function(): string
					return state_word(id) or ""
				end,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
			},
		},
		group_row(id, el),
	}
end

local function done_action(id: string): { settled: boolean, chat: string }?
	local panes = splits.panes(id)
	local chat = if #panes == 1 and not group_of(id) then chat_of(panes[1]) else nil
	return if chat then { settled = require("@app/screens/shell/sidebar").is_settled(chat), chat = chat.id } else nil
end

local function card_button(props: { id: string, icon: any, label: () -> string, disabled: (() -> boolean)?, on_click: () -> () }): Node
	return ui.button {
		id = props.id,
		label = props.label,
		grow = 1,
		basis = 0,
		h = CARD_BUTTON,
		items = "center",
		justify = "center",
		rounded = "$zeron.corner.7",
		bg = "$hover",
		color = "$text.secondary",
		hover = { bg = "$pressed", color = "$text.primary" },
		-- (Named: the root's disabled look would leave it as bright as the rest.)
		disabled = props.disabled,
		opacity = function(): number
			return if props.disabled and props.disabled() then 0.4 else 1
		end,
		cursor = "pointer",
		on_click = props.on_click,
		ds.Icon { name = props.icon, size = 15 },
	}
end

-- What the pointer resting on a pin shows: its chat's title, whose it is and its state, then Unpin, Open beside and Mark done.
local function pin_card(id: string, el: any): Node
	local function beside(): string?
		local focused = splits.focused:get()
		local _ = splits.members:get()
		return if focused and focused ~= face(id) and splits.can_take(face(id)) then focused else nil
	end
	return HoverCard.Card {
		id = `session-tab-{id}-card`,
		px = "$space.2",
		pt = "$space.3",
		pb = "$space.2",
		gap = 0,
		min_w = ui.raw(198, "a pin's card"),
		max_w = ui.raw(320, "a pin's card"),
		ui.row {
			px = ui.raw(6, "a pin's card's words"),
			gap = ui.raw(9, "a pin's card's words"),
			items = "center",
			own_mark(id, PinTile.MARK),
			ds.FadeText {
				function(): string
					return title(id)
				end,
				grow = 1,
				min_w = 0,
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
		},
		ui.text {
			function(): string
				local c = chat_of(face(id))
				local words: { string } = {}
				if c and c.harness then
					table.insert(words, Threads.harness_name(c.harness))
				end
				local project = project_of(c)
				if project then
					table.insert(words, project.name)
				end
				local state = state_word(id)
				if state then
					table.insert(words, state)
				end
				return table.concat(words, " · ")
			end,
			literal = true,
			truncate = true,
			mt = "$space.1",
			px = ui.raw(6, "a pin's card's words"),
			text_size = "$font.size.xs",
			color = "$text.secondary",
		},
		group_row(id, el),
		ui.row {
			mt = ui.raw(10, "a pin's card's buttons"),
			gap = ui.raw(6, "a pin's card's buttons"),
			card_button {
				id = `session-tab-{id}-unpin`,
				icon = "unpin",
				label = function(): string
					return ui.t("shell.tabs.unpin"):get()
				end,
				on_click = function()
					pin(id, false)
				end,
			},
			card_button {
				id = `session-tab-{id}-beside`,
				icon = "split-columns",
				label = function(): string
					return ds.Locale.s("ds.mention.open_beside")
				end,
				disabled = function(): boolean
					return beside() == nil
				end,
				on_click = function()
					local focused = beside()
					if focused then
						splits.drop(face(id), focused, "right", true)
					end
				end,
			},
			card_button {
				id = `session-tab-{id}-done`,
				icon = function(): string
					local act = done_action(id)
					return if act and act.settled then "lucide-undo-2" else "lucide-circle-check"
				end,
				label = function(): string
					local act = done_action(id)
					return ui.t(if act and act.settled then "ds.sidebar.not_done" else "ds.sidebar.mark_done"):get()
				end,
				disabled = function(): boolean
					return done_action(id) == nil
				end,
				on_click = function()
					local act = done_action(id)
					if act then
						require("@app/screens/shell/sidebar").settle({ act.chat }, not act.settled)
					end
				end,
			},
		},
	}
end

local function tile_marks(id: string): Node
	if #splits.panes(id) < 2 then
		return own_mark(id, KEY_MARK)
	end
	local marks: { [any]: any } = { gap = ui.raw(2, "a folded split's marks"), items = "center" }
	for at = 1, 2 do
		table.insert(marks, chat_mark(function(): any
			local pane = stack_of(id)[at]
			return if pane then own(chat_of(pane)) else nil
		end, MARK))
	end
	return ui.row(marks)
end

-- A tab folded away by a takeover, a key: its mark (or the state beside it) over its title's first word.
local function tile_face(id: string): Node
	return ui.column {
		id = `session-tab-{id}-tile`,
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		items = "center",
		justify = "center",
		gap = ui.raw(2, "a key's mark over its word"),
		ui.div {
			relative = true,
			w = KEY_W,
			h = KEY_MARK,
			shrink = 0,
			ui.presence(function(): string
				local state = tab_state(id)
				local which = if state == "waiting" then "working" else state or ""
				if which ~= "" and which ~= "working" and which ~= "connecting" and #splits.panes(id) < 2 then
					return `{which}|mark`
				end
				return which
			end, function(key: string): Node
				local which = string.match(key, "^[^|]*") or ""
				local kind = which :: status.Kind
				local beside = which ~= key
				local shown = if which == "" then tile_marks(id)
					else SessionRow.glyph(kind, chat_of(face(id)))
				if beside then
					shown = ui.row { gap = ui.raw(2, "a folded split's marks"), items = "center", own_mark(id, MARK), shown }
				end
				return ui.row {
					id = if which == "" then nil else `session-tab-{id}-state`,
					label = if which == "" then nil else function(): string
						return status.KINDS[(tab_state(id) or kind) :: status.Kind].long
					end,
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					items = "center",
					justify = "center",
					shown,
				}
			end, {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				enter = motion.transition { opacity = { 0, 1 }, scale = { 0.6, 1 }, duration = 200, ease = motion.EASE },
				exit = motion.transition { opacity = 0, scale = 0.6, duration = 200 },
			}),
		},
		ui.text {
			function(): string
				return first_word(id)
			end,
			id = `session-tab-{id}-word`,
			literal = true,
			truncate = true,
			max_w = KEY_WORD,
			text_size = KEY_TEXT,
			line_height = ui.raw(10, "a folded tab's word"),
			weight = "$font.weight.medium",
		},
	}
end

local function menu_items(id: string): { any }
	local pinned = splits.is_pinned(id)
	local items: { any } = {}
	if pinned or splits.can_pin(id) then
		table.insert(items, { label = ui.t(if pinned then "shell.tabs.unpin" else "shell.tabs.pin"):get(), icon = if pinned then "unpin" else "pin", on_select = function()
			pin(id, not pinned)
		end })
	end
	local act = done_action(id)
	if act then
		table.insert(items, { label = ui.t(if act.settled then "ds.sidebar.not_done" else "ds.sidebar.mark_done"):get(), icon = if act.settled then "lucide-undo-2" else "lucide-circle-check", on_select = function()
			require("@app/screens/shell/sidebar").settle({ act.chat }, not act.settled)
		end })
	end
	if #items > 0 then
		table.insert(items, { separator = true })
	end
	if not pinned then
		table.insert(items, { label = ui.t("shell.tabs.close"):get(), icon = "close-thin", on_select = function()
			close(id)
		end })
	end
	if #others(id) > 0 then
		table.insert(items, { label = ui.t("shell.tabs.close_others"):get(), on_select = function()
			close_many(others(id), id)
		end })
	end
	if #others(id, "right") > 0 then
		table.insert(items, { label = ui.t("shell.tabs.close_right"):get(), on_select = function()
			close_many(others(id, "right"), id)
		end })
	end
	if #others(id, "left") > 0 then
		table.insert(items, { label = ui.t("shell.tabs.close_left"):get(), on_select = function()
			close_many(others(id, "left"), id)
		end })
	end
	local idle = idle_tabs()
	if #idle > 0 then
		table.insert(items, { label = ui.t("shell.tabs.close_idle"):get(), shortcut = tostring(#idle), on_select = function()
			close_many(idle, id)
		end })
	end
	return items
end

type Lift = { x: number, y: number, gx: number, gy: number, top: number, w: number }
local function lifted_card(id: string, at: State<Lift?>, t: State<number>): Node
	local function lerp(a: number, b: number): number
		return a + (b - a) * t:get()
	end
	local function line(part: number): Node
		return ui.div { h = 4, w = `{part * 100}%`, rounded = ui.raw(2, "Zeron's skeleton line"), bg = "$hover" }
	end
	return ui.column {
		absolute = true,
		left = function(): number
			local a = at:get()
			return ui.raw(if a then lerp(0, a.gx - THUMB_W / 2) else 0, "Zeron's lifted tab")
		end,
		top = function(): number
			local a = at:get()
			return ui.raw(if a then lerp(a.top - (a.y - a.gy), a.gy - 12) else 0, "Zeron's lifted tab")
		end,
		w = function(): number
			local a = at:get()
			return ui.raw(lerp(if a then a.w else THUMB_W, THUMB_W), "Zeron's lifted tab")
		end,
		h = function(): number
			return ui.raw(lerp(TAB_H, THUMB_H), "Zeron's lifted tab")
		end,
		opacity = t,
		overflow = "hidden",
		rounded = ds.look.corner(function(): any
			return ui.raw(lerp(8, 10), "Zeron's lifted tab")
		end),
		bg = "$surface.raised",
		border = 1,
		border_color = "$border.strong",
		shadow = "$shadow.lg",
		px = ui.raw(10, "Zeron's card's sides"),
		ui.row {
			h = function(): number
				return ui.raw(lerp(TAB_H - 2, 24), "Zeron's lifted tab")
			end,
			shrink = 0,
			gap = "$space.2",
			items = "center",
			color = "$text.primary",
			own_mark(id, 14),
			ds.FadeText {
				title(id),
				grow = 1,
				min_w = 0,
				text_size = function(): number
					return ui.raw(lerp(12, 10), "Zeron's lifted tab title")
				end,
			},
		},
		ui.column { gap = ui.raw(6, "Zeron's lines' gap"), opacity = t, line(0.9), line(0.7), line(0.82), line(0.5) },
	}
end

local function leave_strip()
	local d = drag:peek()
	if not d or d.out then
		return
	end
	local again = table.clone(d)
	again.out = true
	drag:set(again)
	anime.animate(slot_w, { value = 0, duration = motion.DRAG_SLIDE.duration, ease = motion.DRAG_SLIDE.ease })
end

-- A pin pulled down over the sidebar, where there's no page to split: it hangs from its tray, let go it's unpinned.
local function ride(d: Drag, left: number)
	if d.out then
		local again = table.clone(d)
		again.out = false
		drag:set(again)
		anime.animate(slot_w, { value = d.w, duration = motion.DRAG_SLIDE.duration, ease = motion.DRAG_SLIDE.ease })
	end
	rider_x:set(math.clamp(left - top_bar.tray_x(), -6, (pins:peek() - 1) * PIN_PITCH + 6))
end

local function slot_left(at: number): number
	local x = PAD
	local list = rest:get()
	for i = 1, at - 1 do
		x += width_of(list[i] or "") + TAB_GAP
	end
	return x
end

-- (Nil for a bot's chat: its face is its own.)
local function pin_agent(id: string): string?
	local own = own_of(id)
	return if own and not bots.of_chat(face(id)) then own.mark else nil
end

local function carried_now(id: string): boolean
	local d = drag:get()
	return d ~= nil and d.key == id
end

local function card_at_rest(id: string, card: Node): Node
	return ui.show(function(): boolean
		return pressed:get() ~= id
	end, card)
end

-- What lets a tab or a pin be carried: along its row to its place, a pin down to unpin, on into the page as a card.
local function carriable(id: string, own: any): { [string]: any }
	local lift_at = ui.use_state(nil :: Lift?)
	local lift_t = ui.use_state(0)
	local lifting: any, lifted = nil, false
	ui.effect(function()
		local d = drag:get()
		local out = d ~= nil and d.key == id and d.out
		if out == lifted then
			return
		end
		lifted = out
		if lifting then
			lifting:cancel()
		end
		lifting = anime.animate(lift_t, motion.params({ value = if out then 1 else 0, duration = LIFT_MORPH_MS, ease = motion.EASE_OUT }))
	end)
	return {
		on_press = function()
			pressed:set(id)
		end,
		on_drag = function(): any
			local on = table.find(splits.pinned:peek(), id) ~= nil
			local w = width_of(id)
			local list = shown:peek()
			local el = own:peek()
			local r = if el then ui.window_rect(el) else nil
			lift_at:set({ x = 0, y = 0, gx = 0, gy = 0, top = if r then r.y else 0, w = w })
			rider_x:set(if on then ((table.find(list, id) or 1) - 1) * PIN_PITCH else slot_left(table.find(rest:peek(), id) or 1))
			slot_w:set(w)
			landed = false
			drag:set({ key = id, w = w, order = list, grab = nil, out = false })
			-- (Zeron's: a tab carried into the page splits it, as a sidebar row does.)
			splits.dragging:set(true)
			splits.carried:set(face(id))
			return { session_tab = id, session = face(id), pin = if on then true else nil }
		end,
		drag_preview = function(): Node
			local a = lift_at:peek()
			return ui.div {
				w = if a then a.w else THUMB_W,
				h = TAB_H,
				lifted_card(id, lift_at, lift_t),
			}
		end,
		drag_preview_in_window = true,
		on_drag_move = function(_: any, e: any)
			local a = lift_at:peek()
			if a then
				lift_at:set({ x = e.x, y = e.y, gx = e.grab_x, gy = e.grab_y, top = a.top, w = a.w })
			end
			local d = drag:peek()
			local aside = d ~= nil and splits.is_pinned(id) and e.x < art.card_left:peek()
			-- (Past the strip before its band shows to hear it go.)
			if e.y > ds.TitleBar.middle() + BAR / 2 + LIFT then
				if aside then
					ride(d :: Drag, e.x - e.grab_x)
				else
					leave_strip()
				end
			end
			d = drag:peek()
			local pulled = d ~= nil and not d.out and splits.is_pinned(id)
			local now = lift_at:peek()
			pull:set(if pulled and now then math.clamp(e.y - (now.top + e.grab_y), 0, BAR / 2 + LIFT) else 0)
			tear:set(pulled and e.y > ds.TitleBar.middle() + BAR / 2)
		end,
		on_drag_end = function()
			local d = drag:peek()
			local torn = tear:peek()
			tear:set(false)
			pull:set(0)
			drag:set(nil)
			splits.dragging:set(false)
			splits.carried:set("")
			if d and not landed then
				splits.set_order(d.order)
			end
			-- (Not `d.out`: the band hears the pointer leave as it lets go. `tear` went off on the way out.)
			if d and torn then
				pin(d.key, false)
			end
		end,
	}
end

local Tab = ui.component(function(props: { chat: string, motion: TabStrip.Motion }): Node
	local id = props.chat
	local hovered = ui.use_state(false)
	local held = ui.use_state(false)
	local own = ui.ref()
	local function active(): boolean
		return selected_key() == id
	end
	local function riding(): boolean
		return carried_now(id)
	end
	local fall = ui.use_state(0)
	if dropping[id] then
		dropping[id] = nil
		if not motion.reduced_now() then
			fall:set(-FALL)
			anime.animate(fall, { value = 0, duration = top_bar.TRAY_SLIDE.duration, ease = top_bar.TRAY_SLIDE.ease })
		end
	end
	local fold_t = ui.use_state(if folded(id) then 1 else 0)
	local folding: any, tiled = nil, fold_t:peek() == 1
	local wide = full_w(id, tab_w:peek())
	ui.effect(function()
		local on = folded(id)
		if on == tiled then
			return
		end
		tiled = on
		wide = full_w(id, tab_w:peek())
		if folding then
			folding:cancel()
		end
		folding = anime.animate(fold_t, motion.params({ value = if on then 1 else 0, duration = FOLD_MS, ease = motion.EASE_OUT }))
	end)
	local function fold(from: number, to: number): number
		return from + (to - from) * fold_t:get()
	end
	local row: { [any]: any } = tab_box({
		id = `session-tab-{id}`,
		ref = own,
		role = "tab",
		label = function(): string
			return title(id)
		end,
		selected = active,
		w = function(): number
			if riding() then
				return slot_w:get()
			end
			return fold(if folded(id) then wide else full_w(id, tab_w:get()), KEY_W)
		end,
		opacity = function(): number
			return if riding() then 0 else 1
		end,
		overflow = function(): string
			local t = fold_t:get()
			return if riding() or (t > 0 and t < 1) then "hidden" else "visible"
		end,
		on_hover = function(inside: boolean)
			hovered:set(inside)
			hover(id, inside)
		end,
		on_click = function()
			route.open_session(face(id))
		end,
		on_aux_click = function(e: any)
			if e.button == "middle" then
				close(id)
			end
		end,
		on_drag_over = function(payload: any)
			if type(payload) == "table" and payload.session_tab then
				return
			end
			local chat = carried(payload)
			if chat then
				local can = splits.can_join(chat, id)
				if held:peek() ~= can then
					held:set(can)
				end
			end
		end,
		on_drag_leave = function()
			held:set(false)
		end,
		on_drop = function(payload: any)
			held:set(false)
			local chat = carried(payload)
			if chat then
				splits.join_tab(chat, id)
			end
		end,
		on_drag_spring = function(payload: any): boolean
			local chat = carried(payload)
			if not chat or payload.split_pane or not held:peek() or active() then
				return false
			end
			route.open_session(face(id))
			return true
		end,
	}, active, function(): boolean
		return hovered:get() or held:get()
	end)
	for name, prop in carriable(id, own) do
		row[name] = prop
	end
	-- (Its slot closes to nothing: no padding left holding it open.)
	row.pl = function(): any
		return ui.raw(if riding() then 0 else fold(8, 0), "a tab's start")
	end
	row.pr = function(): any
		return ui.raw(if riding() then 0 else fold(4, 0), "a tab's end")
	end
	local parts: { [any]: any } = {
		grow = 1,
		min_w = 0,
		h_full = true,
		gap = ui.raw(8, "Zeron's tab's gaps"),
		items = "center",
		opacity = function(): number
			return 1 - math.min(fold_t:get() * 2, 1)
		end,
		y = fall,
	}
	for _, part in face_row(id, hovered, active) do
		table.insert(parts, part)
	end
	table.insert(row, ui.show(function(): boolean
		return fold_t:get() < 1
	end, ui.row(parts)))
	table.insert(row, ui.show(function(): boolean
		return fold_t:get() > 0
	end, ui.div {
		absolute = true,
		tooltip = card_at_rest(id, tile_card(id, own)),
		tooltip_placement = { side = "bottom", align = "center", offset = 4 },
		tooltip_interactive = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		opacity = function(): number
			return math.clamp(fold_t:get() * 2 - 1, 0, 1)
		end,
		tile_face(id),
	}))
	return ContextMenu {
		label = ui.t("panel.tab.actions"),
		ring = "$radius.lg",
		shrink = 0,
		items = function(): { any }
			return menu_items(id)
		end,
		ui.row(props.motion.apply(row, id, function(): number
			return loose_w(id)
		end)),
		ui.show(function(): boolean
			return folded(id) and drag:get() == nil
		end, outline_box {
			id = `session-tab-{id}-outline`,
			left = function(): number
				return if joined(id, -1) then -TAB_GAP / 2 else 0
			end,
			right = function(): number
				return if joined(id, 1) then -TAB_GAP / 2 else 0
			end,
			border_sides = function(): { number }
				return { 1, if joined(id, 1) then 0 else 1, 1, if joined(id, -1) then 0 else 1 }
			end,
			rounded_tl = function(): any
				return if joined(id, -1) then 0 else TAB_RADIUS
			end,
			rounded_bl = function(): any
				return if joined(id, -1) then 0 else TAB_RADIUS
			end,
			rounded_tr = function(): any
				return if joined(id, 1) then 0 else TAB_RADIUS
			end,
			rounded_br = function(): any
				return if joined(id, 1) then 0 else TAB_RADIUS
			end,
		}),
	}
end)

local Pin = ui.component(function(props: { chat: string }): Node
	local id = props.chat
	local hovered = ui.use_state(false)
	local own = ui.ref()
	local function lit(): boolean
		return selected_key() == id
	end
	local come = ui.use_state(1)
	if coming[id] then
		coming[id] = nil
		if not motion.reduced_now() then
			come:set(0)
			anime.animate(come, { value = 1, duration = 400, delay = 70, ease = "outQuad" })
		end
	end
	local tile: { [any]: any } = {
		id = `session-tab-{id}`,
		ref = own,
		role = "tab",
		label = function(): string
			return title(id)
		end,
		selected = lit,
		w = function(): number
			return if carried_now(id) then slot_w:get() else PinTile.W
		end,
		h = PinTile.H,
		shrink = 0,
		relative = true,
		rounded = PinTile.RADIUS,
		cursor = "pointer",
		opacity = function(): number
			return if carried_now(id) then 0 else 1
		end,
		tooltip = card_at_rest(id, pin_card(id, own)),
		tooltip_placement = { side = "bottom", align = "start", offset = 8 },
		tooltip_delay = CARD_REST,
		tooltip_interactive = true,
		on_hover = function(inside: boolean)
			hovered:set(inside)
			hover(id, inside)
		end,
		on_click = function()
			route.open_session(face(id))
		end,
		ui.div {
			absolute = true,
			left = 0,
			top = 0,
			w = PinTile.W,
			h = PinTile.H,
			opacity = come,
			blur = function(): number
				return ui.raw(9 * (1 - come:get()), "a pin's icon coming in")
			end,
			scale = function(): number
				return 0.94 + 0.06 * come:get()
			end,
			PinTile.Tile {
				id = `session-tab-{id}`,
				mark = own_mark(id, PinTile.MARK),
				agent = function(): string?
					return pin_agent(id)
				end,
				state = function(): any
					return tab_state(id)
				end,
				lit = lit,
				hovered = function(): boolean
					return hovered:get()
				end,
			},
		},
	}
	for name, prop in carriable(id, own) do
		tile[name] = prop
	end
	return ContextMenu {
		label = ui.t("panel.tab.actions"),
		ring = "$radius.lg",
		shrink = 0,
		items = function(): { any }
			return menu_items(id)
		end,
		ui.div(tile),
		ui.show(function(): boolean
			return managed(id) and drag:get() == nil and not lit()
		end, outline_box { id = `session-tab-{id}-outline`, rounded = PinTile.RADIUS }),
	}
end)

-- Those tabs closed at once, chats' and drafts' (one written in put away), `keep` gone to if the one showing was among them.
local function close_tabs(tabs: { string }, keep: string)
	local showing = selected_key()
	local chats: { string } = {}
	local away = table.clone(draft_put_away:peek())
	for _, tab in tabs do
		local d = draft_in(tab)
		if not d then
			table.insert(chats, tab)
		elseif chat_shared.has_words(d) then
			away[d] = true
		end
	end
	draft_put_away:set(away)
	if #chats > 0 then
		splits.close_tabs(chats)
	end
	if showing and table.find(tabs, showing) then
		go_to(keep)
	end
end

local function draft_menu(key: string): { any }
	local tab = tab_of(key)
	local list = strip:peek()
	local at = table.find(list, tab) or 0
	local function others_of(side: string?): { string }
		local out: { string } = {}
		for i, other in list do
			if other ~= tab and not splits.is_pinned(other) and (side == nil or (side == "left" and i < at) or (side == "right" and i > at)) then
				table.insert(out, other)
			end
		end
		return out
	end
	local items: { any } = {
		{ label = ui.t("shell.tabs.close"):get(), icon = "close-thin", on_select = function()
			close_draft(key)
		end },
	}
	if #others_of(nil) > 0 then
		table.insert(items, { label = ui.t("shell.tabs.close_others"):get(), on_select = function()
			close_tabs(others_of(nil), tab)
		end })
	end
	if #others_of("right") > 0 then
		table.insert(items, { label = ui.t("shell.tabs.close_right"):get(), on_select = function()
			close_tabs(others_of("right"), tab)
		end })
	end
	if #others_of("left") > 0 then
		table.insert(items, { label = ui.t("shell.tabs.close_left"):get(), on_select = function()
			close_tabs(others_of("left"), tab)
		end })
	end
	if chat_shared.has_words(key) then
		table.insert(items, { label = ui.t("ds.sidebar.discard_draft"):get(), icon = "trash-bin-minimalistic", on_select = function()
			discard_draft(key)
		end })
	end
	return items
end

local DraftTab = ui.component(function(props: { key: string }): Node
	local key = props.key
	local tab = tab_of(key)
	local hovered = ui.use_state(false)
	local function active(): boolean
		return selected_key() == tab
	end
	local function close()
		close_draft(key)
	end
	return ContextMenu {
		label = ui.t("panel.tab.actions"),
		ring = "$radius.lg",
		shrink = 0,
		items = function(): { any }
			return draft_menu(key)
		end,
		ui.row(tab_box({
			id = if key == "" then "session-tab-draft" else `session-tab-draft-{key}`,
			role = "tab",
			label = ui.t("shell.tabs.new_session"),
			selected = active,
			w = function(): number
				return tab_w:get()
			end,
			on_hover = function(inside: boolean)
				hovered:set(inside)
				hover(tab, inside)
			end,
			on_click = function()
				route.open_draft(key)
			end,
			on_aux_click = function(e: any)
				if e.button == "middle" then
					close()
				end
			end,
			ui.div { shrink = 0, color = "$warning", ds.Icon { name = "pen", size = 13 } },
			ds.FadeText { ui.t("shell.tabs.new_session"), grow = 1, min_w = 0, text_size = TITLE_SIZE },
			ui.row {
				w = SLOT,
				h = SLOT,
				shrink = 0,
				items = "center",
				justify = "center",
				ui.show(function(): boolean
					return hovered:get() or active()
				end, close_button(close)),
			},
		}, active, function(): boolean
			return hovered:get()
		end)),
	}
end)

local MANAGED_ROWS = 10

local function asks(status: string?): boolean
	return status == "input" or status == "approval"
end

local function managed_row(id: string, done: () -> ()): Node
	local chat = splits.chat(id)
	return Menu.Row {
		id = `session-tabs-managed-{id}`,
		lead = ui.presence(function(): string
			local c = chat_of(id)
			return if c and c.status then c.status else ""
		end, function(which: string): Node
			if which == "" then
				return chat_mark(function(): any
					return own(chat_of(id))
				end)
			end
			return SessionRow.state(which :: any, chat_of(id))
		end, { shrink = 0, w = 16, h = 16, items = "center", justify = "center" }),
		label = function(): string
			local t = chat:get().title
			return if t ~= "" then t else id
		end,
		on_click = function()
			done()
			route.open_session(id)
		end,
	}
end

local Managed = ui.component(function(): Node
	local open = ui.use_state(false)
	local hovered = ui.use_state(false)
	local count = ui.computed(function(): number
		return #(takeover.state:get().managed or {})
	end)
	local listed = ui.computed(function(): { string }
		local list: { string } = table.clone(takeover.state:get().managed or {})
		local live = rows:get()
		local order: { [string]: number } = {}
		for i, id in list do
			order[id] = i
		end
		table.sort(list, function(a: string, b: string): boolean
			local x, y = asks((live[a] or {}).status), asks((live[b] or {}).status)
			if x ~= y then
				return x
			end
			return order[a] < order[b]
		end)
		return list
	end)
	local function done()
		open:set(false)
	end
	return ui.popover(Menu.panel {
		open = open,
		anchor = ui.row {
			id = "session-tabs-takeover",
			role = "button",
			label = function(): string
				return ui.t("shell.tabs.takeover.count", { n = count:get() }):get()
			end,
			expanded = function(): boolean
				return open:get()
			end,
			h = TAB_H,
			px = ui.raw(8, "a tab's start"),
			gap = ui.raw(6, "Zeron's tab's gaps"),
			items = "center",
			rounded = TAB_RADIUS,
			cursor = "pointer",
			color = function(): string
				return if open:get() then "$text.primary" else frame.strip_token("ink")
			end,
			bg = function(): string
				return if hovered:get() or open:get() then frame.row_token("hover") else "#00000000"
			end,
			on_hover = function(inside: boolean)
				hovered:set(inside)
			end,
			on_click = ui.toggle(open),
			ds.Icon { name = "zeron-logo", size = MARK },
			ui.text {
				function(): string
					return tostring(count:get())
				end,
				literal = true,
				tabular = true,
				text_size = TITLE_SIZE,
			},
		},
		label = ui.t("shell.tabs.takeover.heading"),
		placement = { side = "bottom", align = "end", offset = 6 },
		w = "$zeron.menu.width",
		Menu.List {
			before = { Menu.Heading { ui.t("shell.tabs.takeover.heading"), first = true } },
			h = function(): number
				local lines: { string } = {}
				for _ in listed:get() do
					table.insert(lines, "row")
				end
				return Menu.list_height(lines, MANAGED_ROWS, (ui.theme.get("zeron.menu.row") :: number?) or 28)
			end,
			lines = ui.each(listed, function(id: string): Node
				return managed_row(id, done)
			end, {
				key = function(id: string): string
					return id
				end,
				direction = "column",
				gap = "$zeron.list.gap",
			}),
		},
		Menu.Rule(),
		Menu.Group {
			Menu.Row {
				id = "session-tabs-hand-back",
				label = ui.t("shell.tabs.takeover.release"),
				on_click = function()
					done()
					takeover.release()
				end,
			},
		},
	})
end)

local function read_num(v: any): number
	if type(v) == "function" then
		local n = v()
		return if type(n) == "number" then n else 0
	end
	return if type(v) == "number" then v else 0
end

local function pin_rider(id: string): { [any]: any }
	local function torn(): boolean
		return tear:get()
	end
	return {
		relative = true,
		w = PinTile.W,
		h = PinTile.H,
		rounded = PinTile.RADIUS,
		shadow = "$shadow.md",
		bg = function(): string
			return PinTile.lifted()
		end,
		PinTile.Tile {
			id = "session-tab-rider-pin",
			mark = own_mark(id, PinTile.MARK),
			agent = function(): string?
				return pin_agent(id)
			end,
			state = function(): any
				return tab_state(id)
			end,
			lit = function(): boolean
				return false
			end,
			hovered = function(): boolean
				return false
			end,
		},
		ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			rounded = PinTile.RADIUS,
			border = 1,
			items = "center",
			justify = "center",
			bg = PinTile.lifted,
			border_color = "$zeron.tone.danger.edge",
			opacity = ui.tween(ui.computed(function(): number
				return if torn() then 1 else 0
			end), { duration = math.max(motion.ms(120), 1), ease = "out(3)" }),
			ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = PinTile.RADIUS, bg = "$zeron.tone.danger.wash" },
			ds.Icon { name = "unpin", size = 14, color = "$zeron.tone.danger.ink" },
		},
	}
end

function M.Strip(props: { window_x: (() -> number)?, start: (() -> number)?, right: (() -> number)?, card_right: (() -> number)?, hidden: (() -> boolean)?, left: (() -> number)? }): Node
	local p = props or {} :: any
	-- Each edge fades in full as soon as tabs run a little past it: a band only
	-- as wide as the overflow (`fade_overflow`) is a hard edge while that's a
	-- few points. Over the last few, as the end comes to rest, it goes.
	local offset = ui.state("shell_session_tabs_offset", 0)
	local view, content, ending = ui.ref(), ui.ref(), ui.ref()
	local function end_room(): number
		return if takeover.holder:get() ~= nil then ending.width or 0 else 0
	end
	local function bands(): { number }
		local at = offset:get() or 0
		local past = (content.width or 0) - (view.width or 0) - at
		return { math.clamp(at * FADE_RATE, 0, FADE), math.clamp(past * FADE_RATE, 0, FADE) }
	end
	local function slots(): number
		return #rest:get()
	end
	local function slot_w_at(at: number): number
		return width_of(rest:get()[at] or "")
	end
	local start_source = p.start or p.left
	local function start(): number
		return read_num(start_source)
	end
	ui.effect(function()
		local room = view.width or 0
		local list = rest:get()
		local count, tiles = 0, 0
		for _, key in list do
			if folded(key) then
				tiles += KEY_W
			else
				count += parts_of(key)
				tiles += full_w(key, 0)
			end
		end
		count = math.max(count, 1)
		if drag:get() or room <= 0 then
			return
		end
		local w = math.clamp((room - PAD * 2 - tiles - TAB_GAP * math.max(#list - 1, 0)) / count, TAB_MIN, TAB_MAX)
		if tab_w:peek() ~= w then
			tab_w:set(w)
		end
	end)
	local function showing_at(): number?
		local key = selected_key()
		return if key then table.find(rest:get(), key) else nil
	end
	-- The tab showing, always clear of the overflow and its fade: as it's opened,
	-- as tabs come and go, and as the strip's room changes (the panel opening).
	-- (A person's own scrolling is left alone: this doesn't follow the offset.)
	ui.effect(function()
		local at_slot = showing_at()
		local room = view.width or 0
		local n = slots()
		if not at_slot or room <= 0 or drag:peek() then
			return
		end
		local w = slot_w_at(at_slot)
		local total = slot_left(n) + slot_w_at(n) + PAD
		local left = slot_left(at_slot)
		local right = left + w
		local at = offset:peek() or 0
		local want = at
		if w + 2 * FADE >= room then
			want = left - (room - w) / 2
		elseif left - FADE < at then
			want = left - FADE
		elseif right + FADE > at + room then
			want = right + FADE - room
		end
		-- (No further than what's laid out, which the scroll would clamp it to: its width is followed, so it goes on as the tabs widen.)
		want = math.clamp(want, 0, math.max(0, math.min(total, content.width or 0) - room))
		if math.abs(want - at) > 0.5 then
			offset:set(want)
		end
	end)
	local carve_l, carve_r = ui.state("shell_session_tab_carve_l", 0), ui.state("shell_session_tab_carve_r", 0)
	local hug = ui.state("shell_session_tab_hug", 0)
	local carve_placed, carved_pins = false, pins:peek()
	ui.effect(function()
		local key = carved:get()
		local at = if key then table.find(rest:get(), key) else nil
		local last = at ~= nil and at == slots() and takeover.holder:get() == nil
		local l, r
		if at then
			-- (The first one's left edge reaches back past the notch's wall, the last one's right edge on past the other, which comes in to meet it: the card's raised corner and the tab are one.)
			r = slot_left(at) + slot_w_at(at) + (if last then 2 * frame.NOTCH_RADIUS else 0)
			l = if at == 1 then -2 * frame.NOTCH_RADIUS else slot_left(at)
		else
			l = (carve_l:peek() + carve_r:peek()) / 2
			r = l
		end
		if not carve_placed then
			carve_placed = at ~= nil
			carve_l:set(l)
			carve_r:set(r)
			hug:set(if last then 1 else 0)
			return
		end
		-- (A tab pinned or unpinned: the notch goes with the tray.)
		local with = if pins:get() ~= carved_pins then top_bar.TRAY_SLIDE else { duration = FOLD_MS, ease = motion.DRAG_SLIDE.ease }
		carved_pins = pins:peek()
		local ms = math.max(motion.ms(with.duration), 1)
		anime.animate(carve_l, { value = l, duration = ms, ease = with.ease })
		anime.animate(carve_r, { value = r, duration = ms, ease = with.ease })
		anime.animate(hug, { value = if last then 1 else 0, duration = ms, ease = with.ease })
	end)
	local cut_params: { [any]: { [string]: number } } = {}
	ui.effect(function()
		local room = view.width or 0
		local hidden = p.hidden ~= nil and p.hidden()
		local a = start()
		local b = a + room + end_room()
		local n = slots()
		if n > 0 then
			b -= hug:get() * math.max(b - (a + slot_left(n) + slot_w_at(n) + PAD - offset:get()), 0)
		end
		local left = not hidden and room > 0 and a - frame.NOTCH_FLARE > art.card_left:get()
		local right = not hidden and room > 0 and b + frame.NOTCH_FLARE < read_num(p.card_right)
		local x0, x1 = if left then a else -NO_WALL, if right then b else NO_WALL
		local cove_l, cove_r = top_bar.cove()
		if hidden then
			cove_r = cove_l
		end
		local was = art.notch:peek()
		if was.x0 ~= x0 or was.x1 ~= x1 or was.left ~= left or was.right ~= right or was.cove_l ~= cove_l or was.cove_r ~= cove_r then
			art.notch:set({ x0 = x0, x1 = x1, left = left, right = right, cove_l = cove_l, cove_r = cove_r })
		end
		-- (A chosen tab scrolled back under the wall stops a corner short of the cove: nearer, the fillet with the cove's wall bulges into it.)
		local cl = math.max(a + carve_l:get() - offset:get(), cove_r + frame.NOTCH_RADIUS)
		local cr = if hidden or room <= 0 then cl else math.max(a + carve_r:get() - offset:get(), cl)
		local top = frame.band_top()
		local want: { [string]: number } = { layerParam0 = x0, layerParam1 = x1, layerParam2 = top, layerParam3 = BAR, layerParam4 = cl, layerParam5 = cr, layerParam6 = top, layerParam7 = frame.NOTCH_RADIUS, layerParam8 = cove_l, layerParam9 = cove_r }
		local seen: { [any]: { [string]: number } } = {}
		for _, ref in { art.strip, art.tab, art.edge } do
			local el = ref:get()
			if el then
				local had = cut_params[el] or {}
				seen[el] = had
				local changed: { [string]: number } = {}
				for _, key in SHADE_PARAMS do
					local v = want[key]
					if had[key] ~= v then
						had[key] = v
						changed[key] = v
					end
				end
				if next(changed) then
					anime.utils.set(el, changed)
				end
			end
		end
		cut_params = seen
	end)
	local loose = ui.computed(function(): { string }
		local list = shown:get()
		return table.move(list, pins:get() + 1, #list, 1, {})
	end)
	local tab_motion = TabStrip.motion(function(): { string }
		return loose:get()
	end, function(id: string): string
		return id
	end, function(id: string): boolean
		return id == route.from_new
	end)
	local pinned_list = ui.computed(function(): { string }
		return table.move(shown:get(), 1, pins:get(), 1, {})
	end)
	local rest_list = tab_motion.list
	ui.effect(function()
		rest_list:get()
		bands()
		Figure.moved()
	end)
	local function over_band(_: any, e: any)
		local d = drag:peek()
		if not d then
			return
		end
		local list = shown:peek()
		local k = pins:peek()
		local pinned = table.find(splits.pinned:peek(), d.key) ~= nil
		local first = if pinned then 1 else k + 1
		local count = if pinned then k else #list - k
		local origin = if pinned then 0 else PAD
		local x = if pinned then e.x - top_bar.tray_x() else e.x - start() + offset:peek() - PAD
		local slot = d.w + (if pinned then top_bar.PIN_GAP else TAB_GAP)
		if d.grab == nil or d.out then
			local at = (table.find(list, d.key) or first) - first + 1
			local again = table.clone(d)
			again.grab = if d.grab == nil then x - (at - 1) * slot else d.grab
			again.out = false
			drag:set(again)
			d = again
			anime.animate(slot_w, { value = d.w, duration = motion.DRAG_SLIDE.duration, ease = motion.DRAG_SLIDE.ease })
		end
		rider_x:set(origin + math.clamp(x - (d.grab :: number), -6, (count - 1) * slot + 6))
		local to = first + math.clamp(math.floor(x / slot) + 1, 1, count) - 1
		if list[to] ~= d.key then
			splits.move_tab(d.key, list[to])
		end
	end
	local function rider(on_pins: boolean): Node
		return ui.show(function(): boolean
			local d = drag:get()
			return d ~= nil and not d.out and splits.is_pinned(d.key) == on_pins
		end, ui.presence(function(): string
			local d = drag:get()
			return if d then d.key else ""
		end, function(id: string): Node
			if id == "" then
				return ui.div {}
			end
			local pinned = table.find(splits.pinned:peek(), id) ~= nil
			local tiled = folded(id)
			local rider: { [any]: any } = if pinned then pin_rider(id) else tab_box({
				w = function(): number
					local d = drag:get()
					return if d then d.w else width_of(id)
				end,
				pl = if tiled then 0 else nil,
				pr = if tiled then 0 else nil,
				overflow = "visible",
			}, always, function(): boolean
				return false
			end)
			if tiled then
				table.insert(rider, tile_face(id))
			elseif not pinned then
				for _, part in face_row(id, rider_hover, always) do
					table.insert(rider, part)
				end
			end
			return ui.div {
				id = "session-tab-rider",
				absolute = true,
				left = function(): number
					return rider_x:get()
				end,
				top = function(): number
					return ui.raw((if pinned then 0 else DROP) + pull:get(), "a pin pulled down")
				end,
				pointer_events = "none",
				ui.row(rider),
			}
		end))
	end
	-- From the window's left whatever the sidebar is doing, so they stay put as
	-- it moves. (Only the tabs' own part takes the pointer.)
	return ui.row {
		absolute = true,
		left = function(): number
			return -read_num(p.window_x)
		end,
		right = 0,
		top = function(): number
			return ui.raw(ds.TitleBar.middle() - BAR / 2, "on the top bar's line")
		end,
		h = BAR + 1,
		pointer_events = "none",
		hidden = p.hidden,
		theme = function(): any
			return require("@app/screens/shell/frame").bar_theme()
		end,
		Group.Popover(group_host, BAR),
		ui.row {
			id = "session-tabs",
			role = "tablist",
			label = "Open chats",
			relative = true,
			grow = 1,
			min_w = 0,
			h_full = true,
			ml = function(): any
				return ui.raw(start(), "past what stands before the tabs")
			end,
			window_drag = true,
			pointer_events = "auto",
			pr = function(): any
				return ui.raw(read_num(p.right), "clear of the title bar's controls at the right")
			end,
			ui.scroll_x {
				id = "session-tabs-scroll",
				ref = view,
				offset = offset,
				grow = 1,
				min_w = 0,
				h_full = true,
				fade_x = bands,
				provide = { figure_room = { view = view, bands = bands, across = true } },
				ui.row {
					ref = content,
					relative = true,
					h_full = true,
					px = ui.raw(PAD, "the notch's room round its tabs"),
					pt = ui.raw(DROP, "a tab stands on the bar's line"),
					ui.row {
						-- (An empty `ui.each` still takes 16 points.)
						w = function(): any
							return if #rest_list:get() == 0 then 0 else nil
						end,
						shrink = 0,
						ui.each(rest_list, function(id: string): Node
							return Tab { chat = id, motion = tab_motion }
						end, {
							key = function(id: string): string
								return id
							end,
							direction = "row",
							gap = ui.raw(TAB_GAP, "Zeron's gap between tabs"),
							animate = motion.layout(motion.DRAG_SLIDE),
						}),
					},
					ui.row {
						w = function(): any
							return if #drafts:get() == 0 then 0 else nil
						end,
						ml = function(): any
							return ui.raw(if #rest_list:get() > 0 and #drafts:get() > 0 then TAB_GAP else 0, "Zeron's gap between tabs")
						end,
						shrink = 0,
						ui.each(drafts, function(key: string): Node
							return DraftTab { key = key }
						end, {
							key = function(key: string): string
								return key
							end,
							direction = "row",
							gap = ui.raw(TAB_GAP, "Zeron's gap between tabs"),
						}),
					},
					rider(false),
				},
			},
			ui.show(function(): boolean
				return takeover.holder:get() ~= nil
			end, ui.row {
				ref = ending,
				shrink = 0,
				h_full = true,
				pt = ui.raw(DROP, "a tab stands on the bar's line"),
				pr = ui.raw(PAD, "the notch's room round its tabs"),
				Managed {},
			}),
		},
		ui.div {
			id = "session-tabs-pinned",
			role = "tablist",
			label = ui.t("shell.tabs.pinned"),
			absolute = true,
			left = function(): any
				return ui.raw(top_bar.tray_x(), "past the sidebar's toggle")
			end,
			top = ui.raw((BAR - PinTile.H) / 2, "on the bar's line"),
			w = function(): any
				return ui.raw(top_bar.tray_w(), "the pins' tray")
			end,
			h = PinTile.H,
			hidden = function(): boolean
				return top_bar.tray_w() == 0
			end,
			opacity = function(): number
				return math.clamp(top_bar.tray_w() / 20, 0, 1)
			end,
			pointer_events = "auto",
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				rounded = PinTile.RADIUS,
				border = 1,
				bg = function(): string
					return frame.row_token("tile")
				end,
				border_color = function(): string
					return frame.row_token("rim")
				end,
			},
			ui.each(pinned_list, function(id: string): Node
				return Pin { chat = id }
			end, {
				key = function(id: string): string
					return id
				end,
				direction = "row",
				gap = ui.raw(top_bar.PIN_GAP, "between two pins"),
				animate = motion.layout(motion.DRAG_SLIDE),
			}),
			rider(true),
		},
		ui.show(top_bar.options_over, ui.div {
			absolute = true,
			left = function(): any
				return ui.raw(top_bar.options_x(), "past the pins' tray")
			end,
			top = ui.raw((BAR - 24) / 2, "on the bar's line"),
			pointer_events = "auto",
			ds.IconButton {
				id = "session-tabs-view-options",
				icon = "more-horizontal",
				label = ui.t("ds.sidebar.view.options"),
				tooltip = ui.t("ds.sidebar.view.options"),
				tone = "bar",
				lit = function(): boolean
					return top_bar.options_open:get()
				end,
				on_click = function()
					top_bar.options_open:set(true)
				end,
			},
		}),
		ui.show(function(): boolean
			return drag:get() ~= nil
		end, ui.div {
			id = "session-tabs-band",
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			h = BAR + LIFT,
			pointer_events = "auto",
			drop_when = function(payload: any): boolean
				return type(payload) == "table" and payload.session_tab ~= nil
			end,
			on_drag_over = over_band,
			on_drag_leave = leave_strip,
			on_drop = function()
				landed = true
			end,
		}),
	}
end


return M
