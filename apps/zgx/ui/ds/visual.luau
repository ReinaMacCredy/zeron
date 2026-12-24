-- An agent's visual (`show_visual`) in a reply, drawn with this design
-- system. The agent's Luau script runs in the shipping app's own sandbox on
-- the host (src/visuals.rs, crates/visual): no I/O, its memory capped, each
-- call on a time budget, its randomness seeded from the visual's id. Its
-- view comes here as plain data, a tree of nodes, and each is drawn as one
-- of ours:
--
--   column, row, grid   our layout, the script's gaps and alignment; a row
--                       the reader can click or scan washes under the
--                       pointer, the wash hanging past its text
--   text                the transcript's type scale (`zeron.visual.text.*`)
--   stat                ds/stat: a headline figure over its label
--   table               ds/data_table: frameless, hairlines, a row wash
--   chart               ds/chart: bars, lines, areas, scatter
--   button, toggle,     ds Button, Switch, Slider; tabs a Segmented control
--   slider, tabs        (a Select for many or long options)
--   input, select       ds TextField, Select
--   disclosure          a quiet toggle over its children, as a chart's Data table
--   quiz                ds/quiz: drawn and graded here
--   link                the accent, opened where the app opens links
--   rule, space         a hairline, room
--   canvas              zgx's canvas: the script's drawing, in our tokens
--   scene, shader       rendered on the GPU off this thread (the shipping
--                       app's crates/visual-gpu), shown as an image
--
-- Colours are the script's words for our tokens (ds/visual_ink), so a
-- visual follows the theme and any template. Its input goes back to the
-- script's handlers (`visuals.event`), and a node is built again only when
-- its own make changes: values, labels, colours and what it holds follow in
-- place, so a tab keeps its focus while the view under it is swapped.
-- A send goes to `on_send` only from the person's own press or Enter, never from anything the script runs.
-- A script that fails, or runs past its budget, shows one quiet line, as a
-- picture that can't be shown does (its message only behind a secondary
-- click, Copy error); the transcript around it carries on.
--
--   Visual { id = "v:…", path = "/…/v_…-visual.luau", title = "Latency", caption = nil, device = nil }
--   (`source` in place of `path`: a fixture's script, run as is.)

local Button = require("@self/button")
local Switch = require("@self/switch")
local Slider = require("@self/slider")
local Segmented = require("@self/segmented")
local Select = require("@self/select")
local Icon = require("@self/icon")
local Stat = require("@self/stat")
local DataTable = require("@self/data_table")
local Chart = require("@self/chart")
local ink = require("@self/visual_ink")
local Fit = require("@self/visual_fit")
local motion = require("@self/motion")
local status = require("@self/status")
local VisualBuilding = require("@self/visual_building")
local locale = require("@self/locale")
local Links = require("@ds/links")
local ReplyPicture = require("@self/reply_picture")
local TextField = require("@self/text_field")
local Quiz = require("@self/quiz")

export type Props = {
	id: string,
	path: string?,
	title: string?,
	caption: string?,
	device: string?,
	source: string?,
	on_send: ((text: string) -> boolean)?,
	-- What's about to change round a pressed control (`of`, or `within` once that's gone) leaves it where it is on screen (`grows` false: nothing changes yet but the focus).
	hold: ((of: Ref, within: Ref, grows: boolean) -> ())?,
	-- One written in the reply's own words (a `visual` fence, ds/markdown): it has no
	-- title, and nothing checked it, so its code stands in for one that can't be drawn.
	code: (() -> Node)?,
	-- Such a fence while it is still being written: `source` is what there is of it.
	writing: boolean?,
}

local REVS = ui.shared("visuals", {} :: { [string]: { rev: number, gen: number } })
-- When each fence still being written was last run, and how often one may be (ms).
local RAN: { [string]: number } = {}
local WRITING_PACE = 100
-- How long after a press the script's next view is still its answer to it (ms): one that comes later moves as it likes.
local ANSWER_MS = 1000

local FRAME = 33

