local ink = require("@self/visual_ink")

export type Props = {
	data: () -> any,
	height: number,
	label: string?,
}

local PAD_TOP, PAD_RIGHT, LABEL_GAP, X_LABELS = 8, 6, 8, 22
local PAD_TICKS = 12
-- How much of the width the names of bars across may take before they go over their bars, and the
-- least a crowded band's bar gets: the chart grows for its names, up to GROWN (as crates/mobile's).
local NAMES_SHARE, BAND_GAP, BAR_LEAST, GROWN, NAME_LINES = 0.35, 6, 8, 900, 6
local DOT = 8

local function fade(color: any, alpha: number): any
	if type(color) == "table" then
		local c = table.clone(color)
		c.alpha = (c.alpha or 1) * alpha
		return c
	end
	return { token = color or "chart1", alpha = alpha }
end

local function n(token: string, fallback: number): number
	local v = ui.theme.get(token)
	return if type(v) == "number" then v else fallback
end

local function value_at(s: any, i: number): number?
	local v = s.values and s.values[i]
	return if type(v) == "number" then v else nil
end

-- A drawing's own `c:measure_text` while it draws, as its text is drawn.
type Measure = (text: string, opts: any) -> (number, number)
local function mounted(text: string, opts: any): (number, number)
	local size = ui.measure_text(text, { size = opts.size, tabular = opts.tabular, line_height = opts.line_height, max_w = opts.width })
	return size.w, size.h
end

local function widest(texts: { any }, size: number, measure: Measure): number
	local most = 0
	for _, text in texts do
		most = math.max(most, (measure(tostring(text), { size = size, tabular = true })))
	end
	return most
end

-- Every how many ticks one is labelled, so no two labels touch, counted from zero where there is one.
-- `ends` is the room past the plot: a label wider than that leans inwards.
local function labelled(ticks: { number }, labels: { string }, size: number, step: number, ends: number, measure: Measure): (i: number) -> boolean
	local label = widest(labels, size, measure)
	local every = math.max(1, math.ceil((label + math.max(0, label / 2 - ends) + LABEL_GAP) / math.max(step, 1)))
	local from = table.find(ticks, 0) or 1
	return function(i: number): boolean
		return math.abs(i - from) % every == 0
	end
end

type Names = { above: boolean, left: number, wrap: number?, lines: number, height: number }

