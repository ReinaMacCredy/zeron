--!strict
-- Where a chat's agent page shows: the live card in the chat, the right panel, or nowhere while the agent goes on by itself. One page moves between them, never reloaded: `holder` names the one place that mounts it.
--
--   Stage.where(chat)                 "card" | "panel" | "hidden" (tracked)
--   Stage.move(chat, to)
--   Stage.has(chat)                   whether this window has a page of its, there to show or to move (tracked)
--   Stage.view(chat, { w = fn, h = fn })   the live page in that box, the agent's cursor on it; a click takes over
--   Stage.flight(chat)                the picture that flies to the panel, while it does (tracked); on the way back
--                                     `view` is where it lands, so mount that instead
--   Stage.Root()                      once per window: the pages out of sight, and the flight

local motion = require("@ds/motion")
local state = require("@app/screens/panel/state")
local data = require("@app/screens/panel/browser_data")
local AgentPage = require("@app/screens/panel/agent_page")
local Pages = require("@app/screens/panel/page_view")
local Presence = require("@app/screens/panel/browser_presence")

local M = {}

export type Place = "card" | "panel" | "hidden"
export type Box = { w: () -> number, h: () -> number }
type Rect = { x: number, y: number, w: number, h: number }
type Flight = { seq: number, chat: string, tab: string, to: Place, from: Rect, picture: Bitmap? }

-- Above 1024, where most sites turn to their desktop layout, and the same everywhere: a move never lays the page out again under the agent.
local WIDTH = 1040
local NEAR = 200
local FLIGHT_MS, FLIGHT_EASE = 260, "cubicBezier(.2,.8,.2,1)"
-- A page that gives no picture by then is just shown where it goes.
local PICTURE_MS = 150

local hidden = ui.persist("browser_hidden_chats", {} :: { [string]: boolean })
local in_view = ui.state("panel_stage_in_view", {} :: { [string]: boolean })
local flight = ui.state("panel_stage_flight", nil :: Flight?)
local flights = 0
-- What the panel showed before the page went there.
local before: { [string]: { open: boolean, active: string? } } = {}
local cards: { [string]: Ref } = {}
local panels: { [string]: Ref } = {}
-- The last card's size: a page out of sight keeps it.
local size = ui.state("panel_stage_size", { w = 468, h = 290 })

local shell: { view: any, route: any }? = nil
local function window(): { view: any, route: any }?
	if not shell then
		local ok, found = pcall(function(): any
			return {
				view = (require :: any)("@app/screens/shell/view"),
				route = (require :: any)("@app/screens/shell/route"),
			}
		end)
		shell = if ok then found else nil
	end
	return shell
end

local function value(s: any, peek: boolean?): any
	return if peek then s:peek() else s:get()
end
local function front_key(peek: boolean?): string?
	local here = window()
	local front = if here then value(here.route.chat, peek) else nil
	return if front and front.name == "session" and front.session then state.key(front.session) else nil
end
local function in_panel(tab: string, peek: boolean?): boolean
	local here, key = window(), front_key(peek)
	if not here or not key or value(here.view.files, peek) ~= true then
		return false
	end
	local session = value(state.sessions, peek)[key]
	return session ~= nil and session.active == tab
end

local function where(chat: string, peek: boolean?): Place
	local tab = Presence.tab_of(chat, peek)
	if tab and in_panel(tab, peek) then
		return "panel"
	end
	return if value(hidden, peek)[chat] then "hidden" else "card"
end
function M.where(chat: string): Place
	return where(chat)
end

function M.has(chat: string): boolean
	local tab = Presence.tab_of(chat)
	return tab ~= nil and Pages.arrived(tab)
end

local function in_card(tab: string): boolean
	local r = Presence.all()[tab]
	return r ~= nil and in_view:get()[r.chat] == true and not hidden:get()[r.chat] and Presence.tab_of(r.chat) == tab
end

function M.holder(tab: string): "panel" | "card" | "park"
	if not Presence.live(tab) then
		-- (A turn begins before a step takes up the page its card shows.)
		return if in_card(tab) and not in_panel(tab) then "card" else "panel"
	end
	local flying = flight:get()
	if flying and flying.tab == tab then
		return "park"
	elseif in_panel(tab) then
		return "panel"
	end
	return if in_card(tab) then "card" else "park"
