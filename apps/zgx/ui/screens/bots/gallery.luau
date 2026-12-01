local ds = require("@ds")
local Menu = require("@app/screens/bots/menu")
local motion = require("@ds/motion")
local store = require("@app/screens/bots/store")
local panel = require("@app/screens/bots/panel")
local avatar = require("@app/screens/bots/avatar")

local M = {}

local EASE = "cubicBezier(.25, .8, .25, 1)"
local RISE_MS, STEP_MS, STEP_MAX = 360, 40, 8
local SWAP_MS, LIFT_MS, VIEW_MS = 200, 200, 250
local MOVE = { duration = 460, ease = "cubicBezier(.45, 0, .1, 1)" }
local COLS, PITCH_X, PITCH_Y = 4, 124, 112
local GAP, CARD_MIN = 12, 180
local NODE_W, NODE_MARK = 96, 26
local MIN_S, MAX_S, ZOOM_STEP, DRAG = 0.4, 2.5, 1.25, 4

type View = { x: number, y: number, s: number }

local tab = ui.state("bots_all_tab", "yours")
local mode = ui.state("bots_all_mode", "tiles")
local pan_x = ui.state("bots_all_x", 0)
local pan_y = ui.state("bots_all_y", 0)
local zoom = ui.state("bots_all_zoom", 1)

local function view(): View
	return { x = pan_x:peek(), y = pan_y:peek(), s = zoom:peek() }
end

local function put(v: View)
	pan_x:set(v.x)
	pan_y:set(v.y)
	zoom:set(v.s)
end

local function listed(which: string): { store.Bot }
	return if which == "archived" then store.archived() else store.active()
end

local function by_id(b: store.Bot): string
	return b.id
end

local function live(b: store.Bot): () -> store.Bot
	local id, last = b.id, b
	return function(): store.Bot
		last = store.find(id) or last
		return last
	end
end

local function first_line(text: string?): string
	return string.match(text or "", "^%s*([^\n]*)") or ""
end

local function rise(i: number): { [string]: any }
	if motion.reduced_now() then
		return {}
	end
	return {
		opacity = 0,
		on_mount = function(el: Element)
			local params: ElementParams = { opacity = { 0, 1 }, y = { 5, 0 }, duration = RISE_MS, delay = STEP_MS * math.min(i - 1, STEP_MAX), ease = EASE }
			anime.animate(el, params)
		end,
	}
end

local function Line(words: () -> string, size: number, color: string, more: { [string]: any }?): Node
	local p: { [any]: any } = {
		words,
		literal = true,
		truncate = true,
		max_w = "100%",
		text_size = ui.raw(size, "the mockup's tile"),
		color = color,
	}
	for k, v in more or {} do
		p[k] = v
	end
	return ui.text(p)
end

local Card = ui.component(function(props: { bot: store.Bot, i: number, rises: boolean, w: () -> number }): Node
	local id = props.bot.id
	local bot = live(props.bot)
	local over = ui.use_state(false)
	local menu_open = ui.use_state(false)
	local more_open = ui.use_state(false)
	local held = ui.computed(function(): boolean
		return over:get() or menu_open:get() or more_open:get()
	end)
	local ref = ui.ref()
	local box: { [any]: any } = {
		id = `bots-all-card-{id}`,
		relative = true,
		w = props.w,
		shrink = 0,
		on_hover = function(inside: boolean)
			over:set(inside)
		end,
		Menu.Context {
			items = function(): { Menu.Entry }
				return panel.menu(bot())
			end,
			label = ui.t("bots.menu.label"),
			focus = ref,
			open = menu_open,
			w_full = true,
			ui.button {
				id = `bots-all-tile-{id}`,
				ref = ref,
				class = "bots-all-tile",
				label = function(): string
					return bot().name
				end,
				direction = "column",
				w_full = true,
				gap = ui.raw(8, "the mockup's tile"),
				items = "center",
				bg = "#00000000",
				hover = { bg = "#00000000" },
				cursor = "pointer",
				on_click = function()
					store.go(bot())
				end,
				ui.div {
					relative = true,
					w_full = true,
					h = ui.raw(132, "the mockup's tile"),
					items = "center",
					justify = "center",
					rounded = ui.raw(14, "the mockup's tile"),
					border = 1,
					border_color = "$border.subtle",
					bg = function(): string
						return if held:get() then "$pressed" else "$hover"
					end,
					y = motion.tween(
						ui.computed(function(): number
							return if held:get() then -2 else 0
						end),
						{ duration = LIFT_MS, ease = EASE }
					),
					avatar.Avatar {
						size = 60,
						blinks = avatar.phase(props.bot.name),
						look = function(): avatar.Look
							return bot().avatar
						end,
					},
					ui.show(function(): boolean
						return bot().pinned
					end, ui.div {
						id = `bots-all-pinned-{id}`,
						absolute = true,
						left = ui.raw(10, "the mockup's tile"),
						top = ui.raw(10, "the mockup's tile"),
						color = "$text.tertiary",
						ds.Icon { name = "pin", size = 13 },
					}),
				},
				ui.column {
					w_full = true,
					min_w = 0,
					px = ui.raw(4, "the mockup's tile"),
					gap = ui.raw(2, "the mockup's tile"),
					items = "center",
					Line(function(): string
						return bot().name
					end, 12.5, "$text.primary", { weight = "$font.weight.semibold" }),
					Line(function(): string
						return store.identity(bot())
					end, 11.5, "$text.tertiary"),
					Line(function(): string
						return first_line(bot().instructions)
					end, 11.5, "$text.secondary", { id = `bots-all-line-{id}` }),
				},
			},
		},
		ui.div {
			absolute = true,
			right = ui.raw(8, "the mockup's tile menu"),
			top = ui.raw(8, "the mockup's tile menu"),
			opacity = function(): number
				return if held:get() then 1 else 0
			end,
			Menu.Popup {
				open = more_open,
				label = ui.t("bots.menu.label"),
				placement = { side = "bottom", align = "end", offset = 4 },
				items = function(): { Menu.Entry }
					return panel.menu(bot())
				end,
				anchor = ds.IconButton {
					id = `bots-all-more-{id}`,
					icon = "more-horizontal",
					label = ui.t("bots.menu.label"),
					size = "sm",
					tone = "quiet",
					lit = more_open,
					on_click = ui.toggle(more_open),
				},
			},
		},
	}
	if props.rises then
		for k, v in rise(props.i) do
			box[k] = v
		end
	end
	return ui.div(box)
end)

