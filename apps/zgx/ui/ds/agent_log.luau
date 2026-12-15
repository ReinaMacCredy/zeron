--!strict
-- What agents did, as a log (affectUI's Agent Activity Log, drawn in zgx):
-- a row a step, each agent in a lane of its own. A fork wire leaves a lane
-- for a new one and a merge wire brings it back; each is drawn as it arrives,
-- a spark running down it, then the row's dot pops in, and the row still
-- running pulses until it settles.
--
-- `AgentLog.Log { items = state, wide = fn }`, with `AgentLog.Sum { items }` for its
-- head: items arrive in order and keep their ids; those there when it
-- mounts show at rest.
local svgs = require("@self/icon_svgs")
local locale = require("@self/locale")
local look = require("@self/look")
local motion = require("@self/motion")

local M = {}

-- `ref` is what the Log's `open` is given on a click; nil draws a chip that opens nothing.
export type Chip = { icon: string, label: string, ref: string? }
export type Item = {
	id: string,
	-- A heading over the rows after it; nothing else of the item is read.
	group: string?,
	lane: number?,
	-- The agent's name; nil for a system row, `action` alone in the ink.
	who: string?,
	action: string?,
	chip: Chip?,
	after: string?,
	badge: { text: string, failed: boolean? }?,
	quote: string?,
	-- A question with buttons; the Log's `pick` gets `ref` and the button's index.
	ask: { options: { string }, ref: string }?,
	answer: string?,
	-- Seconds since the epoch; a row without one shows no time.
	at: number?,
	running: boolean?,
	failed: boolean?,
	-- Lanes this row opens (fork) and lanes that end in it (merge).
	fork: { number }?,
	merge: { number }?,
	-- Its own lane ends here, with no merge: a later row may take the lane.
	ends: boolean?,
}
export type Props = {
	items: any,
	-- Room for the time beside each row and the task in the head; else the
	-- time goes under the row's line (affectUI's narrow form).
	wide: () -> boolean,
	max_h: number?,
	open: ((ref: string) -> ())?,
	pick: ((ref: string, i: number) -> ())?,
}

local LINE, PAD, LANE, X0, R = 24, 12, 14, 5, 4
local GUTTER = 24
local EASE = "cubicBezier(.32,.72,.24,1)"
local DRAW_MS, SPARK_MS, POP_DELAY, POP_MS = 360, 486, 288, 160
local ENTER_MS, GUTTER_MS, PULSE_MS, LIVE_MS = 240, 260, 1400, 1100
local WHY = "affectUI's activity log"

-- The marks' 3×3 patterns and inks, a lane each, as the mockup's agents.
local PATTERNS = { { 1, 1, 1, 0, 1, 0, 1, 0, 1 }, { 1, 0, 1, 1, 1, 1, 0, 0, 0 }, { 1, 0, 1, 1, 0, 1, 1, 1, 1 } }
local INKS = { "#3b82f6", "#8b5cf6", "#e5488e", "#14b8a6", "#f59e0b" }