end

local function rect(ref: Ref?): Rect?
	local el: any = if ref then ref:peek() else nil
	if not el or not el.x or not el.width or el.width < 2 or el.height < 2 then
		return nil
	end
	return { x = el.x, y = el.y, w = el.width, h = el.height }
end
local function landing(f: Flight): Rect?
	return rect(if f.to == "panel" then panels[f.tab] else cards[f.chat])
end

local function fly(chat: string, tab: string, to: Place)
	local from = rect(if to == "panel" then cards[chat] else panels[tab])
	local web = Pages.page(tab)
	if not from or not web or motion.reduced_now() or not Presence.live(tab, true) then
		return
	end
	flights += 1
	local seq = flights
	flight:set({ seq = seq, chat = chat, tab = tab, to = to, from = from })
	local function mine(): Flight?
		local f = flight:peek()
		return if f and f.seq == seq then f else nil
	end
	local function land()
		if mine() then
			flight:set(nil)
		end
	end
	ui.after(PICTURE_MS, function()
		local f = mine()
		if f and not f.picture then
			land()
		end
	end)
	local ok, picture = pcall(function(): any
		return web:snapshot()
	end)
	if not ok or not picture then
		land()
		return
	end
	picture:after(function(bitmap: any)
		local f = mine()
		if not f then
			return
		end
		local next = table.clone(f)
		next.picture = bitmap
		flight:set(next)
		ui.after(FLIGHT_MS, land)
	end, land)
end

function M.flight(chat: string): Bitmap?
	local f = flight:get()
	return if f and f.chat == chat and f.to == "panel" then f.picture else nil
end

-- The window's panel is about to close (screens/shell/view).
function M.panel_closes()
	local key = front_key(true)
	local session = if key then state.sessions:peek()[key] else nil
	local tab = if session then session.active else nil
	local r = if tab then Presence.all(true)[tab] else nil
	if not tab or not r then
		return
	end
	before[r.chat] = nil :: any
	if not hidden:peek()[r.chat] then
		fly(r.chat, tab, "card")
	end
end

-- Another chat's panel has the tab (a chat this one works for, open when it began): it comes to the panel that shows now. There it stays `chat`'s, as a tab its agent opens there does: no other chat's agent may use it.
local function adopt(chat: string, tab: string, from: string, to: string)
	local there, here = state.sessions:peek()[from], state.sessions:peek()[to]
	local kept, moved = {}, nil :: state.Tab?
	for _, t in there.tabs do
		if t.id == tab then
			moved = table.clone(t)
		else
			table.insert(kept, t)
		end
	end
	if not moved then
		return
	end
	moved.owner = if to == state.key(chat) then nil else chat
	local tabs = if here then table.clone(here.tabs) else {}
	table.insert(tabs, moved)
	local left = table.clone(there.visited)
	local at = table.find(left, tab)
	if at then
		table.remove(left, at)
	end
	state.sessions:set_key(from, { tabs = kept, visited = left, active = if there.active == tab then left[1] else there.active })
	state.sessions:set_key(to, { tabs = tabs, visited = if here then here.visited else {}, active = if here then here.active else nil })
end

function M.move(chat: string, to: Place)
	local tab = Presence.tab_of(chat, true)
	local here, key, from = window(), front_key(true), where(chat, true)
	if to == "panel" then
		local home = if tab then Pages.home(tab) else nil
		if from == "panel" or not tab or not home or not here or not key then
			return
		end
		local session = state.sessions:peek()[key]
		before[chat] = { open = here.view.files:peek(), active = if session then session.active else nil }
		fly(chat, tab, to)
		ui.batch(function()
			if home ~= key then
				adopt(chat, tab, home, key)
			end
			state.activate(key, tab, false)
			here.view.set_files(true)
		end)
		return
	end
	local hide = if to == "hidden" then true else nil
	if hidden:peek()[chat] ~= hide then
		hidden:set_key(chat, hide :: any)
	end
	if from ~= "panel" or not tab or not here or not key then
		return
	end
	local was = before[chat]
	before[chat] = nil :: any
	if was and was.open and was.active and was.active ~= tab and state.find(key, was.active) then
		if to == "card" then
			fly(chat, tab, to)
		end
		state.activate(key, was.active, false)
	else
		here.view.set_files(false)
	end