local function Tiles(which: string): Node
	local bots = ui.computed(function(): { store.Bot }
		return listed(which)
	end)
	local opened = ui.now()
	local row = ui.ref()
	local function width(): number
		local room = row.width or 0
		local n = math.max(1, math.floor((room + GAP) / (CARD_MIN + GAP)))
		return math.floor((room - GAP * (n - 1)) / n)
	end
	return ui.scroll {
		id = "bots-all-tiles",
		w_full = true,
		h_full = true,
		ui.row {
			ref = row,
			w_full = true,
			flex_wrap = true,
			gap = ui.raw(GAP, "the mockup's grid"),
			pb = "$space.6",
			ui.each(bots, function(b: store.Bot, i: number): Node
				return Card { bot = b, i = i, rises = ui.now() - opened < 100, w = width }
			end, { key = by_id, animate = motion.layout(MOVE) }),
		},
	}
end

local function spots(bots: { store.Bot }): { [string]: { x: number, y: number } }
	local n = #bots
	local cols = math.min(n, COLS)
	local rows = math.ceil(n / COLS)
	local w = (cols - 1) * PITCH_X + (if rows > 1 then PITCH_X / 2 else 0)
	local h = (rows - 1) * PITCH_Y
	local out = {}
	for i, b in bots do
		local row, col = (i - 1) // COLS, (i - 1) % COLS
		out[b.id] = {
			x = col * PITCH_X + (if row % 2 == 1 then PITCH_X / 2 else 0) - w / 2,
			y = row * PITCH_Y - h / 2,
		}
	end
	return out
end

local gliding: { Animation } = {}

local function halt()
	for _, a in gliding do
		a:cancel()
	end
	gliding = {}
end

local function glide(to: View)
	halt()
	if motion.reduced_now() then
		put(to)
		return
	end
	gliding = {
		anime.animate(pan_x, { value = to.x, duration = VIEW_MS, ease = EASE }),
		anime.animate(pan_y, { value = to.y, duration = VIEW_MS, ease = EASE }),
		anime.animate(zoom, { value = to.s, duration = VIEW_MS, ease = EASE }),
	}
end

local function zoomed(s: number, at_x: number, at_y: number): View
	local v = view()
	local next_s = math.clamp(s, MIN_S, MAX_S)
	local k = next_s / v.s
	return { x = at_x - (at_x - v.x) * k, y = at_y - (at_y - v.y) * k, s = next_s }
end