-- Where the names of a chart this wide go, and the height it takes for them.
local function names_of(d: any, w: number, height: number, size: number, measure: Measure): Names
	local cats, series = d.x or {}, d.series or {}
	local count = #cats
	for _, s in series do
		count = math.max(count, #(s.values or {}))
	end
	local line = math.ceil(size * 1.45)
	if d.horizontal == true then
		local names = widest(cats, size, measure)
		local above = names > w * NAMES_SHARE
		local bars = BAR_LEAST * (if d.stacked == true then 1 else math.max(1, #series))
		local band = (if above then line + bars else math.max(line, bars)) + BAND_GAP
		local need = math.min(count * band + PAD_TOP + X_LABELS, GROWN)
		return { above = above, left = if above then 0 else names + LABEL_GAP, lines = 1, height = math.max(height, need) }
	end
	local left = widest((d.yaxis or {}).labels or {}, size, measure) + LABEL_GAP
	local room = math.max(1, w - left - PAD_RIGHT) / math.max(1, count) - BAND_GAP
	local lines, wrap = 1, nil
	if (d.type or "bar") == "bar" and widest(cats, size, measure) > room - BAND_GAP then
		local words = {}
		for _, name in cats do
			for word in string.gmatch(tostring(name), "%S+") do
				table.insert(words, word)
			end
		end
		if widest(words, size, measure) <= room then
			local tall = 0
			for _, name in cats do
				local _, h = measure(tostring(name), { size = size, line_height = line, width = room })
				tall = math.max(tall, h)
			end
			local n_lines = math.round(tall / line)
			if n_lines <= NAME_LINES then
				lines, wrap = n_lines, room
			end
		end
	end
	return { above = false, left = left, wrap = wrap, lines = lines, height = height + (lines - 1) * line }
end

return ui.component(function(props: Props): Node
	local hovered = ui.use_state(0)
	local plot = ui.ref()
	local geometry = { left = 0, top = 0, w = 0, h = 0, n = 0, horizontal = false }

	local function data(): any
		return props.data() or {}
	end

	local function draw(c: any, w: number, h: number)
		local d = data()
		local series = d.series or {}
		local kind = d.type or "bar"
		local y = d.yaxis or { lo = 0, hi = 1, ticks = {}, labels = {} }
		local horizontal = d.horizontal == true
		local cats = d.x or {}
		local count = #cats
		for _, s in series do
			count = math.max(count, #(s.values or {}))
		end
		local size = n("zeron.visual.text.xs.size", 12)
		local faint, grid, axis = "$text.tertiary", "$zeron.divider.subtle", "$zeron.divider.line"
		local function measure(text: string, opts: any): (number, number)
			return c:measure_text(text, opts)
		end
		local names = names_of(d, w, props.height, size, measure)
		local line_h = math.ceil(size * 1.45)
		local left = names.left
		local top, bottom = PAD_TOP, X_LABELS + (names.lines - 1) * line_h
		local right = if horizontal or kind == "scatter" then PAD_TICKS else PAD_RIGHT
		local pw, ph = math.max(1, w - left - right), math.max(1, h - top - bottom)
		geometry.left, geometry.top, geometry.w, geometry.h, geometry.n = left, top, pw, ph, count
		geometry.horizontal = horizontal
		geometry.scatter = kind == "scatter"
		local lo, hi = y.lo or 0, y.hi or 1
		local span = if hi - lo == 0 then 1 else hi - lo
		local function vy(v: number): number
			return top + ph - (v - lo) / span * ph
		end
		local function vx(v: number): number
			return left + (v - lo) / span * pw
		end
		local hover = hovered:get()
		-- A label under the plot, kept inside the drawing at its ends.
		local function under(label: string, x: number, color: any)
			local half = widest({ label }, size, measure) / 2
			c:text(label, math.max(half, math.min(x, w - half)), top + ph + 6, { size = size, color = color, align = "center", baseline = "top", tabular = true })
		end
		local function step_of(ticks: { number }, from: number, reach: number, room: number): number
			return if #ticks > 1 then (ticks[2] - ticks[1]) / reach * room else room
		end
		local ticks = y.ticks or {}
		local shown = if horizontal
			then labelled(ticks, y.labels or {}, size, step_of(ticks, lo, span, pw), math.min(left, right), measure)
			else function(_i: number): boolean
				return true
			end

		for i, t in ticks do
			local label = (y.labels or {})[i] or ""
			local line = if t == 0 then axis else grid
			if horizontal then
				local x = vx(t)
				c:rect(x - 0.5, top, 1, ph, line)
				if shown(i) then
					under(label, x, faint)
				end
			else
				local yy = vy(t)
				c:rect(left, yy - 0.5, pw, 1, line)
				c:text(label, left - LABEL_GAP, yy, { size = size, color = faint, align = "end", baseline = "middle", tabular = true })
			end
		end

		if kind == "scatter" then
			local xa = d.xaxis or { lo = 0, hi = 1, ticks = {}, labels = {} }
			local xlo, xhi = xa.lo or 0, xa.hi or 1
			local xspan = if xhi - xlo == 0 then 1 else xhi - xlo
			local function sx(v: number): number
				return left + (v - xlo) / xspan * pw
			end
			local x_ticks = xa.ticks or {}
			local x_shown = labelled(x_ticks, xa.labels or {}, size, step_of(x_ticks, xlo, xspan, pw), math.min(left, right), measure)
			for i, t in x_ticks do
				local x = sx(t)
				c:rect(x - 0.5, top, 1, ph, if t == 0 then axis else grid)
				if x_shown(i) then
					under((xa.labels or {})[i] or "", x, faint)
				end
			end
			for si, s in series do
				local color = ink.canvas(s.color or `chart{si}`)
				local pts = s.points or {}
				for i = 1, #pts - 1, 2 do
					c:circle(sx(pts[i]), vy(pts[i + 1]), 3.5, color)
				end
			end
			return
		end

		if count == 0 then
			return
		end
		local band = (if horizontal then ph else pw) / count
		local head = if names.above then line_h else 0
		local function ink_of(i: number): any
			return if hover == i then "$text.primary" else faint
		end
		if horizontal then
			local every = math.max(1, math.ceil(line_h / band))
			for i, label in cats do
				local from = top + (i - 1) * band
				if names.above then
					c:text(tostring(label), left, from + BAND_GAP / 2, { size = size, color = ink_of(i), baseline = "top" })
				elseif (i - 1) % every == 0 then
					c:text(tostring(label), left - LABEL_GAP, from + band / 2, { size = size, color = ink_of(i), align = "end", baseline = "middle" })
				end
			end
		elseif names.wrap then
			for i, label in cats do
				c:text(tostring(label), left + (i - 0.5) * band, top + ph + 6, {
					size = size,
					color = ink_of(i),
					align = "center",
					baseline = "top",
					width = names.wrap,
					line_height = line_h,
				})
			end
		else
			local every = math.max(1, math.ceil((widest(cats, size, measure) + 12) / band))
			for i, label in cats do
				if (i - 1) % every == 0 then
					under(tostring(label), left + (i - 0.5) * band, ink_of(i))
				end
			end
		end

		if kind == "bar" then
			local stacked = d.stacked == true
			local group = if head > 0 then math.max(1, band - head - BAND_GAP) else band * (if count > 24 then 0.86 else 0.68)
			local per = if stacked then group else group / math.max(1, #series)
			local gap = if stacked or #series < 2 then 0 else math.min(2, per * 0.15)
			local radius = math.min(3, per / 4)
			if hover > 0 and hover <= count then
				if horizontal then
					c:rect(left, top + (hover - 1) * band, pw, band, "$hover", 4)
				else
					c:rect(left + (hover - 1) * band, top, band, ph, "$hover", 4)
				end
			end
			for i = 1, count do
				local up, down = 0, 0
				for si, s in series do
					local v = value_at(s, i)
					if v then
						local a, b
						if stacked then
							if v >= 0 then
								a, b = up, up + v
								up += v
							else
								a, b = down + v, down
								down += v
							end
						else
							a, b = math.min(0, v), math.max(0, v)
						end
						local color = ink.canvas(s.color or `chart{si}`)
						local offset = if stacked then 0 else (si - 1) * per
						if horizontal then
							local y0 = top + (i - 1) * band + head + (band - head - group) / 2 + offset + gap / 2
							local x0, x1 = vx(math.max(a, lo)), vx(math.min(b, hi))
							c:rect(x0, y0, math.max(0, x1 - x0), math.max(1, per - gap), color, radius)
						else
							local x0 = left + (i - 1) * band + (band - group) / 2 + offset + gap / 2
							local y0, y1 = vy(math.min(b, hi)), vy(math.max(a, lo))
							c:rect(x0, y0, math.max(1, per - gap), math.max(0, y1 - y0), color, radius)
						end
					end
				end
			end
			return
		end

		local function cx(i: number): number
			return left + (i - 0.5) * band
		end
		local base: { number } = {}
		for i = 1, count do
			base[i] = 0
		end
		if hover > 0 and hover <= count then
			c:rect(cx(hover) - 0.5, top, 1, ph, "$zeron.faint")
		end
		local stacked = d.stacked == true and kind == "area"
		for si, s in series do
			local color = s.color or `chart{si}`
			local paint = ink.canvas(color)
			local tops: { number? } = {}
			for i = 1, count do
				local v = value_at(s, i)
				if v then
					tops[i] = if stacked then base[i] + v else v
				end
			end
			local runs: { { number } } = {}
			local run: { number }? = nil
			for i = 1, count do
				if tops[i] then
					if not run then
						run = {}
						table.insert(runs, run :: { number })
					end
					table.insert(run :: { number }, i)
				else
					run = nil
				end
			end
			for _, r in runs do
				if kind == "area" then
					local p = ui.path():move(cx(r[1]), vy(tops[r[1]] :: number))
					for k = 2, #r do
						p = p:line(cx(r[k]), vy(tops[r[k]] :: number))
					end
					for k = #r, 1, -1 do
						local under = if stacked then base[r[k]] else math.max(lo, math.min(0, hi))
						p = p:line(cx(r[k]), vy(under))
					end
					p = p:close()
					c:fill(p, ui.linear(0, top, 0, top + ph, { ink.hex(fade(color, 0.32)), ink.hex(fade(color, 0.04)) }))
				end
				if #r > 1 then
					local p = ui.path():move(cx(r[1]), vy(tops[r[1]] :: number))
					for k = 2, #r do
						p = p:line(cx(r[k]), vy(tops[r[k]] :: number))
					end
					c:stroke(p, paint, 2, { join = "round", cap = "round" })
				end
				if #r == 1 or (band >= 14 and kind == "line") then
					for _, i in r do
						c:circle(cx(i), vy(tops[i] :: number), if hover == i then 4 else 2.5, paint)
					end
				elseif hover > 0 and tops[hover] then
					c:circle(cx(hover), vy(tops[hover] :: number), 4, paint)
				end
			end
			if stacked then
				for i = 1, count do
					if tops[i] then
						base[i] = tops[i] :: number
					end
				end
			end
		end
	end

	local function pointer(e: any)
		local g = geometry
		if g.n <= 0 or g.scatter then
			return
		end
		local at = if g.horizontal then (e.local_y - g.top) / g.h else (e.local_x - g.left) / g.w
		local i = math.floor(at * g.n) + 1
		hovered:set(if at >= 0 and at < 1 then i else 0)
	end

	local function legend(): boolean
		local d = data()
		if d.legend == false then
			return false
		end
		for _, s in d.series or {} do
			if s.name and s.name ~= "" then
				return true
			end
		end
		return false
	end
	local function entries(): boolean
		return #(data().series or {}) > 1 or hovered:get() > 0
	end
	local resting = ui.use_state(0)
	local function category(): string
		local i = hovered:get()
		local d = data()
		return if i > 0 and d.x and d.x[i] then tostring(d.x[i]) else ""
	end
	local names = ui.computed(function(): { number }
		local out = {}
		for i in data().series or {} do
			table.insert(out, i)
		end
		return out
	end)
	local text_sm = { size = "$zeron.visual.text.sm.size", line = "$zeron.visual.text.sm.line" }
	return ui.column {
		class = "chart",
		w_full = true,
		gap = "$space.2",
		ui.show(
			legend,
			ui.row {
				class = "chart-legend",
				flex_wrap = true,
				items = "center",
				gap = "$space.4",
				min_h = function(): number
					return n("zeron.visual.text.sm.line", 20)
				end,
				h = function(): number?
					local h = resting:get()
					return if hovered:get() > 0 and h > 0 then h else nil
				end,
				on_resize = function(size: { w: number, h: number })
					if hovered:peek() == 0 and math.abs(resting:peek() - size.h) >= 0.5 then
						resting:set(size.h)
					end
				end,
				ui.show(
					function(): boolean
						return category() ~= ""
					end,
					ui.text {
						category,
						literal = true,
						text_size = text_sm.size,
						line_height = text_sm.line,
						weight = "$font.weight.medium",
						color = "$text.primary",
					}
				),
				ui.each(names, function(si: number): Node
					local function s(): any
						return (data().series or {})[si] or {}
					end
					local function shown(): string
						local i = hovered:get()
						local v = if i > 0 then value_at(s(), i) else nil
						return if v then ink.format(v, data().fmt) else ""
					end
					return ui.show(entries, ui.row {
						max_w = "100%",
						items = "center",
						gap = "$zeron.space.tight",
						ui.div {
							w = DOT,
							h = DOT,
							shrink = 0,
							rounded = "$radius.full",
							bg = function(): any
								return ink.paint(s().color or `chart{si}`)
							end,
						},
						ui.text {
							function(): string
								return s().name or ""
							end,
							literal = true,
							truncate = true,
							min_w = 0,
							text_size = text_sm.size,
							line_height = text_sm.line,
							color = "$text.secondary",
						},
						ui.show(
							function(): boolean
								return shown() ~= ""
							end,
							ui.text {
								shown,
								literal = true,
								tabular = true,
								text_size = text_sm.size,
								line_height = text_sm.line,
								weight = "$font.weight.medium",
								color = "$text.primary",
							}
						),
					})
				end, { flex_wrap = true, items = "center" }),
			}
		),
		ui.canvas {
			ref = plot,
			class = "chart-plot",
			w_full = true,
			h = function(): number
				local w = plot.width or 0
				return if w > 0 then names_of(data(), w, props.height, n("zeron.visual.text.xs.size", 12), mounted).height else props.height
			end,
			label = props.label,
			draw = draw,
			on_pointer_move = pointer,
			on_hover = function(inside: boolean)
				if not inside then
					hovered:set(0)
				end
			end,
		},
	}
end)