end

-- The panel shows the agent's page: it goes on to the next tab the agent takes up.
local last: { [string]: string } = {}
ui.effect(function()
	for tab, r in Presence.all() do
		local was = last[r.chat]
		if r.current and was ~= tab then
			last[r.chat] = tab
			local key = front_key(true)
			if was and in_panel(was, true) and key and state.find(key, tab) then
				state.activate(key, tab, false)
			end
		end
	end
end)

export type PanelProps = { tab: string, profile: string }
-- The tab's page in the panel, if the panel has it now.
M.Panel = ui.component(function(props: PanelProps): Node
	local tab = props.tab
	local box = ui.ref()
	panels[tab] = box
	ui.on_cleanup(function()
		if panels[tab] == box then
			panels[tab] = nil :: any
		end
	end)
	local wide = ui.use_state(0)
	-- (Once it is the agent's, it keeps its width for as long as it is looked at: the turn ending moves nothing.)
	local agents = ui.use_state(false)
	ui.effect(function()
		local r = Presence.all()[tab]
		if r and r.opened and Presence.live(tab) then
			agents:set(true)
		end
	end)
	local function fit(): number?
		return if agents:get() and wide:get() > 0 and wide:get() < WIDTH then wide:get() / WIDTH else nil
	end
	return ui.column {
		ref = box,
		relative = true,
		w_full = true,
		grow = 1,
		min_h = 0,
		on_resize = function(s: { w: number, h: number })
			if math.abs(wide:peek() - s.w) >= 0.5 then
				wide:set(s.w)
			end
		end,
		ui.presence(function(): string
			return M.holder(tab)
		end, function(who: string): Node
			if who ~= "panel" then
				return ui.div {}
			end
			return Pages.Page { tab = tab, profile = props.profile, fit = fit }
		end, { w_full = true, grow = 1, min_h = 0 }),
		Presence.Cursor { tab = tab, scale = function(): number
			return Pages.scale(tab, fit)
		end },
		ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			pointer_events = "none",
			border = 2,
			border_color = "$accent",
			opacity = motion.tween(ui.computed(function(): boolean
				local r = Presence.all()[tab]
				return r ~= nil and r.held
			end), { from = 0, to = 0.75, duration = FLIGHT_MS, ease = "linear" }),
		},
	}
end)

local function page(tab: string, fit: () -> number): Node
	return ui.presence(data.profile, function(profile: string): Node
		return Pages.Page { tab = tab, profile = profile, fit = fit }
	end, { w_full = true, h_full = true })
end

-- (A page's script waits for its dialog's answer, so it shows wherever the page does.)
local Dialogs = ui.component(function(props: { tab: string }): Node
	return AgentPage.Bar(props.tab)
end)