-- What can be built at a size of its own in a row; the rest fill its spare
-- width there (the shipping app's "fluid" nodes).
local FLUID = { slider = true, chart = true, canvas = true, scene = true, shader = true, table = true, rule = true, input = true }

local CONTROLS = {
	button = true,
	tabs = true,
	toggle = true,
	slider = true,
	input = true,
	select = true,
	disclosure = true,
	quiz = true,
}

local function has_control(n: any): boolean
	if CONTROLS[n.k] or n.click ~= nil then
		return true
	end
	for _, child in n.children or {} do
		if has_control(child) then
			return true
		end
	end
	for _, row in n.rows or {} do
		for _, cell in row do
			if has_control(cell) then
				return true
			end
		end
	end
	return false
end

local function raw(n: number?, why: string): any
	return if n == nil then nil else ui.raw(n, why)
end

local FOLLOWS = {
	t = true,
	value = true,
	label = true,
	delta = true,
	tone = true,
	color = true,
	click = true,
	change = true,
	draw = true,
	series = true,
	x = true,
	yaxis = true,
	xaxis = true,
	fmt = true,
	xfmt = true,
	url = true,
	yaw = true,
	pitch = true,
	zoom = true,
	spin = true,
	open = true,
	toggle = true,
	submit = true,
	children = true,
	id = true,
	p = true,
}

local function signature(v: any, out: { string })
	if type(v) ~= "table" then
		table.insert(out, tostring(v))
		return
	end
	if #v > 0 then
		table.insert(out, "[")
		for _, item in v do
			signature(item, out)
		end
		table.insert(out, "]")
		return
	end
	local keys = {}
	for k in v do
		if not FOLLOWS[k] then
			table.insert(keys, k)
		end
	end
	table.sort(keys)
	table.insert(out, "{")
	for _, k in keys do
		table.insert(out, k)
		table.insert(out, "=")
		signature(v[k], out)
	end
	if v.click ~= nil then
		table.insert(out, "click")
	end
	if v.spans then
		for _, s in v.spans do
			table.insert(out, if s.color then "c" else "-")
		end
	end
	-- (Rust draws a surface by its path. What keeps its state here, no handler of the script's told of it, is another once its label is.)
	if v.k == "scene" or v.k == "shader" then
		table.insert(out, v.p)
	elseif (v.k == "disclosure" and v.toggle == nil) or (v.k == "input" and v.change == nil) then
		table.insert(out, v.label or "")
	end
	table.insert(out, "}")
end

-- A node is known by its place among its siblings of a kind, not among them all: a line that comes or goes beside a control leaves it the control it was.
local function index(node: any, id: string, into: { [string]: any }): any
	local own = table.clone(node)
	own.id = id
	if node.children then
		local seen: { [string]: number } = {}
		own.children = {}
		for i, child in node.children do
			local nth = (seen[child.k] or 0) + 1
			seen[child.k] = nth
			own.children[i] = index(child, `{id}/{child.k}{nth}`, into)
		end
	end
	if node.rows then
		own.rows = {}
		for r, row in node.rows do
			own.rows[r] = {}
			for c, cell in row do
				own.rows[r][c] = index(cell, `{id}/{r}.{c}`, into)
			end
		end
	end
	into[id] = own
	return own
end

type Ctx = {
	id: string,
	title: () -> string,
	at: (path: string) -> () -> any,
	peek: (path: string) -> any,
	gen: () -> number,
	event: (id: string, handler: number?, arg: any?) -> (),
	-- A control's box, and what's about to change round it leaving it where it is on screen.
	box: (id: string) -> Ref,
	hold: (id: string) -> (),
	drew: (error: string?) -> (),
	saved: (key: string) -> any,
	save: (key: string, value: any) -> (),
	send: (key: string?, text: string) -> boolean,
	sent: (key: string) -> boolean,
	can_send: boolean,
}

local build: (n: any, ctx: Ctx, parent: string) -> Node

local ALIGN_TEXT = { start = "start", center = "center", ["end"] = "right" }

local function text(n: any, ctx: Ctx): Node
	local get = ctx.at(n.id)
	local size, line = ink.size(n.size)
	local props: { [any]: any } = {
		literal = true,
		wrap = not n.truncate,
		truncate = n.truncate,
		lines = if n.truncate then 1 else nil,
		min_w = 0,
		text_size = size,
		line_height = line,
		weight = ink.WEIGHTS[n.weight] or "$font.weight.regular",
		font = if n.mono then "$font.mono" else nil,
		italic = n.italic,
		align = ALIGN_TEXT[n.align] or "start",
		color = function(): any
			local now = get()
			return ink.paint(now and now.color)
		end,
	}
	local spans = n.spans or {}
	local plain = #spans == 1 and not spans[1].weight and not spans[1].color and not spans[1].mono and not spans[1].italic
	if plain or #spans == 0 then
		props[1] = function(): string
			local now = get()
			local s = now and now.spans and now.spans[1]
			return if s then s.t else ""
		end
		return ui.text(props)
	end
	for i, s in spans do
		props[i] = ui.span {
			function(): string
				local now = get()
				local live = now and now.spans and now.spans[i]
				return if live then live.t else ""
			end,
			weight = if s.weight then ink.WEIGHTS[s.weight] else nil,
			font = if s.mono then "$font.mono" else nil,
			italic = s.italic,
			color = if s.color
				then function(): any
					local now = get()
					local live = now and now.spans and now.spans[i]
					return ink.paint(live and live.color)
				end
				else nil,
		}
	end
	return ui.rich(props)
end

local function synced(get: () -> any, peek: () -> any, ctx: Ctx, initial: any): State<any>
	local value = ui.use_state(initial)
	ui.effect(function()
		local now = get()
		if now and now.value ~= nil and now.value ~= value:peek() then
			value:set(now.value)
		end
	end)
	ui.effect(function()
		local v = value:get()
		local now = peek()
		if now and v ~= now.value then
			ctx.event(now.id, now.change, v)
		end
	end)
	return value
end

local Tabs = ui.component(function(props: { n: any, ctx: Ctx }): Node
	local n, ctx = props.n, props.ctx
	local get, peek = ctx.at(n.id), function()
		return ctx.peek(n.id)
	end
	local value = synced(get, peek, ctx, n.value)
	local options = {}
	local long = #n.options > 4
	for _, o in n.options do
		table.insert(options, { value = o, label = o })
		if #o > 14 then
			long = true
		end
	end
	if long then
		return Select { value = value, options = options, size = "sm", name = ctx.title() }
	end
	return Segmented { value = value, options = options, label = ctx.title() }
end)

local Toggle = ui.component(function(props: { n: any, ctx: Ctx }): Node
	local n, ctx = props.n, props.ctx
	local get, peek = ctx.at(n.id), function()
		return ctx.peek(n.id)
	end
	local value = synced(get, peek, ctx, n.value == true)
	local function label(): string
		local now = get()
		return if now then now.label or "" else ""
	end
	return ui.row {
		class = "visual-toggle",
		items = "center",
		gap = "$space.3",
		Switch { value = value, label = label() },
		ui.text {
			label,
			literal = true,
			wrap = true,
			min_w = 0,
			cursor = "pointer",
			aria_hidden = true,
			text_size = "$zeron.visual.text.body.size",
			line_height = "$zeron.visual.text.body.line",
			color = "$text.primary",
			on_click = function()
				value:toggle()
			end,
		},
	}
end)

local VisualSlider = ui.component(function(props: { n: any, ctx: Ctx }): Node
	local n, ctx = props.n, props.ctx
	local get, peek = ctx.at(n.id), function()
		return ctx.peek(n.id)
	end
	local value = synced(get, peek, ctx, n.value)
	local function label(): string
		local now = get()
		return if now then now.label or "" else ""
	end
	return ui.column {
		class = "visual-slider",
		w_full = true,
		min_w = 0,
		gap = "$space.1",
		ui.show(
			function(): boolean
				return label() ~= ""
			end,
			ui.text {
				label,
				literal = true,
				truncate = true,
				text_size = "$zeron.visual.text.sm.size",
				line_height = "$zeron.visual.text.sm.line",
				color = "$text.secondary",
			}
		),
		Slider {
			value = value,
			min = n.min,
			max = n.max,
			step = n.step,
			label = n.label or ctx.title(),
			w_full = true,
			format = function(v: number): string
				local now = peek()
				return ink.format(v, now and now.fmt)
			end,
		},
	}
end)

local function trim(s: string): string
	return string.match(s, "^%s*(.-)%s*$") or ""
end

local VisualInput = ui.component(function(props: { n: any, ctx: Ctx }): Node
	local n, ctx = props.n, props.ctx
	local get = ctx.at(n.id)
	local function peek(): any
		return ctx.peek(n.id)
	end
	local key = `input:{n.key or n.p}`
	local value = ui.use_state(n.value or "")
	-- (Only the script's own change comes in: a field with no on_change keeps what's typed as the visual renders.)
	local seen = n.value or ""
	ui.effect(function()
		local now = get()
		if now and now.value ~= nil and now.value ~= seen then
			seen = now.value
			if now.value ~= value:peek() then
				value:set(now.value)
			end
		end
	end)
	ui.effect(function()
		local v = value:get()
		local now = peek()
		if now and now.change and v ~= now.value then
			ctx.event(n.id, now.change, v)
		end
	end)
	local field = ui.ref()
	local function sent(): boolean
		return n.send ~= nil and ctx.sent(key)
	end
	local function go()
		local now = peek()
		if not now then
			return
		end
		local typed = value:peek()
		if now.submit then
			ctx.event(n.id, now.submit, typed)
		end
		if now.send == nil or ctx.sent(key) then
			return
		end
		local words = trim(typed)
		if words == "" then
			pcall(function()
				(field :: any):focus()
			end)
			return
		end
		ctx.send(key, if now.send ~= "" then `{now.send}\n{words}` else words)
	end
	return ui.column {
		class = "visual-input",
		w_full = true,
		min_w = 0,
		gap = "$space.1",
		if n.label
			then ui.text {
				function(): string
					local now = get()
					return if now then now.label or "" else ""
				end,
				literal = true,
				truncate = true,
				text_size = "$zeron.visual.text.sm.size",
				line_height = "$zeron.visual.text.sm.line",
				color = "$text.secondary",
			}
			else nil,
		ui.row {
			w_full = true,
			min_w = 0,
			gap = "$space.2",
			items = "center",
			TextField {
				value = value,
				placeholder = n.placeholder or "",
				name = n.label or ctx.title(),
				size = "sm",
				grow = 1,
				input_ref = field,
				disabled = sent,
				on_key = function(e: any): boolean
					if e.key == "Enter" then
						go()
						return true
					end
					return false
				end,
			},
			if n.send ~= nil
				then Button {
					class = "visual-send",
					tone = "secondary",
					size = "sm",
					disabled = function(): boolean
						return sent() or not ctx.can_send
					end,
					on_click = go,
					ui.text {
						function(): string
							return locale.s(if sent() then "ds.visual.sent" else "ds.visual.send")
						end,
						literal = true,
					},
				}
				else nil,
		},
	}
end)

local VisualSelect = ui.component(function(props: { n: any, ctx: Ctx }): Node
	local n, ctx = props.n, props.ctx
	local get, peek = ctx.at(n.id), function()
		return ctx.peek(n.id)
	end
	local value = synced(get, peek, ctx, n.value)
	local function options(): { any }
		local out = {}
		local now = get()
		for _, o in if now then now.options or {} else {} do
			table.insert(out, { value = o.value, label = o.label })
		end
		return out
	end
	local label = if n.label
		then function(): string
			local now = get()
			return if now then now.label or "" else ""
		end
		else nil
	return Select { value = value, options = options, size = "sm", label = label, name = if n.label then nil else ctx.title() }
end)

-- ---- when it can't be shown ----------------------------------------------------

-- A visual that can't be shown, or stopped: one quiet line, as a picture
-- that can't be shown has (ds/reply_picture `Line`), nothing raw in the
-- reply. A reason a reader can use (plain words, not a script's fault) is
-- its tooltip; the script's own message is a secondary click away (Copy
-- error), for whoever is fixing it. A new message makes a new line.
-- (`stopped`: it shows, its last good view above; it stopped answering.)
local function problem(message: () -> string, stopped: boolean?): Node
	return ui.presence(message, function(raw: string): Node
		return ui.row {
			class = "visual-error",
			w_full = true,
			context_menu = if raw ~= ""
				then function(): { Node }?
					return {
						ui.menu_item {
							label = locale.t("ds.visual.copy_error"),
							on_click = function()
								ui.clipboard.write(raw)
							end,
						},
					}
				end
				else nil,
			ReplyPicture.Line {
				icon = "widget",
				words = locale.s(if stopped then "ds.visual.stopped" else "ds.transcript.visual_failed"),
				reason = ReplyPicture.plain(raw),
			},
		}
	end, { w_full = true })
end

local function ghost(props: { class: string, label: string | () -> string, icon: Node, on_click: () -> () }): Node
	return ui.button {
		class = props.class,
		label = if type(props.label) == "string" then props.label else nil,
		h = 24,
		px = ui.raw(7, "the frame's quiet buttons, as the design's"),
		gap = "$space.1",
		items = "center",
		shrink = 0,
		rounded = "$zeron.corner.7",
		bg = "#00000000",
		color = "$text.tertiary",
		text_size = "$font.size.xs",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed" },
		focus = { border = 0 },
		on_click = props.on_click,
		props.icon,
		ui.text { props.label, literal = true },
	}
end

local Disclosure = ui.component(function(props: { n: any, ctx: Ctx, body: Node }): Node
	local n, ctx = props.n, props.ctx
	local get = ctx.at(n.id)
	local open = ui.use_state(n.open == true)
	local seen = n.open == true
	ui.effect(function()
		local now = get()
		if now and (now.open == true) ~= seen then
			seen = now.open == true
			open:set(seen)
		end
	end)
	return ui.column {
		class = "visual-disclosure",
		w_full = true,
		min_w = 0,
		items = "start",
		gap = "$space.2",
		ghost {
			class = "visual-disclosure-toggle",
			label = function(): string
				local now = get()
				return if now then now.label or "" else ""
			end,
			icon = ui.div {
				shrink = 0,
				rotate = function(): number
					return if open:get() then 90 else 0
				end,
				Icon { name = "chevron-right", size = 13 },
			},
			on_click = function()
				local v = not open:peek()
				ctx.hold(n.id)
				open:set(v)
				local now = ctx.peek(n.id)
				if now and now.toggle then
					ctx.event(n.id, now.toggle, v)
				end
			end,
		},
		ui.show(function(): boolean
			return open:get()
		end, props.body),
	}
end)

-- ---- canvases -------------------------------------------------------------------

local function text_size(name: string?): number
	local size = ink.size(name)
	local v = ui.theme.get(string.sub(size, 2))
	return if type(v) == "number" then v else 15
end

local WEIGHT = { regular = 400, medium = 500, semibold = 600, bold = 700 }
local BASELINE = { start = "top", center = "middle", ["end"] = "bottom" }

local function paint(c: any, cmds: { any })
	for _, cmd in cmds do
		local k = cmd.k
		if k == "c" then
			c:circle(cmd.x, cmd.y, cmd.r, ink.canvas(cmd.c))
		elseif k == "r" then
			c:rect(cmd.x, cmd.y, cmd.w, cmd.h, ink.canvas(cmd.c))
		elseif k == "l" then
			local pts = cmd.pts
			c:line(pts[1], pts[2], pts[3], pts[4], ink.canvas(cmd.c), cmd.w or 1, {
				cap = "round",
				dash = if cmd.dash then { cmd.dash, cmd.dash } else nil,
			})
		elseif k == "m" then
			local paint = ink.canvas(cmd.c)
			local runs = cmd.runs or {}
			local cap = if #runs == 1 then "round" else "butt"
			for _, pts in runs do
				if #pts >= 4 then
					local p = ui.path():move(pts[1], pts[2])
					for i = 3, #pts - 1, 2 do
						p = p:line(pts[i], pts[i + 1])
					end
					c:stroke(p, paint, cmd.w or 1, { join = "round", cap = cap })
				end
			end
		elseif k == "t" then
			c:text(cmd.t, cmd.x, cmd.y, {
				size = text_size(cmd.size),
				weight = WEIGHT[cmd.weight] or 400,
				color = ink.canvas(cmd.c),
				font = if cmd.mono then "mono" else nil,
				align = cmd.align,
				baseline = BASELINE[cmd.base] or "middle",
			})
		else
			local pts = cmd.pts
			if #pts >= 4 then
				local p = ui.path():move(pts[1], pts[2])
				for i = 3, #pts - 1, 2 do
					p = p:line(pts[i], pts[i + 1])
				end
				if k == "f" or cmd.closed then
					p = p:close()
				end
				if k == "f" then
					c:fill(p, ink.canvas(cmd.c))
				else
					c:stroke(p, ink.canvas(cmd.c), cmd.w or 1, {
						join = "round",
						cap = "round",
						dash = if cmd.dash then { cmd.dash, cmd.dash } else nil,
					})
				end
			end
		end
	end
end

local function window_shown(): boolean
	local ok, shown = pcall(function()
		return ui.window.shown:get()
	end)
	return not ok or shown ~= false
end

local function clock(animates: () -> boolean, visible: State<boolean>): State<number>
	local started = ui.now()
	local t = ui.use_state(0)
	ui.effect(function()
		if animates() and visible:get() and window_shown() and not motion.reduced() then
			ui.every(FRAME, function()
				t:set((ui.now() - started) / 1000)
			end)
		end
	end)
	return t
end

local Canvas = ui.component(function(props: { n: any, ctx: Ctx }): Node
	local n, ctx = props.n, props.ctx
	local get = ctx.at(n.id)
	local pointer = ui.use_state(nil :: any)
	local held = false
	local reads_pointer = false
	local visible = ui.use_state(false)
	local t = clock(function(): boolean
		local now = get()
		return now ~= nil and now.animate == true
	end, visible)
	local function at(e: any): any
		return { x = e.local_x, y = e.local_y, down = held }
	end
	return ui.canvas {
		class = "visual-canvas",
		w_full = true,
		h = n.h,
		label = ctx.title(),
		cursor = if n.click then "pointer" else nil,
		on_visible = function(shows: boolean)
			visible:set(shows)
		end,
		draw = function(c: any, w: number, h: number)
			ctx.gen()
			local now = get()
			if not now then
				return
			end
			local p = if reads_pointer then pointer:get() else pointer:peek()
			local arg = { id = ctx.id, h = now.draw, w = w, ht = h, t = if now.animate then t:get() else 0 }
			if p then
				arg.px, arg.py, arg.down = p.x, p.y, p.down
			end
			local ok, drawn = pcall(ui.call_sync, "visuals.draw", arg)
			if not ok or type(drawn) ~= "table" then
				return
			end
			if drawn.error then
				ctx.drew(drawn.error)
				return
			end
			ctx.drew(nil)
			reads_pointer = drawn.pointer == true
			paint(c, drawn.cmds or {})
		end,
		on_pointer_move = function(e: any)
			pointer:set(at(e))
		end,
		on_hover = function(inside: boolean)
			if not inside and not held then
				pointer:set(nil)
			end
		end,
		on_press = function(e: any)
			held = true
			pointer:set(at(e))
		end,
		on_release = function(e: any)
			held = false
			pointer:set(at(e))
		end,
		on_click = if n.click
			then function(e: any)
				local now = ctx.peek(n.id)
				if now and now.click then
					local p = pointer:peek()
					ctx.event(n.id, now.click, { x = e.local_x or (p and p.x) or 0, y = e.local_y or (p and p.y) or 0 })
				end
			end
			else nil,
	}
end)

local Surface = ui.component(function(props: { n: any, ctx: Ctx }): Node
	local n, ctx = props.n, props.ctx
	local get = ctx.at(n.id)
	local box = ui.ref()
	local src = ui.use_state("")
	local labels = ui.use_state({} :: { any })
	local hints: { any } = {}
	local hint = ui.use_state("")
	local failed = ui.use_state("")
	local yaw = ui.use_state(n.yaw or 0)
	local pitch = ui.use_state(n.pitch or 0)
	local mouse = ui.use_state(nil :: any)
	local drag: any = nil
	local function spinning(): boolean
		local now = get()
		return now ~= nil and (now.spin or 0) ~= 0 and drag == nil
	end
	local visible = ui.use_state(false)
	local t = clock(function(): boolean
		local now = get()
		return now ~= nil and (now.animate == true or spinning())
	end, visible)
	local busy, again = false, false
	local function request()
		if busy then
			again = true
			return
		end
		if not visible:peek() then
			return
		end
		local now = ctx.peek(n.id)
		local w = box.width or 0
		if not now or w <= 0 then
			return
		end
		busy = true
		local time = t:peek()
		local spin = if motion.reduced_now() then 0 else (now.spin or 0)
		local arg = {
			id = ctx.id,
			p = n.p,
			w = w,
			ht = now.h,
			scale = 2,
			t = time,
			pal = ink.palette(),
			yaw = yaw:peek() + (if drag then 0 else spin * time),
			pitch = pitch:peek(),
			mouse = mouse:peek(),
		}
		local ok, promise = pcall(ui.call, "visuals.frame", arg)
		if not ok or not promise then
			busy = false
			failed:set(if ok then "" else tostring(promise))
			return
		end
		promise:after(function(got: any)
			busy = false
			if type(got) == "table" then
				failed:set("")
				src:set(got.src or "")
				labels:set(got.labels or {})
				hints = got.hints or {}
			end
			if again then
				again = false
				request()
			end
		end, function(err: any)
			busy = false
			again = false
			failed:set(tostring(err))
		end)
	end
	ui.effect(function()
		ctx.gen()
		local _ = box.width, ui.theme.current:get(), visible:get()
		local now = get()
		if now and (now.animate or spinning()) then
			t:get()
		else
			local _ = yaw:get(), pitch:get(), mouse:get()
		end
		request()
	end)
	ui.on_cleanup(function()
		pcall(ui.invoke, "visuals.release", { id = ctx.id, p = n.p })
	end)
	local function hint_at(x: number, y: number): string
		for _, h in hints do
			local dx, dy = x - h.x, y - h.y
			if dx * dx + dy * dy <= (h.r or 8) ^ 2 then
				return h.t
			end
		end
		return ""
	end
	local size_xs = text_size("xs")
	return ui.column {
		class = if n.k == "scene" then "visual-scene" else "visual-shader",
		w_full = true,
		gap = "$space.2",
		ui.overlay {
			ref = box,
			w_full = true,
			h = n.h,
			cursor = if n.orbit then "grab" else nil,
			label = ctx.title(),
			on_visible = function(shows: boolean)
				visible:set(shows)
			end,
			on_press = function(e: any)
				local spin = if motion.reduced_now() then 0 else ((get() or {}).spin or 0)
				yaw:set(yaw:peek() + spin * t:peek())
				drag = { x = e.local_x, y = e.local_y, yaw = yaw:peek(), pitch = pitch:peek() }
				if n.k == "shader" then
					mouse:set({ x = e.local_x, y = e.local_y, down = true, sx = e.local_x, sy = e.local_y })
				end
			end,
			on_pointer_move = function(e: any)
				if drag and n.orbit then
					yaw:set(drag.yaw + (e.local_x - drag.x) * 0.01)
					pitch:set(math.clamp(drag.pitch + (e.local_y - drag.y) * 0.01, -1.5, 1.5))
				end
				if n.k == "shader" then
					local m = mouse:peek()
					mouse:set({ x = e.local_x, y = e.local_y, down = drag ~= nil, sx = m and m.sx, sy = m and m.sy })
				else
					hint:set(hint_at(e.local_x, e.local_y))
				end
			end,
			on_release = function()
				drag = nil
				if spinning() then
					local spin = if motion.reduced_now() then 0 else ((get() or {}).spin or 0)
					yaw:set(yaw:peek() - spin * t:peek())
				end
				local m = mouse:peek()
				if m then
					mouse:set({ x = m.x, y = m.y, down = false })
				end
			end,
			on_hover = function(inside: boolean)
				if not inside then
					hint:set("")
				end
			end,
			ui.image {
				src = function(): string
					return src:get()
				end,
				w_full = true,
				h_full = true,
				fit = "cover",
				label = ctx.title(),
			},
			ui.canvas {
				w_full = true,
				h_full = true,
				pointer_events = "none",
				draw = function(c: any)
					for _, l in labels:get() do
						c:text(l.t, l.x, l.y, {
							size = text_size(l.size),
							color = ink.canvas(l.c),
							align = "center",
							baseline = "bottom",
						})
					end
				end,
			},
			ui.show(
				function(): boolean
					return hint:get() ~= ""
				end,
				ui.text {
					function(): string
						return hint:get()
					end,
					literal = true,
					absolute = true,
					left = 0,
					top = 0,
					pointer_events = "none",
					text_size = size_xs,
					weight = "$font.weight.medium",
					color = "$text.primary",
				}
			),
		},
		ui.show(
			function(): boolean
				return failed:get() ~= ""
			end,
			problem(function(): string
				return failed:get()
			end)
		),
	}
end)

local function cell_text(value: () -> string, align: string?): Node
	return ui.text {
		value,
		literal = true,
		wrap = true,
		min_w = 0,
		align = align,
		text_size = "$zeron.visual.text.sm.size",
		line_height = "$zeron.visual.text.sm.line",
		color = "$text.primary",
	}
end

local function chart_table(get: () -> any): Node
	local first = get() or {}
	local series = first.series or {}
	local function num(v: any, fmt: any): string
		return if type(v) == "number" then ink.format(v, fmt) else "–"
	end
	if first.type == "scatter" then
		local points: { { number } } = {}
		for s, one in series do
			for i = 1, #(one.points or {}), 2 do
				table.insert(points, { s, i })
			end
		end
		return DataTable {
			columns = { { label = "" }, { label = "x", align = "end" }, { label = "y", align = "end" } },
			rows = #points,
			cell = function(r: number, c: number): Node
				local s, i = points[r][1], points[r][2]
				return cell_text(function(): string
					local now = get() or {}
					local one = (now.series or {})[s] or {}
					local pts = one.points or {}
					if c == 1 then
						return one.name or ""
					end
					return if c == 2 then num(pts[i], now.xfmt) else num(pts[i + 1], now.fmt)
				end, if c == 1 then nil else "right")
			end,
		}
	end
	local columns: { any } = { { label = "" } }
	for _, one in series do
		table.insert(columns, { label = one.name or "", align = "end" })
	end
	return DataTable {
		columns = columns,
		rows = #(first.x or {}),
		cell = function(r: number, c: number): Node
			return cell_text(function(): string
				local now = get() or {}
				if c == 1 then
					return (now.x or {})[r] or ""
				end
				local one = (now.series or {})[c - 1] or {}
				return num((one.values or {})[r], now.fmt)
			end, if c == 1 then nil else "right")
		end,
	}
end

local ChartData = ui.component(function(props: { get: () -> any, hold: () -> () }): Node
	local open = ui.use_state(false)
	return ui.column {
		class = "visual-chart-data",
		w_full = true,
		min_w = 0,
		items = "start",
		ghost {
			class = "visual-data-toggle",
			label = locale.s("ds.visual.data_table"),
			icon = ui.div {
				shrink = 0,
				rotate = function(): number
					return if open:get() then 90 else 0
				end,
				Icon { name = "chevron-right", size = 13 },
			},
			on_click = function()
				props.hold()
				open:toggle()
			end,
		},
		ui.presence(function(): string
			local now = props.get()
			if not open:get() or not now then
				return ""
			end
			-- (Rows and columns are fixed as a table is made: another count, another table.)
			local points = 0
			for _, one in now.series or {} do
				points += #(one.points or {})
			end
			return `{now.type}:{#(now.x or {})}:{#(now.series or {})}:{points}`
		end, function(key: string): Node
			if key == "" then
				return ui.div {}
			end
			return ui.column {
				w_full = true,
				min_w = 0,
				mt = ui.raw(6, "the table under its button, as the design's"),
				chart_table(props.get),
			}
		end, { w_full = true }),
	}
end)

-- ---- layout -------------------------------------------------------------------

local ITEMS = { start = "start", center = "center", ["end"] = "end" }
local JUSTIFY = { start = "start", center = "center", ["end"] = "end", between = "between" }

local function place(props: { [any]: any }, n: any, parent: string, ctx: Ctx)
	if CONTROLS[n.k] or n.click then
		props.ref = ctx.box(n.id)
	end
	local function least(): number
		return math.min(Fit.least(ctx.at(n.id)() or n), Fit.CHART)
	end
	if n.w then
		props.w = raw(n.w, "a visual's width for this, as its script asks")
		props.max_w = "100%"
		props.shrink = if parent == "row" then 1 else 0
	elseif n.grow or (parent == "row" and FLUID[n.k]) then
		props.grow = 1
		props.basis = 0
		props.min_w = if parent == "row" then least else 0
	elseif parent == "row" then
		props.shrink = 1
		props.min_w = least
	end
	return props
end

-- Nodes in a box styled by `props`, each kept while it's of one make: what's pressed changes round its control, which stays with its focus.
local function kids(list: () -> { any }, ctx: Ctx, parent: string, props: { [any]: any }): Node
	props.key = function(item: any): string
		return item.key
	end
	return ui.each(ui.computed(function(): { any }
		local out = {}
		for _, node in list() do
			local key = { node.id }
			signature(node, key)
			table.insert(out, { id = node.id, key = table.concat(key, " ") })
		end
		return out
	end), function(item: any): Node
		-- (A node this can't draw stays in its place, said so: what's round it goes on.)
		local ok, built = pcall(build, ctx.peek(item.id), ctx, parent)
		if ok then
			return if parent == "grid" then ui.column { min_w = 0, built } else built
		end
		return problem(function(): string
			return tostring(built)
		end)
	end, props)
end

local function children(n: any, ctx: Ctx): () -> { any }
	local get = ctx.at(n.id)
	return function(): { any }
		local now = get()
		return now and now.children or {}
	end
end

local function stack(n: any, ctx: Ctx, parent: string): Node
	local row = n.k == "row"
	local props: { [any]: any } = {
		class = if row then "visual-row" else "visual-column",
		w_full = parent ~= "row",
		min_w = 0,
		gap = raw(n.gap, "a visual's gap, as its script asks"),
		items = if row then (ITEMS[n.align] or "start") elseif n.align == "start" then nil else ITEMS[n.align],
		justify = JUSTIFY[n.justify],
		flex_wrap = row and n.wrap or nil,
		direction = n.k,
	}
	if row and not n.wrap and parent ~= "row" then
		local box = if n.click then ctx.box(n.id) else ui.ref()
		local list = children(n, ctx)
		local columns = ui.computed(function(): number
			return Fit.row(list(), n.gap or 0, box.width or 0)
		end)
		props.ref = box
		props.grid = function(): boolean
			return columns:get() > 0
		end
		props.cols = function(): number
			return math.max(columns:get(), 1)
		end
	end
	if n.hover or n.click then
		local h = ui.theme.get("space.2")
		local v = ui.theme.get("space.1")
		local px = if type(h) == "number" then h else 8
		local py = if type(v) == "number" then v else 4
		props.px, props.py = "$space.2", "$space.1"
		props.mx = ui.raw(-px, "the wash's room, out past the text so the text keeps its edge")
		props.my = ui.raw(-py, "the wash's room, out past the text so the text keeps its edge")
		props.rounded = "$radius.md"
		props.hover = { bg = "$hover" }
		if n.click then
			props.cursor = "pointer"
			props.role = "button"
			props.focusable = true
			props.on_click = function()
				local now = ctx.peek(n.id)
				ctx.event(n.id, now and now.click)
			end
			props.on_key = function(e: any): boolean
				if e.key == "Enter" or e.key == " " then
					local now = ctx.peek(n.id)
					ctx.event(n.id, now and now.click)
					return true
				end
				return false
			end
		end
	end
	return kids(children(n, ctx), ctx, n.k, place(props, n, parent, ctx))
end

build = function(n: any, ctx: Ctx, parent: string): Node
	local k = n.k
	if k == "column" or k == "row" then
		return stack(n, ctx, parent)
	elseif k == "grid" then
		local box, list = ui.ref(), children(n, ctx)
		return kids(list, ctx, "grid", place({
			ref = box,
			class = "visual-grid",
			w_full = true,
			grid = true,
			cols = function(): number
				return Fit.columns(list(), n.gap or 0, box.width or 0, n.columns)
			end,
			gap = raw(n.gap, "a visual's gap, as its script asks"),
		}, n, parent, ctx))
	elseif k == "text" then
		local node = text(n, ctx)
		if parent == "row" and (n.w or n.grow) then
			return ui.column(place({ min_w = 0, node }, n, parent, ctx))
		end
		return node
	elseif k == "rule" then
		if parent == "row" then
			return ui.div { w = 1, self = "stretch", shrink = 0, bg = "$zeron.divider.line" }
		end
		return ui.div { w_full = true, h = 1, shrink = 0, bg = "$zeron.divider.line" }
	elseif k == "space" then
		local s = raw(n.size, "a visual's room, as its script asks")
		return ui.div { w = s, h = s, shrink = 0 }
	elseif k == "stat" then
		local get = ctx.at(n.id)
		local function field(name: string): () -> any
			return function(): any
				local now = get()
				return now and now[name]
			end
		end
		return ui.column(place({
			min_w = 0,
			Stat {
				value = field("value"),
				label = field("label"),
				delta = field("delta"),
				tone = function(): any
					local now = get()
					return if now and now.tone then ink.paint(now.tone) else nil
				end,
			},
		}, n, parent, ctx))
	elseif k == "table" then
		local count = 0
		for _, row in n.rows or {} do
			count = math.max(count, #row)
		end
		return ui.column(place({
			w_full = parent ~= "row",
			min_w = 0,
			DataTable {
				columns = n.columns or {},
				least = function(): { number }
					return Fit.table(ctx.at(n.id)() or n)
				end,
				count = count,
				rows = #(n.rows or {}),
				hover = n.hover,
				label = ctx.title(),
				cell = function(r: number, c: number): Node
					local cell = (n.rows[r] or {})[c]
					if not cell then
						return ui.div {}
					end
					return build(cell, ctx, "cell")
				end,
			},
		}, n, parent, ctx))
	elseif k == "chart" then
		local get = ctx.at(n.id)
		return ui.column(place({
			w_full = parent ~= "row",
			min_w = 0,
			gap = "$space.2",
			Chart { data = get, height = n.h, label = ctx.title() },
			ChartData {
				get = get,
				hold = function()
					ctx.hold(n.id)
				end,
			},
		}, n, parent, ctx))
	elseif k == "canvas" then
		return ui.column(place({ w_full = parent ~= "row", min_w = 0, Canvas { n = n, ctx = ctx } }, n, parent, ctx))
	elseif k == "scene" or k == "shader" then
		return ui.column(place({ w_full = parent ~= "row", min_w = 0, Surface { n = n, ctx = ctx } }, n, parent, ctx))
	elseif k == "button" and n.send ~= nil then
		local get = ctx.at(n.id)
		local key = `button:{n.send}`
		return Button(place({
			class = "visual-send-button",
			tone = if n.primary then "primary" else "secondary",
			size = "sm",
			disabled = function(): boolean
				return ctx.sent(key) or not ctx.can_send
			end,
			on_click = function()
				local now = ctx.peek(n.id)
				if not now or ctx.sent(key) then
					return
				end
				if now.click then
					ctx.event(n.id, now.click)
				end
				ctx.send(key, now.send)
			end,
			ui.text {
				function(): string
					if ctx.sent(key) then
						return locale.s("ds.visual.sent")
					end
					local now = get()
					return if now then now.label else ""
				end,
				literal = true,
			},
		}, n, parent, ctx))
	elseif k == "button" then
		local get = ctx.at(n.id)
		return Button(place({
			tone = if n.primary then "primary" else "secondary",
			size = "sm",
			on_click = function()
				local now = ctx.peek(n.id)
				ctx.event(n.id, now and now.click)
			end,
			ui.text {
				function(): string
					local now = get()
					return if now then now.label else ""
				end,
				literal = true,
			},
		}, n, parent, ctx))
	elseif k == "tabs" then
		return ui.row(place({ min_w = 0, Tabs { n = n, ctx = ctx } }, n, parent, ctx))
	elseif k == "input" then
		return ui.column(place({ w_full = parent ~= "row", min_w = 0, VisualInput { n = n, ctx = ctx } }, n, parent, ctx))
	elseif k == "select" then
		return ui.row(place({ min_w = 0, VisualSelect { n = n, ctx = ctx } }, n, parent, ctx))
	elseif k == "disclosure" then
		return ui.column(place({ w_full = parent ~= "row", min_w = 0, Disclosure { n = n, ctx = ctx, body = kids(children(n, ctx), ctx, "column", { class = "visual-disclosure-body", w_full = true, min_w = 0, gap = "$space.2" }) } }, n, parent, ctx))
	elseif k == "quiz" then
		local key = `quiz:{n.key or n.p}`
		return ui.column(place({
			w_full = parent ~= "row",
			min_w = 0,
			Quiz {
				questions = n.questions or {},
				essay = n.essay,
				saved = function(): any
					return ctx.saved(key)
				end,
				save = function(value: any)
					ctx.save(key, value)
				end,
				hold = function()
					ctx.hold(n.id)
				end,
				on_send = if ctx.can_send
					then function(text: string): boolean
						return ctx.send(nil, text)
					end
					else nil,
			},
		}, n, parent, ctx))
	elseif k == "toggle" then
		return ui.row(place({ min_w = 0, Toggle { n = n, ctx = ctx } }, n, parent, ctx))
	elseif k == "slider" then
		return ui.column(place({ w_full = parent ~= "row", min_w = 0, VisualSlider { n = n, ctx = ctx } }, n, parent, ctx))
	elseif k == "link" then
		local get = ctx.at(n.id)
		return ui.text(place({
			function(): string
				local now = get()
				return if now then now.label else ""
			end,
			class = "visual-link",
			literal = true,
			role = "link",
			cursor = "pointer",
			text_size = "$zeron.visual.text.body.size",
			line_height = "$zeron.visual.text.body.line",
			color = "$accent",
			hover = { color = "$accent.hover" },
			on_click = function()
				local now = ctx.peek(n.id)
				if now and now.url then
					Links.open(now.url)
				end
			end,
			context_menu = function(e: PointerEvent): { Node }?
				local now = ctx.peek(n.id)
				if now and type(now.url) == "string" and Links.web(now.url) then
					return Links.menu_for(now.url)(e)
				end
				return nil
			end,
		}, n, parent, ctx))
	end
	return ui.div {}
end

return ui.component(function(props: Props): Node
	local id = props.id
	if props.code then
		local so_far = { id = id, source = props.source or "", done = props.writing ~= true }
		if props.writing then
			-- (Each run is the script's whole setup, so one being written runs at a pace; the
			-- text that came in between is run by whichever of these is still here then.)
			local here = true
			ui.on_cleanup(function()
				here = false
			end)
			local function run()
				if here then
					RAN[id] = ui.now()
					pcall(ui.invoke, "visuals.stream", so_far)
				end
			end
			local wait = WRITING_PACE - (ui.now() - (RAN[id] or -WRITING_PACE))
			if wait <= 0 then
				run()
			else
				ui.after(wait, run)
			end
		else
			RAN[id] = nil
			pcall(ui.invoke, "visuals.stream", so_far)
		end
	else
		pcall(function()
			local promise = ui.call("visuals.open", {
				id = id,
				path = props.path,
				title = props.title,
				device = props.device,
				source = props.source,
			})
			if promise then
				promise:after(function() end, function() end)
			end
		end)
	end
	local rev = ui.computed(function(): number
		local r = REVS:get()[id]
		return if r then r.rev else -1
	end)
	local whole = ui.ref()
	local boxes: { [string]: Ref } = {}
	local function box(control: string): Ref
		local r = boxes[control] or ui.ref()
		boxes[control] = r
		return r
	end
	-- The control last used, "" for the visual itself: what the script makes of it comes in later, with the view's next `rev`.
	local pressed, pressed_at = "", 0
	local function press(control: string)
		pressed, pressed_at = control, ui.now()
	end
	local function keep()
		if props.hold then
			props.hold(boxes[pressed] or whole, whole, true)
		end
	end
	local function hold(control: string)
		press(control)
		keep()
	end
	local held_rev = rev:peek()
	ui.effect(function()
		local now = rev:get()
		if now ~= held_rev then
			held_rev = now
			if ui.now() - pressed_at < ANSWER_MS then
				keep()
			end
		end
	end)
	local gen = ui.computed(function(): number
		local r = REVS:get()[id]
		return if r then r.gen else -1
	end)
	local snap = ui.computed(function(): any
		rev:get()
		local ok, s = pcall(ui.call_sync, "visuals.get", id)
		return if ok and type(s) == "table" then s else { state = "loading" }
	end)
	local nodes = ui.computed(function(): { [string]: any }
		local into = {}
		local tree = snap:get().tree
		if tree then
			index(tree, "", into)
		end
		return into
	end)
	local shape = ui.computed(function(): string
		return snap:get().state or "loading"
	end)
	local drew = ui.use_state("")
	local function saved(key: string): any
		local ok, v = pcall(ui.call_sync, "visuals.saved", { id = id, key = key })
		return if ok then v else nil
	end
	local function save(key: string, value: any)
		pcall(ui.invoke, "visuals.save", { id = id, key = key, value = value })
	end
	local sent = ui.use_state({} :: { [string]: boolean })
	local sent_read = false
	ui.effect(function()
		if not sent_read and snap:get().state == "ready" then
			sent_read = true
			local was = saved("sent")
			if type(was) == "table" then
				sent:set(was)
			end
		end
	end)
	local function title(): string
		local t = props.title or snap:peek().title or ""
		return if t ~= "" then t else locale.s("ds.visual.untitled")
	end
	local ctx: Ctx = {
		id = id,
		title = title,
		at = function(path: string): () -> any
			return function(): any
				return nodes:get()[path]
			end
		end,
		peek = function(path: string): any
			return nodes:peek()[path]
		end,
		gen = function(): number
			return gen:get()
		end,
		event = function(control: string, handler: number?, arg: any?)
			if type(handler) == "number" then
				press(control)
				pcall(ui.invoke, "visuals.event", { id = id, h = handler, arg = arg })
			end
		end,
		box = box,
		hold = hold,
		drew = function(error: string?)
			local message = error or ""
			if drew:peek() ~= message then
				ui.after(0, function()
					drew:set(message)
				end)
			end
		end,
		saved = saved,
		save = save,
		send = function(key: string?, text: string): boolean
			local on_send = props.on_send
			if not on_send or (key and sent:peek()[key]) then
				return false
			end
			if on_send(text) ~= true then
				return false
			end
			if key then
				sent:set_key({ key }, true)
				save("sent", sent:peek())
			end
			return true
		end,
		sent = function(key: string): boolean
			return sent:get()[key] == true
		end,
		can_send = props.on_send ~= nil,
	}
	local function error(): string
		local s = snap:get()
		if s.state == "ready" and s.error then
			return s.error
		end
		return drew:get()
	end
	local resets = ui.use_state(0)
	local resettable = ui.computed(function(): boolean
		local s = snap:get()
		return s.state == "ready" and s.tree ~= nil and props.writing ~= true and has_control(s.tree)
	end)
	local caption = props.caption or ""
	local code = props.code
	local function frame(): Node
	return ui.column {
		ref = whole,
		class = "visual",
		role = "group",
		label = title(),
		w_full = true,
		border = 1,
		border_color = "$border",
		rounded = "$zeron.corner.12",
		pt = ui.raw(11, "the visual's frame, as the design's"),
		px = ui.raw(14, "the visual's frame, as the design's"),
		pb = ui.raw(12, "the visual's frame, as the design's"),
		-- (A press focuses its control, which a list brings clear of its edges: out from under the pointer, its click lost.)
		on_press = function()
			if props.hold then
				props.hold(whole, whole, false)
			end
		end,
		ui.show(function(): boolean
			return code == nil or resettable:get()
		end, ui.row {
			class = "visual-head",
			w_full = true,
			min_h = 24,
			mb = ui.raw(10, "the visual's frame, as the design's"),
			items = "center",
			gap = "$space.3",
			if code
				then ui.div { grow = 1 }
				else ui.text {
					title,
					literal = true,
					truncate = true,
					grow = 1,
					min_w = 0,
					text_size = "$zeron.visual.text.sm.size",
					line_height = "$zeron.visual.text.sm.line",
					weight = "$font.weight.medium",
					color = "$text.primary",
				},
			ui.show(
				function(): boolean
					return resettable:get()
				end,
				ghost {
					class = "visual-reset",
					label = locale.s("ds.visual.reset"),
					icon = Icon { name = "refresh", size = 13 },
					on_click = function()
						hold("")
						pcall(ui.invoke, "visuals.reset", id)
						drew:set("")
						sent:set({})
						resets:set(resets:peek() + 1)
					end,
				}
			),
		}),
		ui.column {
			w_full = true,
			min_w = 0,
			gap = "$space.3",
			ui.presence(function(): string
				local s = shape:get()
				return if s == "loading" or s == "failed" then s else `{s} #{resets:get()}`
			end, function(key: string): Node
				if key == "loading" then
					return ui.row {
						class = "visual-loading",
						items = "center",
						gap = "$space.2",
						h = "$zeron.visual.text.sm.line",
						status.Spinner { size = 12, ink = "$text.tertiary" },
						ui.text {
							function(): string
								return locale.s("ds.visual.loading", { title = title() })
							end,
							literal = true,
							text_size = "$zeron.visual.text.sm.size",
							line_height = "$zeron.visual.text.sm.line",
							color = "$text.tertiary",
						},
					}
				end
				if key == "failed" then
					return problem(function(): string
						return snap:get().error or ""
					end)
				end
				return kids(function(): { any }
					return { nodes:get()[""] }
				end, ctx, "root", { w_full = true, min_w = 0 })
			end, { w_full = true }),
			ui.show(
				function(): boolean
					return error() ~= "" and shape:get() ~= "failed"
				end,
				problem(error, true)
			),
		},
		if caption ~= ""
			then ui.text {
				caption,
				class = "visual-caption",
				literal = true,
				wrap = true,
				min_w = 0,
				mt = ui.raw(10, "the visual's frame, as the design's"),
				text_size = "$zeron.visual.text.xs.size",
				line_height = ui.raw(17, "the caption's line, as the design's"),
				color = "$text.tertiary",
			}
			else nil,
	}
	end
	if code then
		return ui.presence(function(): string
			local state = snap:get().state
			return if state == "failed" then "code" elseif state == "ready" then "visual" else "building"
		end, function(key: string): Node
			if key == "code" then
				return code()
			elseif key == "visual" then
				return frame()
			end
			return VisualBuilding()
		end, { w_full = true, min_w = 0 })
	end
	return frame()
end)