local function Node(b: store.Bot, i: number, rises: boolean, at: () -> { x: number, y: number }?, canvas: any, dragged: () -> boolean): Node
	local id = b.id
	local bot = live(b)
	local function spot(): { x: number, y: number }
		return at() or { x = 0, y = 0 }
	end
	local p: { [any]: any } = {
		id = `bots-all-node-{id}`,
		class = "bots-all-node",
		label = function(): string
			return bot().name
		end,
		absolute = true,
		left = function(): number
			return (canvas.width or 0) / 2 + spot().x - NODE_W / 2
		end,
		top = function(): number
			return (canvas.height or 0) / 2 + spot().y - NODE_MARK / 2
		end,
		w = ui.raw(NODE_W, "the mockup's node"),
		direction = "column",
		items = "center",
		gap = ui.raw(6, "the mockup's node"),
		bg = "#00000000",
		hover = { bg = "#00000000", color = "$text.primary" },
		color = "$text.secondary",
		cursor = "pointer",
		on_click = function()
			if not dragged() then
				store.go(bot())
			end
		end,
		avatar.Avatar {
			size = NODE_MARK,
			blinks = avatar.phase(b.name),
			look = function(): avatar.Look
				return bot().avatar
			end,
		},
		ui.text {
			function(): string
				return bot().name
			end,
			literal = true,
			truncate = true,
			max_w = "100%",
			text_size = ui.raw(11, "the mockup's node"),
		},
	}
	if rises then
		for k, v in rise(i) do
			p[k] = v
		end
	end
	return ui.button(p)
end

local function Graph(which: string): Node
	local bots = ui.computed(function(): { store.Bot }
		return listed(which)
	end)
	local at = ui.computed(function(): { [string]: { x: number, y: number } }
		return spots(bots:get())
	end)
	local opened = ui.now()
	local canvas = ui.ref()
	local press: { x: number, y: number, from: View }? = nil
	local moved = false
	local function dragged(): boolean
		return moved
	end
	local function step(by: number)
		glide(zoomed(zoom:peek() * by, (canvas.width or 0) / 2, (canvas.height or 0) / 2))
	end
	return ui.div {
		id = "bots-all-canvas",
		ref = canvas,
		role = "group",
		label = ui.t("bots.all.graph"),
		relative = true,
		w_full = true,
		h_full = true,
		mb = "$space.3",
		rounded = ui.raw(14, "the mockup's canvas"),
		border = 1,
		border_color = "$border.subtle",
		bg = "$hover",
		overflow = "hidden",
		cursor = "grab",
		on_press = function(e: any)
			halt()
			press = { x = e.x, y = e.y, from = view() }
			moved = false
		end,
		on_pointer_move = function(e: any)
			local p = press
			if not p then
				return
			end
			local dx, dy = e.x - p.x, e.y - p.y
			if not moved and math.sqrt(dx * dx + dy * dy) >= DRAG then
				moved = true
			end
			if moved then
				put({ x = p.from.x + dx, y = p.from.y + dy, s = p.from.s })
			end
		end,
		on_release = function()
			press = nil
			if moved then
				ui.after(0, function()
					moved = false
				end)
			end
		end,
		on_wheel = function(e: any): boolean?
			halt()
			if e.cmd or e.ctrl then
				put(zoomed(zoom:peek() * math.exp(-e.dy * 0.01), e.local_x, e.local_y))
			else
				local v = view()
				put({ x = v.x - (e.dx or 0), y = v.y - e.dy, s = v.s })
			end
			return true
		end,
		on_pinch = function(e: any): boolean?
			halt()
			put(zoomed(zoom:peek() * (1 + e.scale), e.local_x, e.local_y))
			return true
		end,
		ui.div {
			id = "bots-all-plane",
			absolute = true,
			left = 0,
			top = 0,
			w_full = true,
			h_full = true,
			origin = { 0, 0 },
			x = pan_x,
			y = pan_y,
			scale = zoom,
			ui.each(bots, function(b: store.Bot, i: number): Node
				return Node(b, i, ui.now() - opened < 100, function(): { x: number, y: number }?
					return at:get()[b.id]
				end, canvas, dragged)
			end, { key = by_id, w_full = true, h_full = true }),
		},
		ui.row {
			absolute = true,
			right = ui.raw(14, "the mockup's pad"),
			bottom = ui.raw(14, "the mockup's pad"),
			gap = "$space.1",
			ds.IconButton {
				id = "bots-all-zoom-out",
				icon = "minus",
				label = ui.t("bots.all.zoom_out"),
				size = "sm",
				tone = "quiet",
				on_click = function()
					step(1 / ZOOM_STEP)
				end,
			},
			ds.IconButton {
				id = "bots-all-zoom-in",
				icon = "plus",
				label = ui.t("bots.all.zoom_in"),
				size = "sm",
				tone = "quiet",
				on_click = function()
					step(ZOOM_STEP)
				end,
			},
			ds.IconButton {
				id = "bots-all-reset",
				icon = "lucide-maximize-2",
				label = ui.t("bots.all.reset"),
				size = "sm",
				tone = "quiet",
				on_click = function()
					glide({ x = 0, y = 0, s = 1 })
				end,
			},
		},
	}