type ViewProps = { chat: string, box: Box }
local View = ui.component(function(props: ViewProps): Node
	local chat, box = props.chat, props.box
	local ref = ui.ref()
	cards[chat] = ref
	ui.on_cleanup(function()
		if cards[chat] == ref then
			cards[chat] = nil :: any
			in_view:set_key(chat, nil :: any)
		end
	end)
	ui.effect(function()
		size:set({ w = box.w(), h = box.h() })
	end)
	local function fit(): number
		return box.w() / WIDTH
	end
	local shown = ui.computed(function(): string
		local tab = Presence.tab_of(chat)
		return if tab and M.holder(tab) == "card" then tab else ""
	end)
	return ui.div {
		id = `stage-{chat}`,
		ref = ref,
		relative = true,
		w = box.w,
		h = box.h,
		shrink = 0,
		overflow = "hidden",
		visible_margin = NEAR,
		on_visible = function(visible: boolean)
			if cards[chat] == ref then
				in_view:set_key(chat, if visible then true else nil :: any)
			end
		end,
		ui.presence(shown, function(tab: string): Node
			if tab == "" then
				return ui.div {}
			end
			return ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				page(tab, fit),
				Presence.Cursor { tab = tab, scale = function(): number
					return Pages.scale(tab, fit)
				end },
				ui.show(function(): boolean
					local r = Presence.all()[tab]
					return r ~= nil and r.held
				end, ui.button {
					id = `stage-take-{chat}`,
					label = ui.t("panel.browser.agent_take_over"),
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					p = 0,
					rounded = 0,
					bg = "#00000000",
					hover = { bg = "#00000000" },
					active = { bg = "#00000000" },
					cursor = "default",
					focusable = false,
					on_click = function()
						Presence.take(tab)
						local web = Pages.page(tab)
						if web then
							web:focus()
						end
					end,
				}),
				ui.div { absolute = true, left = 0, right = 0, top = 0, Dialogs { tab = tab } },
			}
		end, { absolute = true, left = 0, right = 0, top = 0, bottom = 0 }),
	}
end)
function M.view(chat: string, box: Box): Node
	return View { chat = chat, box = box }
end

-- `node` at `w` by `h`, one point of it in the window's corner: WebKit stops the timers and frames of a page it can't see at all.
function M.parked(node: Node, w: () -> number, h: () -> number): Node
	return ui.div {
		class = "stage-parked",
		absolute = true,
		left = 0,
		top = 0,
		w = 1,
		h = 1,
		overflow = "hidden",
		pointer_events = "none",
		aria_hidden = true,
		ui.div { absolute = true, left = 0, top = 0, w = w, h = h, node },
	}
end

type FlyingProps = { flight: Flight }
local Flying = ui.component(function(props: FlyingProps): Node
	local f = props.flight
	local picture = f.picture :: Bitmap
	local along = ui.use_state(0)
	local to: Rect = f.from
	local function at(field: string): () -> number
		return function(): number
			local p = along:get()
			to = landing(f) or to
			local from = (f.from :: any)[field]
			return from + ((to :: any)[field] - from) * p
		end
	end
	return ui.div {
		id = "stage-flight",
		absolute = true,
		left = at("x"),
		top = at("y"),
		w = at("w"),
		h = at("h"),
		overflow = "hidden",
		rounded = "$radius.xl",
		bg = ui.raw("#ffffff", "what WebKit draws under a page"),
		shadow = "$shadow.lg",
		-- (The card may not be on screen: then there is nowhere to fly.)
		opacity = function(): number
			along:get()
			return if f.to == "panel" or landing(f) then 1 else 0
		end,
		pointer_events = "none",
		aria_hidden = true,
		on_mount = function()
			anime.animate(along, { value = 1, duration = FLIGHT_MS, ease = FLIGHT_EASE })
		end,
		-- (As wide as its box and cut at the bottom, as the page is wherever it shows.)
		ui.image {
			src = picture,
			shrink = 0,
			w = at("w"),
			h = function(): number
				return at("w")() * picture.h / picture.w
			end,
			fit = "fill",
		},
	}
end)

function M.Root(): Node
	local parked = ui.computed(function(): { string }
		local out = {}
		for tab in Presence.all() do
			if M.holder(tab) == "park" and Pages.home(tab) then
				table.insert(out, tab)
			end
		end
		table.sort(out)
		return out
	end)
	local function w(): number
		return size:get().w
	end
	return ui.div {
		absolute = true,
		left = 0,
		top = 0,
		w = 1,
		h = 1,
		pointer_events = "none",
		ui.each(parked, function(tab: string): Node
			return M.parked(page(tab, function(): number
				return w() / WIDTH
			end), w, function(): number
				return size:get().h
			end)
		end, {
			key = function(tab: string): string
				return tab
			end,
		}),
		ui.presence(function(): number
			local f = flight:get()
			return if f and f.picture then f.seq else 0
		end, function(seq: number): Node
			local f = flight:peek()
			return if f and f.seq == seq then Flying { flight = f } else ui.div {}
		end),
	}
end

return M
