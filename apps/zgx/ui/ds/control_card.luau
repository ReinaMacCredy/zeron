-- What the agent does in the browser or in the Mac's apps, live in the
-- conversation: a row (what it uses, the step it is at), and under it a card
-- with the page or the app's window and a bar to take over or stop it. Hidden,
-- the row alone says the step; done, the card folds by itself and opens again
-- to go through the steps, a picture for each.
--
--   ControlCard.Block { message = id, now = fn, streaming = fn, plain = fn }
--
-- `now` is the reply's `control` block (src/chat/control.rs), which says only
-- that there is one. What happens is the engine's record of the turn, in the
-- shared `control_sessions` (src/control_session.rs); a turn without one shows
-- `plain()`, the calls as rows.
--
-- Where a chat's page shows (this card, the panel or nowhere) is `stage`'s to
-- say: the panel gives its own (`use_stage`), and until it does a step's
-- picture stands in for the page.

local Icon = require("@self/icon")
local control = require("@self/control")
local locale = require("@self/locale")
local motion = require("@self/motion")
local status = require("@self/status")

local M = {}

export type Place = "card" | "panel" | "hidden"
export type Stage = {
	where: (chat: string) -> Place,
	move: (chat: string, to: Place) -> (),
	view: ((chat: string, box: { w: () -> number, h: () -> number }) -> Node)?,
	-- The picture that flies between the card and the panel, while it does.
	flight: ((chat: string) -> (string | Bitmap)?)?,
	-- Whether this window has a page of the chat's: `view` shows no other, and `move` can take no other to the panel.
	has: ((chat: string) -> boolean)?,
}

-- Without a panel's stage, each chat's place; with one, the last its card was given.
local PLACES = ui.state("control_places", {} :: { [string]: Place })
local stage: Stage = {
	where = function(chat: string): Place
		return PLACES:get()[chat] or "card"
	end,
	move = function(chat: string, to: Place)
		PLACES:set_key(chat, to)
	end,
}
function M.use_stage(s: Stage)
	stage = s
end

local SESSIONS = ui.shared("control_sessions", {} :: { [string]: any })
local PICTURES = ui.shared("control_pictures", {} :: { [string]: any })
-- A finished turn's card, opened or folded by the person, by its reply: kept while its row comes and goes.
local OPENED = ui.state("control_opened", {} :: { [string]: boolean })

local WIDTH, PICTURE, BAR = 470, 0.62, 44
local FOLD_MS, FADE_MS, EASE = 260, 140, "cubicBezier(.2,.8,.2,1)"
local REST_MS, PULSE_MS = 1800, 1100
local GAP = 8

ui.theme.tokens {
	zeron = { control = { bg = "over({zeron.window}, {zeron.inset.bg})", step = "alpha({text.primary}, 0.2)" } },
}

local function s(key: string, args: { [string]: any }?): string
	return locale.s(`ds.control_card.{key}`, args)
end