end

local function NewBot(): { [string]: any }
	return {
		label = ui.t("bots.all.new") :: any,
		icon = "plus",
		on_click = function()
			store.new(nil)
		end,
	}
end

local function Blank(key: string): Node
	if key == "none" then
		return ds.EmptyState {
			icon = "bot",
			title = ui.t("bots.all.none_title") :: any,
			body = ui.t("bots.all.none_body") :: any,
			action = NewBot() :: any,
			fill = true,
		}
	elseif key == "archived" then
		return ds.EmptyState {
			icon = "archive-minimalistic",
			title = ui.t("bots.all.no_archived_title") :: any,
			body = ui.t("bots.all.no_archived_body") :: any,
			fill = true,
		}
	end
	return ds.EmptyState {
		icon = "bot",
		title = ui.t("bots.all.no_active_title") :: any,
		body = ui.t("bots.all.no_active_body") :: any,
		action = NewBot() :: any,
		fill = true,
	}
end

local function Empty(key: string): Node
	return ui.column { id = `bots-all-empty-{key}`, w_full = true, h_full = true, Blank(key) }
end

local function Head(): Node
	return ui.row {
		id = "bots-all-head",
		w_full = true,
		shrink = 0,
		gap = "$space.2",
		items = "center",
		ds.IconButton {
			id = "bots-all-back",
			icon = "arrow-left",
			label = ui.t("bots.all.back"),
			tone = "quiet",
			on_click = function()
				store.show("home")
			end,
		},
		ui.text {
			ui.t("bots.all.title"),
			role = "heading",
			grow = 1,
			min_w = 0,
			truncate = true,
			text_size = ui.raw(18, "the mockup's page title"),
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
		ds.Button {
			ui.t("bots.all.templates"),
			id = "bots-all-templates",
			tone = "secondary",
			size = "sm",
			shape = "pill",
			on_click = function()
				store.show("templates")
			end,
		},
		ds.Button {
			id = "bots-all-new",
			tone = "primary",
			size = "sm",
			shape = "pill",
			on_click = function()
				store.new(nil)
			end,
			ds.Icon { name = "plus", size = 14 },
			ui.text { ui.t("bots.all.new") },
		},
	}
end

local function Bar(): Node
	return ui.row {
		id = "bots-all-bar",
		w_full = true,
		shrink = 0,
		items = "center",
		mt = ui.raw(14, "the mockup's bar"),
		mb = ui.raw(16, "the mockup's bar"),
		ds.Tabs {
			value = tab,
			look = "pill",
			size = "sm",
			label = ui.t("bots.title"),
			options = {
				{
					value = "yours",
					label = ui.t("bots.all.yours"),
					count = function(): number
						return #store.active()
					end,
				},
				{
					value = "archived",
					label = ui.t("bots.all.archived"),
					count = function(): number
						return #store.archived()
					end,
				},
			},
		},
		ui.div { grow = 1 },
		ds.Segmented {
			id = "bots-all-layout",
			value = mode,
			label = ui.t("bots.all.layout"),
			options = {
				{ value = "tiles", label = ui.t("bots.all.tiles"), id = "bots-all-mode-tiles" },
				{ value = "graph", label = ui.t("bots.all.graph"), id = "bots-all-mode-graph" },
			},
		},
	}
end

local function body_key(): string
	if store.list:get().state ~= "ready" then
		return ""
	end
	if #store.active() + #store.archived() == 0 then
		return "none"
	end
	local which = tab:get()
	if #listed(which) == 0 then
		return `empty:{which}`
	end
	return `{mode:get()}:{which}`
end

M.Page = ui.component(function(): Node
	local swap = motion.ms(SWAP_MS)
	return ui.column {
		id = "bots-all",
		w_full = true,
		h_full = true,
		pt = ui.raw(26, "the mockup's page"),
		px = ui.raw(34, "the mockup's page"),
		Head(),
		ui.show(function(): boolean
			return body_key() ~= "none"
		end, Bar()),
		ui.presence(body_key, function(key: string): Node
			local kind, which = string.match(key, "^(%a+):(%a+)$")
			if key == "none" then
				return Empty("none")
			elseif kind == "empty" then
				return Empty(which :: string)
			elseif kind == "tiles" then
				return Tiles(which :: string)
			elseif kind == "graph" then
				return Graph(which :: string)
			end
			return ui.div {}
		end, {
			w_full = true,
			grow = 1,
			min_h = 0,
			enter = motion.transition { opacity = { 0, 1 }, duration = swap, ease = EASE },
			exit = motion.transition { opacity = 0, duration = swap, ease = EASE },
		}),
	}
end)

return M