local function mark_svg(lane: number): string
	local p = PATTERNS[lane % #PATTERNS + 1]
	local ink = INKS[lane % #INKS + 1]
	local out = { '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">' }
	for i, on in p do
		if on == 1 then
			local c, r = (i - 1) % 3, (i - 1) // 3
			table.insert(out, string.format('<rect x="%g" y="%g" width="3" height="3" rx=".5" fill="%s"/>', 2 + c * 4.5, 2 + r * 4.5, ink))
		end
	end
	table.insert(out, "</svg>")
	return table.concat(out)
end

-- Scales the colour's own alpha: a theme ink arrives as #rrggbbaa.
local function hex_alpha(color: string, a: number): string
	local rgb = string.sub(color, 1, 7)
	local own = if #color == 9 then (tonumber(string.sub(color, 8, 9), 16) or 255) / 255 else 1
	return rgb .. string.format("%02x", math.clamp(math.floor(own * a * 255 + 0.5), 0, 255))
end

local function eased(t: number, x1: number, y1: number, x2: number, y2: number): number
	return motion.bezier(math.clamp(t, 0, 1), x1, y1, x2, y2) or 0
end

local function x_of(lane: number): number
	return X0 + LANE * lane
end

type Wire = { id: string, owner: string, kind: string, l0: number, y0: number, l1: number, y1: number }
type Dot = { id: string, lane: number, y: number, head: boolean, failed: boolean, running: boolean }

local function wire_path(w: Wire): any
	local x0, y0, x1, y1 = x_of(w.l0), w.y0, x_of(w.l1), w.y1
	-- Wires stop short of the dots, the gap affectUI draws as a ring in the
	-- card's colour, which a glass card has no one colour for.
	local p = ui.path():move(x0, y0 + R + 1)
	if w.kind == "fork" then
		return p:line(x0, y0 + 9):cubic(x0, y0 + 18.9, x1, y0 + 18, x1, y0 + 27):line(x1, y1 - R - 1)
	elseif w.kind == "merge" then
		return p:line(x0, y1 - 27):cubic(x0, y1 - 18, x1, y1 - 18.9, x1, y1 - 9):line(x1, y1 - R - 1)
	end
	return p:line(x1, y1 - R - 1)
end

-- The rows' heights as measured, and where each row's dot sits from them.
local function layout(items: { Item }, heights: { [string]: number }): ({ Wire }, { Dot }, number)
	local wires: { Wire } = {}
	local dots: { Dot } = {}
	local last: { [number]: { id: string, y: number } } = {}
	local forks: { [number]: { id: string, y: number, lane: number } } = {}
	local y, top_lane = 0, 0
	for _, it in items do
		local h = heights[it.id] or (if it.group then 30 else LINE + PAD)
		if not it.group then
			local lane = it.lane or 0
			top_lane = math.max(top_lane, lane)
			local cy = y + LINE / 2
			local prev = last[lane]
			if prev then
				table.insert(wires, { owner = it.id, id = `{it.id}:line`, kind = "line", l0 = lane, y0 = prev.y, l1 = lane, y1 = cy })
			elseif forks[lane] then
				local f = forks[lane]
				table.insert(wires, { owner = it.id, id = `{it.id}:fork`, kind = "fork", l0 = f.lane, y0 = f.y, l1 = lane, y1 = cy })
				forks[lane] = nil
			end
			for _, m in it.merge or {} do
				local from = last[m]
				if from and m ~= lane then
					table.insert(wires, { owner = it.id, id = `{it.id}:merge:{m}`, kind = "merge", l0 = m, y0 = from.y, l1 = lane, y1 = cy })
					last[m] = nil
				end
			end
			for _, f in it.fork or {} do
				forks[f] = { id = it.id, y = cy, lane = lane }
			end
			last[lane] = if it.ends then nil else { id = it.id, y = cy }
			table.insert(dots, { id = it.id, lane = lane, y = cy, head = false, failed = it.failed == true, running = it.running == true })
		end
		y += h
	end
	if #dots > 0 then
		dots[#dots].head = true
	end
	return wires, dots, top_lane
end

local function chip_span(chip: Chip, open: ((ref: string) -> ())?): any
	local ref = chip.ref
	return ui.span {
		-- No-break spaces keep a chip on one line, as affectUI's inline-flex does.
		(string.gsub(chip.label, " ", "\u{A0}")),
		color = "$text.primary",
		text_size = ui.raw(12.5, WHY),
		bg = "$hover",
		radius = if look.square:get() then 0 else ui.raw(6, WHY),
		padding = { 6.5, 3 },
		icon = { code = (svgs :: any)[chip.icon] or svgs.document, size = 13, gap = 5, tint = "$text.secondary" },
		on_click = if ref and open then function()
			open(ref)
		end else nil,
	}
end

local function line_of(it: Item, props: Props): Node
	local runs: { [any]: any } = {}
	if it.who then
		table.insert(runs, ui.span { it.who, color = "$text.primary", weight = 500, icon = { code = mark_svg(it.lane or 0), size = 16, gap = 6 } })
		table.insert(runs, ui.span { " " .. (it.action or ""), color = "$text.secondary" })
	else
		table.insert(runs, ui.span { it.action or "", color = "$text.primary", weight = 500 })
	end
	if it.chip then
		table.insert(runs, " ")
		table.insert(runs, chip_span(it.chip, props.open))
	end
	if it.after then
		table.insert(runs, ui.span { " " .. it.after, color = "$text.secondary" })
	end
	if it.badge and not it.running then
		table.insert(runs, " ")
		table.insert(runs, ui.span {
			it.badge.text,
			text_size = 12,
			weight = 500,
			color = if it.badge.failed then "$zeron.tone.danger.ink" else "$zeron.tone.success.ink",
			bg = if it.badge.failed then "$zeron.tone.danger.wash" else "$zeron.tone.success.wash",
			radius = if look.square:get() then 0 else ui.raw(6, WHY),
			padding = { 7, 2 },
		})
	end
	runs.text_size = "$font.size.md"
	runs.line_height = LINE
	runs.wrap = true
	runs.w_full = true
	runs.min_w = 0
	return ui.rich(runs)
end

local function signature(it: Item): string
	local b = it.badge
	return table.concat({
		it.who or "",
		it.action or "",
		if it.chip then it.chip.label else "",
		it.after or "",
		if b and not it.running then b.text .. tostring(b.failed) else "",
		it.quote or "",
		if it.ask then table.concat(it.ask.options, "\31") else "",
		it.answer or "",
	}, "\30")
end

local function body_of(it: Item, props: Props): Node
	local parts: { [any]: any } = { line_of(it, props) }
	if it.quote then
		table.insert(parts, ui.text {
			it.quote,
			literal = true,
			wrap = true,
			w_full = true,
			mt = ui.raw(6, WHY),
			mb = ui.raw(2, WHY),
			px = ui.raw(12, WHY),
			py = ui.raw(8, WHY),
			rounded = "$zeron.corner.8",
			bg = "$hover",
			color = "$text.primary",
			text_size = "$font.size.md",
			line_height = 20,
		})
	end
	local ask = it.ask
	if ask then
		local buttons: { Node } = {}
		for i, label in ask.options do
			local primary = i == 1
			table.insert(buttons, ui.button {
				h = ui.raw(26, WHY),
				px = ui.raw(11, WHY),
				rounded = "$zeron.corner.7",
				bg = if primary then "$zeron.primary.bg" else "$zeron.secondary.bg",
				color = if primary then "$zeron.primary.text" else "$text.primary",
				text_size = ui.raw(12.5, WHY),
				weight = "$font.weight.medium",
				cursor = "pointer",
				hover = { opacity = 0.85 },
				active = { scale = 0.97 },
				on_click = function()
					if props.pick then
						props.pick(ask.ref, i)
					end
				end,
				ui.text { label, literal = true, wrap = false },
			})
		end
		table.insert(parts, ui.row { wrap = true, gap = ui.raw(6, WHY), mt = ui.raw(8, WHY), table.unpack(buttons) })
	end
	if it.answer then
		table.insert(parts, ui.text { it.answer, literal = true, wrap = true, mt = ui.raw(2, WHY), text_size = "$font.size.sm", line_height = 20, color = "$text.tertiary" })
	end
	parts.w_full = true
	parts.min_w = 0
	return ui.column(parts)
end

M.Log = ui.component(function(props: Props): Node
	local reduced = motion.reduced_now()
	local items = props.items
	local heights = ui.use_state({} :: { [string]: number })
	local tick = ui.use_state(0)
	local born: { [string]: number } = {}
	local seen: { [string]: boolean } = {}
	for _, it in items:peek() do
		seen[it.id] = true
	end
	local busy_until, driving = 0, false
	local function drive()
		if driving then
			return
		end
		local left = busy_until - ui.now()
		if left <= 0 then
			return
		end
		driving = true
		anime.animate(tick, {
			value = { 0, 1 },
			duration = math.max(left, 50),
			ease = "linear",
			onComplete = function()
				driving = false
				drive()
			end,
		})
	end
	local function kick(ms: number)
		busy_until = math.max(busy_until, ui.now() + motion.ms(ms))
		drive()
	end
	local function age(id: string): number?
		local at = born[id]
		return if at then ui.now() - at else nil
	end

	local geometry = ui.computed(function(): any
		local wires, dots, top_lane = layout(items:get(), heights:get())
		return { wires = wires, dots = dots, top_lane = top_lane }
	end)
	-- What arrives after it mounts draws in; the rest is at rest.
	ui.effect(function()
		local g = geometry:get()
		local now = ui.now()
		local fresh = false
		for _, w in g.wires do
			if not seen[w.owner] and not born[w.id] then
				born[w.id] = now
				fresh = true
			end
		end
		for _, d in g.dots do
			if not seen[d.id] and not born["dot:" .. d.id] then
				born["dot:" .. d.id] = now
				fresh = true
			end
		end
		if fresh and not reduced then
			kick(math.max(SPARK_MS, POP_DELAY + POP_MS) + 40)
		end
	end)
	local gutter = ui.computed(function(): number
		return GUTTER + LANE * geometry:get().top_lane
	end)

	local function ink(name: string): string
		return (ui.theme.get(name) :: any) :: string
	end

	local rail = ui.canvas {
		absolute = true,
		left = 0,
		top = 0,
		bottom = 0,
		w = ui.computed(function(): number
			return x_of(geometry:get().top_lane) + R + 4
		end),
		pointer_events = "none",
		draw = function(c: any)
			tick:get()
			local g = geometry:get()
			local kind = ui.theme.kind()
			local link = hex_alpha(ink("info"), if kind == "light" or kind == "high-contrast-light" then 0.55 else 0.8)
			local head = ink("info")
			local k = math.max(motion.ms(1000) / 1000, 0.001)
			for _, w in g.wires do
				local a = age(w.id)
				local path = wire_path(w)
				if a and not reduced and a < (SPARK_MS + 40) * k then
					local t = eased(a / (DRAW_MS * k), 0.45, 0, 0.25, 1)
					if t > 0 then
						c:stroke(path, link, 1.5, { cap = "round", draw = t })
					end
					local s = eased(a / (SPARK_MS * k), 0.45, 0, 0.25, 1)
					for i = 1, 10 do
						local from = 1.5 * s - 0.05 * i
						local to = from + 0.05
						if to > 0 and from < 1 then
							c:stroke(wire_path(w), hex_alpha(head, (11 - i) / 10), 1.5, { draw = { math.max(from, 0), math.min(to, 1) } })
						end
					end
				else
					c:stroke(path, link, 1.5, { cap = "round" })
				end
			end
			for _, d in g.dots do
				local a = age("dot:" .. d.id)
				local grown = 1
				if a and not reduced then
					grown = math.max(eased((a - POP_DELAY * k) / (POP_MS * k), 0.32, 0.72, 0.24, 1), 0)
				end
				local scale, alpha = 0.3 + 0.7 * grown, grown
				if alpha > 0 then
					local fill = if d.failed then ink("danger") elseif d.head then head else link
					c:circle(x_of(d.lane), d.y, (R - 1) * scale, hex_alpha(fill, alpha))
				end
			end
		end,
	}

	-- The running row's pulse: a ring that grows from its dot and fades, a
	-- loop the engine plays without the drawing above running again.
	local pulse = ui.presence(function(): string?
		local g = geometry:get()
		local d = g.dots[#g.dots]
		return if d and d.running and not reduced then `{d.id}@{d.lane}@{d.y}` else nil
	end, function(key: string): Node
		local lane, y = string.match(key, "@(%d+)@([%d%.%-]+)$")
		local cx, cy = x_of(tonumber(lane) or 0), tonumber(y) or 0
		return ui.div {
			absolute = true,
			left = cx - R,
			top = cy - R,
			w = R * 2,
			h = R * 2,
			rounded = "$radius.full",
			bg = "$info",
			pointer_events = "none",
			scale = ui.loop { from = 1, to = 2.6, duration = PULSE_MS, yoyo = false, ease = "out(2)" },
			opacity = ui.loop { from = 0.35, to = 0, duration = PULSE_MS, yoyo = false, ease = "out(2)" },
		}
	end)

	-- Rows report their heights one by one as they lay out; written one key
	-- at a time, each write re-ran the layout of every row, quadratic in a
	-- long chat's log. They land together, once a frame.
	local pending: { [string]: number }? = nil
	local function measure(id: string, h: number)
		local now = pending
		if not now then
			now = {}
			pending = now
			ui.after(0, function()
				pending = nil
				local next = table.clone(heights:peek())
				for k, v in now do
					next[k] = v
				end
				heights:set(next)
			end)
		end
		now[id] = h
	end
	-- An each with enter motion builds a row once per key and passes no item
	-- state, so a row reads its current item here.
	local by_id = ui.computed(function(): { [string]: Item }
		local out: { [string]: Item } = {}
		for _, x in items:get() do
			out[x.id] = x
		end
		return out
	end)
	local function row(it: Item): Node
		-- Its own item, so a new row restyles this one only when its item changed.
		local mine = ui.computed(function(): Item
			return by_id:get()[it.id] or it
		end)
		local function now(): Item
			return mine:get()
		end
		local function measured(size: { w: number, h: number })
			local h = math.floor(size.h * 2 + 0.5) / 2
			local was = if pending and pending[it.id] then pending[it.id] else heights:peek()[it.id]
			if was ~= h then
				measure(it.id, h)
			end
		end
		if it.group then
			return ui.column {
				w_full = true,
				on_resize = measured,
				pt = function(): number
					local list = items:get()
					for i, x in list do
						if x.id == it.id then
							return if i > 1 and not list[i - 1].group then ui.raw(10, WHY) else ui.raw(6, WHY)
						end
					end
					return ui.raw(6, WHY)
				end,
				pb = ui.raw(6, WHY),
				pl = motion.tween(gutter, { duration = GUTTER_MS, ease = EASE }),
				ui.text { it.group, literal = true, truncate = true, text_size = "$font.size.sm", weight = "$font.weight.medium", line_height = 18, color = "$text.tertiary" },
			}
		end
		local time = function(): string
			local at = now().at
			return if at then locale.clock(at) else ""
		end
		return ui.row {
			class = "agent-log-entry",
			w_full = true,
			on_resize = measured,
			pb = ui.raw(PAD, WHY),
			gap = ui.raw(12, WHY),
			items = "start",
			pl = motion.tween(gutter, { duration = GUTTER_MS, ease = EASE }),
			ui.column {
				grow = 1,
				min_w = 0,
				ui.presence(function(): string
					return signature(now())
				end, function(): Node
					return body_of(now(), props)
				end, { w_full = true }),
				ui.show(function(): boolean
					return not props.wide() and now().at ~= nil
				end, function(): Node
					return ui.text { time, wrap = false, tabular = true, text_size = "$font.size.sm", line_height = 18, color = "$text.tertiary" }
				end),
			},
			ui.show(function(): boolean
				return props.wide() and now().at ~= nil
			end, function(): Node
				return ui.text { time, wrap = false, tabular = true, shrink = 0, text_size = "$font.size.sm", line_height = LINE, color = "$text.tertiary" }
			end),
		}
	end

	local enter: any = if reduced
		then { opacity = { 0, 1 }, duration = motion.FADE }
		else { opacity = { 0, 1 }, y = { 4, 0 }, blur = { 4, 0 }, duration = ENTER_MS, ease = EASE }

	return ui.column {
		class = "agent-log",
		w_full = true,
		min_h = 0,
		ui.scroll {
			id = "agent-log-scroll",
			w_full = true,
			-- A scroll takes the room it is given, so it is sized to its rows.
			h = motion.tween(
				ui.computed(function(): number
					local list, measured = items:get(), heights:get()
					if #list == 0 then
						return 0
					end
					local total = 20
					for _, it in list do
						total += measured[it.id] or (if it.group then 30 else LINE + PAD)
					end
					return math.min(total, props.max_h or 440)
				end),
				{ duration = GUTTER_MS, ease = EASE }
			),
			follow = true,
			fade = { 10, 10 },
			ui.column {
				relative = true,
				w_full = true,
				px = function(): number
					return if props.wide() then ui.raw(16, WHY) else ui.raw(14, WHY)
				end,
				pt = ui.raw(6, WHY),
				pb = ui.raw(14, WHY),
				ui.div {
					relative = true,
					w_full = true,
					rail,
					pulse,
					ui.each(items, row, {
						w_full = true,
						key = function(it: Item): string
							return it.id
						end,
						enter = enter,
					}),
				},
			},
		},
	}
end)

-- The head's tally: the rows so far, or a live Working while one runs.
M.Sum = ui.component(function(props: { items: any }): Node
	local reduced = motion.reduced_now()
	local items = props.items
	local count = ui.computed(function(): number
		local n = 0
		for _, it in items:get() do
			if not it.group then
				n += 1
			end
		end
		return n
	end)
	local working = ui.computed(function(): boolean
		for _, it in items:get() do
			if it.running then
				return true
			end
		end
		return false
	end)
	return ui.presence(function(): string
		return if working:get() then "working" else "count"
	end, function(which: string): Node
		if which == "working" then
			return ui.text {
				locale.t("ds.agent_log.working"),
				wrap = false,
				text_size = "$font.size.sm",
				color = "$text.secondary",
				opacity = if reduced then 1 else ui.loop { from = 1, to = 0.45, duration = LIVE_MS / 2, ease = "inOut(2)" },
			}
		end
		return ui.text {
			function(): string
				return locale.s("ds.agent_log.events", { n = count:get() })
			end,
			wrap = false,
			tabular = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		}
	end, { enter = { opacity = { 0, 1 }, duration = 150 }, exit = { opacity = 0, duration = 100 } })
end)

return M