local PANEL = [==[<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75"><rect x="3" y="4" width="18" height="16" rx="3.5"/><path d="M15 4v16"/></svg>]==]
local TO_CHAT = [==[<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12v3a3 3 0 0 1-3 3H9l-4 3v-3.4A3 3 0 0 1 4 15V8a3 3 0 0 1 3-3h4"/><path d="M20 4l-5 5m0-4v4h4"/></svg>]==]
local function glyph(code: string): Node
	return ui.svg { code = code, w = 14, h = 14, shrink = 0, tint = "currentColor", aria_hidden = true }
end

local function quietly(p: any)
	p:after(function() end, function() end)
end
-- The host's side (src/chat/control.rs, src/control_session.rs); a fixture puts its own here.
M.host = {
	turns = function(message: string): { chat: string, turns: { string }, first: boolean }?
		local ok, of = pcall(ui.call_sync, "chat.control_turns", message)
		return if ok and type(of) == "table" then of :: any else nil
	end,
	follow = function(chat: string, turns: { string }, place: string)
		pcall(ui.invoke, "control.follow", { chat = chat, turns = turns, place = place })
	end,
	unfollow = function(chat: string)
		pcall(ui.invoke, "control.unfollow", chat)
	end,
	picture = function(chat: string, turn: string, seq: number, ended: number)
		pcall(ui.invoke, "control.picture", { chat = chat, turn = turn, seq = seq, ended = ended })
	end,
	stop = function(chat: string)
		quietly(ui.call("control.stop", chat))
	end,
	hold = function(chat: string, held: boolean)
		quietly(ui.call("control.hold", { chat = chat, held = held }))
	end,
}

local function small(id: string, label: string, w: number, h: number, on_click: () -> (), face: Node): Node
	return ui.button {
		id = id,
		label = label,
		tooltip = label,
		w = ui.raw(w, "the mockup's icon button"),
		h = ui.raw(h, "the mockup's icon button"),
		p = 0,
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$zeron.corner.7",
		bg = "#00000000",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed" },
		color = "$text.secondary",
		focus = control.ring,
		on_click = on_click,
		face,
	}
end

local function worded(id: string, label: string, primary: boolean, on_click: () -> ()): Node
	return ui.button {
		id = id,
		label = label,
		h = 28,
		px = ui.raw(10, "the mockup's bar"),
		shrink = 0,
		rounded = "$zeron.corner.8",
		border = if primary then 0 else 1,
		border_color = "$border.subtle",
		bg = if primary then "$zeron.primary.bg" else "#00000000",
		hover = if primary then { bg = "$zeron.primary.hover", opacity = 0.88 } else { bg = "$hover" },
		active = if primary then { bg = "$zeron.primary.active" } else { bg = "$pressed" },
		color = if primary then "$zeron.primary.text" else "$text.primary",
		text_size = ui.raw(12.5, "the mockup's bar"),
		weight = if primary then "$font.weight.semibold" else nil,
		focus = control.ring,
		on_click = on_click,
		ui.text { label },
	}
end

local function host_of(origin: string?): string?
	return if origin then string.match(origin, "://(.+)$") or origin else nil
end

export type BlockProps = {
	message: string,
	now: () -> any,
	streaming: () -> boolean,
	plain: () -> Node,
	-- Whether the question a run waits on (`asks`) is a sign-in.
	signs_in: ((request: string) -> boolean)?,
}
M.Block = ui.component(function(props: BlockProps): Node
	local message = props.message
	local of = M.host.turns(message)
	local chat, first = if of then of.chat else "", of == nil or of.first
	local turns: { string } = if of then of.turns else {}
	if #turns > 0 then
		M.host.follow(chat, turns, props.now().place)
		ui.on_cleanup(function()
			M.host.unfollow(chat)
		end)
	end

	local function record(): any
		return SESSIONS:get()[chat] or {}
	end
	local turn = ui.computed(function(): string?
		local c = record()
		if c.live and table.find(turns, c.live) then
			return c.live
		end
		for _, t in turns do
			if c.turns and type(c.turns[t]) == "table" then
				return t
			end
		end
		return nil
	end)
	local mode = ui.computed(function(): string
		local c = record()
		if turn:get() then
			return if first then "card" else "none"
		elseif #turns == 0 or c.outdated then
			return "plain"
		end
		local unread = false
		for _, t in turns do
			unread = unread or c.turns == nil or c.turns[t] == nil
		end
		if unread or props.streaming() then
			return if first then "soon" else "none"
		end
		return "plain"
	end)

	return ui.presence(mode, function(which: string): Node
		if which == "plain" then
			return props.plain()
		elseif which == "none" then
			return ui.div {}
		elseif which == "soon" then
			local browser = props.now().place == "browser"
			return ui.row {
				w_full = true,
				h = 28,
				gap = "$space.2",
				items = "center",
				color = "$text.secondary",
				Icon { name = if browser then "global" else "lucide-monitor", size = 15 },
				ui.text { s(if browser then "browser" else "app"), text_size = "$font.size.md", weight = "$font.weight.medium", color = "$text.primary" },
			}
		end
		return M.Live { message = message, chat = chat, turn = turn :: any, record = record, place = props.now().place, signs_in = props.signs_in }
	end, { w_full = true, min_w = 0 })
end)

-- A mark for each step of a run, on the top edge of the bar it is in.
function M.Marks(steps: () -> { any }, running: () -> boolean): Node
	local list = ui.computed(function(): { any }
		local out = {}
		for i, step in steps() do
			out[i] = { seq = step.seq, live = step.outcome == "running" and running() }
		end
		return out
	end)
	return ui.row {
		absolute = true,
		left = 0,
		right = 0,
		top = ui.raw(-1, "over the bar's edge, as the mockup's"),
		h = 2,
		gap = ui.raw(2, "the mockup's segments"),
		pointer_events = "none",
		ui.each(list, function(step: any): Node
			local box = { w = 22, h = 2, shrink = 1, min_w = 1, rounded = "$zeron.corner.1", bg = "$accent" }
			if not step.live then
				return ui.div(box :: any)
			end
			return status.looping(box :: any, function(el)
				return anime.animate(el, {
					opacity = {
						{ to = 0.25, duration = PULSE_MS, ease = "inOut(2)" },
						{ to = 1, duration = PULSE_MS, ease = "inOut(2)" },
					},
					loop = true,
				})
			end, PULSE_MS * 2)
		end, {
			key = function(step: any): string
				return `{step.seq}:{step.live}`
			end,
		}),
	}
end

export type LiveProps = {
	message: string,
	chat: string,
	turn: State<string?>,
	record: () -> any,
	place: string,
	signs_in: ((request: string) -> boolean)?,
}
M.Live = ui.component(function(props: LiveProps): Node
	local chat, message = props.chat, props.message
	local last: any = { state = "done", steps = {} }
	local function session(): any
		local c, t = props.record(), props.turn:get()
		local now = if t and c.turns then c.turns[t] else nil
		if type(now) == "table" then
			last = now
		end
		return last
	end
	-- The chat's newest: the one its page and its choice of place are for.
	local function current(): boolean
		local live = props.record().live
		return live ~= nil and live == props.turn:get()
	end
	local state = ui.computed(function(): string
		local now = session().state
		if now == "done" or now == "stopped" then
			return now
		end
		-- (An engine that went away mid-turn left it as it was.)
		return if props.record().heard and not current() then "done" else now
	end)
	local function over(): boolean
		local now = state:get()
		return now == "done" or now == "stopped"
	end
	local function steps(): { any }
		return session().steps or {}
	end
	local function browser(): boolean
		local place = session().place
		return if place then place.kind == "browser" else props.place == "browser"
	end
	local function kind(): string
		return s(if browser() then "browser" else "app")
	end
	-- (The browser has no name before its first page.)
	local function named(): string?
		local place = session().place
		if not place then
			return nil
		end
		return if place.kind == "browser" then host_of(place.origin) else place.name
	end
	local function finished(): number
		local all = steps()
		local running = #all > 0 and all[#all].outcome == "running"
		return (session().dropped or 0) + #all - (if running then 1 else 0)
	end
	local function doing(): string
		local all = steps()
		return if #all > 0 then all[#all].label else ""
	end
	local function away(): boolean
		return props.record().away == true
	end
	local function waiting(): string
		local request = session().asks
		return s(if request and props.signs_in and props.signs_in(request) then "waiting_sign_in" else "waiting")
	end
	-- Refused at its question, nothing ran: the question's own line says so.
	local function unused(): boolean
		if not over() or (session().dropped or 0) > 0 then
			return false
		end
		for _, step in steps() do
			if step.outcome ~= "refused" then
				return false
			end
		end
		return true
	end

	-- (The panel never has a Mac app's window: a tab of the agent's there is an earlier step's, and stays as it is.)
	local function where(): Place
		local at = stage.where(chat)
		if browser() then
			return at
		end
		return if at == "hidden" or PLACES:get()[chat] == "hidden" then "hidden" else "card"
	end
	local function move(to: Place)
		PLACES:set_key(chat, to)
		if browser() or stage.where(chat) ~= "panel" then
			stage.move(chat, to)
		end
	end

	-- Whether it ran while this row was up: only then does it end with its card open.
	local ran = ui.use_state(false)
	ui.effect(function()
		if not over() then
			ran:set(true)
		end
	end)
	local shown = ui.computed(function(): Place
		if not over() then
			return where()
		end
		local chosen = OPENED:get()[message]
		if current() and where() == "panel" then
			return "panel"
		elseif chosen ~= nil then
			return if chosen then "card" else "hidden"
		end
		return if ran:get() and current() then where() else "hidden"
	end)
	-- Nothing to look at yet: asked before anything opened, or a first step on its way to a page or a picture. Once there is, the card stays while a scroll goes on without one; where none comes, a second step opens it.
	local had = ui.use_state(false)
	local function has_card(): boolean
		local now = state:get()
		if unused() or (now == "asking" and finished() == 0) then
			return false
		end
		for _, step in steps() do
			if step.picture then
				return true
			end
		end
		if now == "held" or (had:get() and not over()) then
			return true
		elseif stage.has and browser() and current() and not away() and not over() then
			return stage.has(chat)
		end
		return finished() > 1
	end
	ui.effect(function()
		if has_card() and not over() then
			had:set(true)
		end
	end)
	local open = ui.computed(function(): boolean
		return shown:get() == "card" and has_card()
	end)
	local function show()
		if over() then
			OPENED:set_key(message, true)
			if not current() or where() ~= "panel" then
				return
			end
		end
		move("card")
	end
	local function hide()
		if over() then
			OPENED:set_key(message, false)
		else
			move("hidden")
		end
	end
	local function stop()
		M.host.stop(chat)
	end
	local function hold(held: boolean)
		M.host.hold(chat, held)
	end

	-- The step looked at again, by its number.
	local at = ui.use_state(nil :: number?)
	local function looked_at(): any?
		local seq = at:get()
		for _, step in if seq then steps() else {} do
			if step.seq == seq then
				return step
			end
		end
		return nil
	end
	local hovered = ui.use_state(false)
	local resting: (() -> ())? = nil
	local function rest()
		if resting then
			resting()
			resting = nil
		end
	end
	ui.effect(function()
		local fold = state:get() == "done" and ran:get() and open:get() and OPENED:get()[message] == nil and at:get() == nil and not hovered:get()
		rest()
		if fold then
			resting = ui.after(REST_MS, function()
				resting = nil
				OPENED:set_key(message, false)
			end)
		end
	end)
	ui.on_cleanup(rest)

	local wide = ui.use_state(WIDTH)
	local function inner(): number
		return math.min(WIDTH, wide:get()) - 2
	end
	local function tall(): number
		return math.floor(inner() * PICTURE + 0.5)
	end

	local mounted = ui.use_state(open:peek())
	-- (Its own clock, not a tween of the height: the card follows a resize at once.)
	local unfolded = ui.use_state(if open:peek() then 1 else 0)
	ui.effect(function()
		local on = open:get()
		if on then
			mounted:set(true)
		elseif not mounted:peek() then
			return
		end
		anime.animate(unfolded, {
			value = if on then 1 else 0,
			duration = motion.ms(FOLD_MS),
			ease = EASE,
			onComplete = function()
				if not open:peek() then
					mounted:set(false)
				end
			end,
		})
	end)
	local seen = motion.tween(open, { from = 0, to = 1, duration = FADE_MS, ease = "linear" })

	-- The step whose picture shows: the one looked at, else the newest; without one of its own, the last before it.
	local function pictured(): any?
		local all, upto = steps(), at:get() or math.huge
		for i = #all, 1, -1 do
			if all[i].picture and all[i].seq <= upto then
				return all[i]
			end
		end
		return nil
	end
	local picture = ui.use_state(nil :: string?)
	-- A scroll that goes on has no picture until it ends again: what shows stays, or the card would jump back a step.
	local newest, of = -1, nil :: string?
	ui.effect(function()
		local step, t = if mounted:get() then pictured() else nil, props.turn:get()
		if not (step and t) then
			return
		end
		if t ~= of then
			newest, of = -1, t
		end
		if at:get() == nil then
			if step.seq < newest then
				return
			end
			newest = step.seq
		end
		-- (By its end too: it is then another picture under the same number.)
		local ended = step.endedMs or 0
		local wanted = `control/{chat}/{t}/{step.seq}/{ended}`
		local come = PICTURES:get()[wanted]
		if come == nil then
			M.host.picture(chat, t, step.seq, ended)
		elseif come.w then
			picture:set(wanted)
		end
	end)

	local function row(): Node
		local function face(): string
			local now = state:get()
			if now == "held" then
				return "user-rounded"
			elseif now == "running" then
				return "computer-cursor"
			end
			return if browser() then "global" else "lucide-monitor"
		end
		local function head(): string
			local now = state:get()
			if now == "done" and not unused() then
				return s("used", { name = named() or kind() })
			end
			return if now == "stopped" then s("stopped") else kind()
		end
		local function count(): string
			local n = finished()
			return if n > 0 then s("steps", { n = n }) else ""
		end
		local function said(): string
			local now = state:get()
			if now == "asking" then
				return waiting()
			elseif over() then
				local all = steps()
				local from, to = all[1], all[#all]
				if not from then
					return ""
				end
				return s("took", { steps = count(), time = locale.elapsed(((to.endedMs or to.startedMs) - from.startedMs) / 1000) })
			elseif open:get() then
				return named() or ""
			end
			return if now == "held" then s("yours") else doing()
		end
		return ui.row {
			id = `control-row-{message}`,
			w_full = true,
			min_h = 28,
			gap = "$space.2",
			items = "center",
			color = "$text.secondary",
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			ui.div {
				shrink = 0,
				color = function(): string
					return if state:get() == "running" then "$accent" else "$text.secondary"
				end,
				Icon { name = face :: any, size = 15 },
			},
			ui.text { head, literal = true, shrink = 0, wrap = false, weight = "$font.weight.medium", color = "$text.primary" },
			ui.text { said, id = `control-said-{message}`, literal = true, grow = 1, min_w = 0, wrap = false, truncate = true },
			ui.show(function(): boolean
				return not over() and count() ~= ""
			end, ui.text { count, shrink = 0, wrap = false, tabular = true, text_size = "$font.size.sm" }),
			ui.presence(function(): string
				if not has_card() then
					return if state:get() == "running" then "stop" else ""
				end
				local where = shown:get()
				local parts = if not over() and where == "hidden" then "stop " else ""
				if where == "panel" then
					return parts .. "chat"
				end
				-- (Only the chat's own page can go to the panel: an older turn's is gone, an app or another device has none here, nor is a closed tab or another window's.)
				local movable = browser() and current() and not away() and (not stage.has or stage.has(chat))
				return parts .. (if movable then "panel " else "") .. (if where == "card" then "hide" else "show")
			end, function(which: string): Node
				local out: { [any]: any } = { shrink = 0, items = "center" }
				for part in string.gmatch(which, "%a+") do
					if part == "stop" then
						table.insert(out, small(`control-stop-{message}`, s("stop"), 26, 24, stop, Icon { name = "stop", size = 14 }))
					elseif part == "panel" then
						table.insert(out, small(`control-panel-{message}`, s("open_in_panel"), 26, 24, function()
							move("panel")
						end, glyph(PANEL)))
					elseif part == "chat" then
						table.insert(out, small(`control-chat-{message}`, s("show_in_chat"), 26, 24, show, glyph(TO_CHAT)))
					else
						local hides = part == "hide"
						table.insert(out, small(`control-{part}-{message}`, s(part), 26, 24, if hides then hide else show, ui.div {
							rotate = if hides then 180 else 0,
							Icon { name = "lucide-chevron-down", size = 14 },
						}))
					end
				end
				return ui.row(out)
			end, { shrink = 0 }),
		}
	end

	local in_view = ui.use_state(false)
	local function still(): Node
		return ui.presence(function(): string?
			return picture:get()
		end, function(src: string): Node
			local size = PICTURES:peek()[src] or { w = 1000, h = 620 }
			-- A page keeps its width and shows its top; a window shows whole.
			local function scale(): number
				local w = inner() / size.w
				return if browser() then w else math.min((inner() - 32) / size.w, (tall() - 28) / size.h)
			end
			return ui.row {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				overflow = "hidden",
				justify = "center",
				items = if browser() then "start" else "center",
				ui.image {
					src = `host:{src}`,
					w = function(): number
						return size.w * scale()
					end,
					h = function(): number
						return size.h * scale()
					end,
					shrink = 0,
					rounded = if browser() then nil else "$zeron.corner.10",
					overflow = "hidden",
					fit = "fill",
					aria_hidden = true,
				},
			}
		end, { absolute = true, left = 0, right = 0, top = 0, bottom = 0 })
	end
	local function page(): Node
		return ui.presence(function(): string
			if over() or not browser() or not current() or away() or not stage.view or not open:get() or not in_view:get() then
				return ""
			end
			return if stage.flight and stage.flight(chat) ~= nil then "flight" else "page"
		end, function(which: string): Node
			if which == "page" and stage.view then
				return stage.view(chat, { w = inner, h = tall })
			elseif which == "flight" and stage.flight then
				return ui.image { src = stage.flight(chat) :: any, w_full = true, h_full = true, fit = "cover", aria_hidden = true }
			end
			return ui.div {}
		end, { absolute = true, left = 0, right = 0, top = 0, bottom = 0 })
	end
	local function screen(): Node
		return ui.div {
			id = `control-screen-{message}`,
			w_full = true,
			h = tall,
			shrink = 0,
			relative = true,
			overflow = "hidden",
			bg = "$hover",
			on_visible = function(visible: boolean)
				in_view:set(visible)
			end,
			still(),
			-- A picture is not the thing itself: a press on it takes over, as one on the page does.
			ui.show(function(): boolean
				return state:get() == "running" and not away()
			end, ui.button {
				id = `control-take-{message}`,
				label = s("take_over"),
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
					hold(true)
				end,
			}),
			page(),
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				border = 2,
				border_color = "$accent",
				rounded_tl = "$zeron.corner.13",
				rounded_tr = "$zeron.corner.13",
				opacity = motion.tween(ui.computed(function(): boolean
					return state:get() == "running"
				end), { from = 0, to = 0.75, duration = FOLD_MS, ease = "linear" }),
			},
		}
	end

	local function replay(): Node
		local list = ui.computed(steps)
		return ui.row {
			id = `control-replay-{message}`,
			grow = 1,
			min_w = 0,
			h = 28,
			gap = ui.raw(3, "the mockup's replay"),
			items = "center",
			ui.each(list, function(step: any): Node
				local function mine(): boolean
					return at:get() == step.seq
				end
				return ui.button {
					class = "control-replay-step",
					label = step.label,
					grow = 1,
					min_w = 0,
					w = 0,
					h = 28,
					p = 0,
					rounded = 0,
					items = "center",
					bg = "#00000000",
					hover = { bg = "#00000000" },
					active = { bg = "#00000000" },
					focus = control.ring,
					on_hover = function(inside: boolean)
						if inside then
							at:set(step.seq)
						end
					end,
					on_click = function()
						at:set(step.seq)
					end,
					ui.div {
						w_full = true,
						h = motion.tween(ui.computed(mine), { from = 4, to = 8, duration = 100 }),
						rounded = "$zeron.corner.2",
						bg = function(): string
							return if mine() then "$accent" else "$zeron.control.step"
						end,
					},
				}
			end, {
				key = function(step: any): string
					return tostring(step.seq)
				end,
			}),
		}
	end
	local function bar(): Node
		return ui.row {
			id = `control-bar-{message}`,
			w_full = true,
			h = BAR,
			shrink = 0,
			relative = true,
			pl = "$space.3",
			pr = ui.raw(6, "the mockup's bar"),
			gap = "$space.2",
			items = "center",
			border_sides = { 1, 0, 0, 0 },
			border_color = "$border.subtle",
			text_size = "$font.size.md",
			line_height = "$font.line.md",
			ui.show(function(): boolean
				return not over()
			end, M.Marks(steps, function(): boolean
				return state:get() == "running"
			end)),
			ui.presence(state, function(now: string): Node
				local icon, ink, said = "computer-cursor", "$accent", doing
				if now == "done" then
					icon, ink = "lucide-check", "$success"
					said = function(): string
						local step = looked_at()
						return if step then step.label else s("done", { n = finished() })
					end
				elseif now == "held" then
					icon, ink = "user-rounded", "$text.primary"
					said = function(): string
						return s("yours")
					end
				elseif now == "stopped" then
					icon, ink = "stop", "$text.primary"
					said = function(): string
						return s("stopped_by_you")
					end
				elseif now == "asking" then
					said = waiting
				end
				local out: { [any]: any } = {
					w_full = true,
					h = BAR,
					gap = "$space.2",
					items = "center",
					ui.div { shrink = 0, color = ink, Icon { name = icon :: any, size = 15 } },
					ui.text { said, literal = true, grow = if now == "done" then nil else 1, w = if now == "done" then "52%" else nil, shrink = if now == "done" then 0 else 1, min_w = 0, wrap = false, truncate = true, color = "$text.primary" },
				}
				if now == "done" then
					table.insert(out, replay())
				elseif now == "held" and not away() then
					table.insert(out, worded(`control-back-{message}`, s("give_back"), true, function()
						hold(false)
					end))
				elseif now == "running" or now == "asking" then
					if now == "running" and not away() then
						table.insert(out, worded(`control-over-{message}`, s("take_over"), false, function()
							hold(true)
						end))
					end
					table.insert(out, small(`control-end-{message}`, s("stop"), 28, 28, stop, Icon { name = "stop", size = 14 }))
				end
				return ui.row(out)
			end, { grow = 1, min_w = 0 }),
		}
	end

	return ui.column {
		class = "control",
		w_full = true,
		min_w = 0,
		on_resize = function(size: { w: number, h: number })
			if math.abs(wide:peek() - size.w) >= 0.5 then
				wide:set(size.w)
			end
		end,
		ui.show(function(): boolean
			return not unused() or mounted:get()
		end, row()),
		ui.show(mounted, ui.column {
			w_full = true,
			overflow = "hidden",
			h = function(): number
				return unfolded:get() * (GAP + tall() + BAR + 2)
			end,
			opacity = seen,
			ui.column {
				id = `control-card-{message}`,
				role = "group",
				label = kind,
				mt = "$space.2",
				w = function(): number
					return inner() + 2
				end,
				shrink = 0,
				overflow = "hidden",
				rounded = "$zeron.corner.14",
				border = 1,
				border_color = "$border.subtle",
				bg = "$zeron.control.bg",
				on_hover = function(inside: boolean)
					hovered:set(inside)
				end,
				screen(),
				bar(),
			},
		}),
	}
end)

return M
