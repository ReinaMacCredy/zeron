local ds = require("@ds")
local toast = require("@ds/toast")
local Menu = require("@app/screens/bots/menu")
local motion = require("@ds/motion")
local store = require("@app/screens/bots/store")
local avatar = require("@app/screens/bots/avatar")
local templates = require("@app/screens/bots/templates")

local M = {}

local ALL = "all"
local RISE_MS, STEP_MS = 320, 45
local EASE = "cubicBezier(.25, .8, .25, 1)"
local COLS = "repeat(auto-fill, minmax(200, 1fr))"

local function rise(i: number, node: Node, y: number?, w: any?): Node
	return ui.presence(function(): string
		return "in"
	end, function(): Node
		return node
	end, {
		w = w,
		initial = true,
		enter = motion.transition {
			opacity = { 0, 1 },
			y = { y or 5, 0 },
			duration = RISE_MS,
			delay = (i - 1) * STEP_MS,
			ease = EASE,
		},
	})
end

local function reason(err: any): string?
	local why = if type(err) == "table" or type(err) == "userdata" then err.message else err
	return if why ~= nil then tostring(why) else nil
end

local function add(t: templates.Template, id: string)
	local bot = store.find(id)
	if not bot then
		return
	end
	local name = bot.name
	local function failed(why: string?)
		toast.show { title = ui.t("bots.templates.add_failed", { name = name }), body = why, tone = "danger" }
	end
	local p, why = store.append(bot, t.instructions)
	if not p then
		failed(why)
		return
	end
	p:after(function()
		toast.show { title = ui.t("bots.templates.added", { name = name }), tone = "success" }
	end, function(err: any)
		failed(reason(err))
	end)
end

local function entries(t: templates.Template): { Menu.Entry }
	local into: Menu.Entry = {
		id = `tpl-add-{t.id}`,
		label = ui.t("bots.templates.add_to"),
		icon = "document-add",
		disabled = true,
	}
	if #store.active() > 0 then
		into.disabled = nil
		into.submenu = {
			title = ui.t("bots.templates.add_to"),
			width = 200,
			entries = function(): { Menu.Entry }
				local out: { Menu.Entry } = {}
				for _, b in store.active() do
					local id = b.id
					table.insert(out, {
						id = `tpl-add-{t.id}-{id}`,
						label = b.name,
						on_select = function()
							add(t, id)
						end,
					})
				end
				return out
			end,
		}
	end
	return {
		{
			id = `tpl-new-{t.id}`,
			label = ui.t("bots.templates.new_bot"),
			icon = "plus",
			on_select = function()
				store.new(t.id)
			end,
		},
		into,
	}
end

local Split = ui.component(function(props: { t: templates.Template, name: string, primary: boolean? }): Node
	local t = props.t
	local open = ui.use_state(false)
	local primary = props.primary == true
	local h = if primary then ui.raw(28, "the mockup's primary split button") else ui.raw(24, "the mockup's split button")
	local ink = if primary then "$zeron.primary.text" else "$text.primary"
	local hover = if primary then "$zeron.primary.hover" else "$hover"
	local press = if primary then "$zeron.primary.active" else "$pressed"
	return ui.row {
		id = props.name,
		shrink = 0,
		h = h,
		items = "center",
		rounded = ui.raw(8, "the mockup's split button"),
		overflow = "hidden",
		bg = if primary then "$zeron.primary.bg" else "#00000000",
		border = if primary then nil else 1,
		border_color = if primary then nil else "$border.subtle",
		ui.button {
			id = `{props.name}-create`,
			label = ui.t("bots.templates.create"),
			h_full = true,
			px = ui.raw(if primary then 11 else 9, "the mockup's split button"),
			items = "center",
			bg = "#00000000",
			hover = { bg = hover },
			active = { bg = press },
			cursor = "pointer",
			on_click = function()
				store.new(t.id)
			end,
			ui.text {
				ui.t("bots.templates.create"),
				text_size = ui.raw(if primary then 12 else 11.5, "the mockup's split button"),
				weight = "$font.weight.medium",
				color = ink,
			},
		},
		ui.div {
			w = 1,
			h_full = true,
			shrink = 0,
			bg = if primary then ink else "$border.subtle",
			opacity = if primary then 0.18 else 1,
		},
		Menu.Popup {
			open = open,
			label = ui.t("bots.templates.more_ways"),
			width = 196,
			placement = { side = "bottom", align = "start", offset = 4 },
			items = function(): { Menu.Entry }
				return entries(t)
			end,
			anchor = ui.button {
				id = `{props.name}-more`,
				label = ui.t("bots.templates.more_ways"),
				expanded = function(): boolean
					return open:get()
				end,
				h = h,
				px = ui.raw(6, "the mockup's split caret"),
				items = "center",
				justify = "center",
				bg = function(): string
					return if open:get() then hover else "#00000000"
				end,
				hover = { bg = hover },
				active = { bg = press },
				cursor = "pointer",
				color = ink,
				on_click = ui.toggle(open),
				ds.Icon { name = "alt-arrow-down", size = 12 },
			},
		},
	}
end)

local function Tag(words: string): Node
	return ui.text {
		words,
		literal = true,
		shrink = 0,
		px = ui.raw(7, "the mockup's tag"),
		py = ui.raw(2, "the mockup's tag"),
		rounded = ui.raw(6, "the mockup's tag"),
		bg = "$zeron.secondary.bg",
		text_size = ui.raw(10.5, "the mockup's tag"),
		color = "$text.secondary",
	}
end

local function LearnMore(t: templates.Template): Node
	return ui.button {
		id = `tpl-learn-{t.id}`,
		label = ui.t("bots.templates.learn_more"),
		h = ui.raw(24, "the mockup's learn more"),
		px = ui.raw(7, "the mockup's learn more"),
		items = "center",
		rounded = ui.raw(7, "the mockup's learn more"),
		bg = "#00000000",
		hover = { bg = "$hover", color = "$text.primary" },
		active = { bg = "$pressed" },
		cursor = "pointer",
		color = "$text.secondary",
		on_click = function()
			store.show("template:" .. t.id)
		end,
		ui.text { ui.t("bots.templates.learn_more"), text_size = ui.raw(11.5, "the mockup's learn more") },
	}
end

local function Card(t: templates.Template, big: boolean): Node
	local blob = avatar.Avatar { size = if big then 50 else 26, look = t.avatar :: avatar.Look, blinks = avatar.phase(t.name) }
	return ui.column {
		id = `tpl-card-{t.id}`,
		class = "tpl-card",
		role = "group",
		label = t.name,
		w_full = true,
		h = ui.raw(if big then 228 else 188, "the mockup's template card"),
		rounded = ui.raw(14, "the mockup's template card"),
		overflow = "hidden",
		bg = "$hover",
		border = 1,
		border_color = "$border.subtle",
		if big
			then ui.row {
				w_full = true,
				h = ui.raw(74, "the mockup's featured art"),
				shrink = 0,
				items = "center",
				justify = "center",
				bg = "$hover",
				blob,
			}
			else nil,
		ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			items = "start",
			px = ui.raw(12, "the mockup's template card"),
			pt = if big then 0 else ui.raw(12, "the mockup's template card"),
			pb = ui.raw(12, "the mockup's template card"),
			if big then nil else blob,
			ui.text {
				t.name,
				literal = true,
				truncate = true,
				max_w = "100%",
				mt = ui.raw(9, "the mockup's template card"),
				text_size = ui.raw(13, "the mockup's template card"),
				weight = "$font.weight.semibold",
				color = "$text.primary",
			},
			ui.text {
				ui.t("bots.templates.by"),
				mt = ui.raw(1, "the mockup's template card"),
				text_size = ui.raw(11, "the mockup's template card"),
				color = "$text.tertiary",
			},
			ui.text {
				t.tagline,
				literal = true,
				w_full = true,
				wrap = true,
				lines = 2,
				truncate = true,
				mt = ui.raw(5, "the mockup's template card"),
				line_height = ui.raw(16, "the mockup's template card"),
				text_size = ui.raw(11.5, "the mockup's template card"),
				color = "$text.secondary",
			},
			ui.div { mt = ui.raw(7, "the mockup's tag"), Tag(t.category) },
			ui.div { grow = 1, min_h = ui.raw(8, "the mockup's template card") },
			ui.row {
				w_full = true,
				items = "center",
				Split { t = t, name = `tpl-split-{t.id}` },
				ui.div { grow = 1 },
				LearnMore(t),
			},
		},
	}
end

local function split(cat: string): ({ templates.Template }, { templates.Template })
	local featured: { templates.Template }, rest: { templates.Template } = {}, {}
	for _, t in templates.all do
		if cat == ALL or t.category == cat then
			table.insert(if t.featured then featured else rest, t)
		end
	end
	return featured, rest
end

local function Label(words: any, first: boolean?): Node
	return ui.text {
		words,
		mt = if first then ui.raw(6, "the mockup's section label") else ui.raw(18, "the mockup's section label"),
		mb = ui.raw(8, "the mockup's section label"),
		text_size = ui.raw(12.5, "the mockup's section label"),
		weight = "$font.weight.semibold",
		color = "$text.primary",
	}
end

local function Grid(id: string, list: { templates.Template }, big: boolean, from: number): Node
	local cells: { [any]: any } = {
		id = id,
		grid = true,
		w_full = true,
		cols = COLS,
		gap = ui.raw(10, "the mockup's template grid"),
	}
	for i, t in list do
		table.insert(cells, rise(from + i, Card(t, big), nil, "100%"))
	end
	return ui.div(cells)
end

local function Lists(cat: string): Node
	local featured, rest = split(cat)
	return ui.column {
		id = `tpl-list-{cat}`,
		w_full = true,
		if #featured > 0 then Label(ui.t("bots.templates.featured"), true) else nil,
		if #featured > 0 then Grid("tpl-featured", featured, true, 0) else nil,
		if #rest > 0 then Label(ui.t("bots.templates.all_templates"), #featured == 0) else nil,
		if #rest > 0 then Grid("tpl-all", rest, false, #featured) else nil,
	}
end

local function Chip(cat: string, words: any, literal: boolean, chosen: State<string>): Node
	local function on(): boolean
		return chosen:get() == cat
	end
	return ui.button {
		id = `tpl-cat-{cat}`,
		role = "radio",
		checked = on,
		label = words,
		h = ui.raw(26, "the mockup's category chip"),
		px = ui.raw(10, "the mockup's category chip"),
		items = "center",
		rounded = ui.raw(8, "the mockup's category chip"),
		bg = function(): string
			return if on() then "$zeron.selected.flat.bg" else "#00000000"
		end,
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		cursor = "pointer",
		on_click = function()
			chosen:set(cat)
		end,
		ui.text {
			words,
			literal = literal,
			text_size = "$font.size.sm",
			color = function(): string
				return if on() then "$text.primary" else "$text.secondary"
			end,
		},
	}
end

local function Crumb(props: { id: string, back: () -> (), label: any, tail: Node? }): Node
	return ui.row {
		id = props.id,
		w_full = true,
		h = ui.raw(44, "the mockup's crumb"),
		shrink = 0,
		px = ui.raw(10, "the mockup's crumb"),
		gap = ui.raw(6, "the mockup's crumb"),
		items = "center",
		ds.IconButton {
			id = `{props.id}-back`,
			icon = "alt-arrow-left",
			label = props.label,
			size = "sm",
			tone = "quiet",
			on_click = props.back,
		},
		ui.text { ui.t("bots.templates.title"), shrink = 0, text_size = "$font.size.sm", color = "$text.secondary" },
		props.tail,
	}
end

M.Page = ui.component(function(): Node
	local cat = ui.use_state(ALL)
	local chips: { [any]: any } = {
		id = "tpl-cats",
		role = "radiogroup",
		label = ui.t("bots.templates.categories"),
		gap = ui.raw(2, "the mockup's category chips"),
		items = "center",
		flex_wrap = true,
		mt = ui.raw(12, "the mockup's category chips"),
		mb = ui.raw(10, "the mockup's category chips"),
		Chip(ALL, ui.t("bots.templates.all"), false, cat),
	}
	for _, c in templates.CATEGORIES do
		table.insert(chips, Chip(c, c, true, cat))
	end
	return ui.column {
		id = "bots-templates",
		w_full = true,
		h_full = true,
		Crumb {
			id = "tpl-lib-head",
			label = ui.t("bots.templates.back"),
			back = function()
				store.show("home")
			end,
		},
		ui.scroll {
			id = "bots-templates-scroll",
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				px = ui.raw(34, "the mockup's library inset"),
				pt = ui.raw(4, "the mockup's library inset"),
				pb = "$space.6",
				ui.text {
					ui.t("bots.templates.heading"),
					role = "heading",
					text_size = ui.raw(18, "the mockup's library heading"),
					weight = "$font.weight.semibold",
					color = "$text.primary",
				},
				ui.text {
					ui.t("bots.templates.sub"),
					mt = ui.raw(2, "the mockup's library heading"),
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
				ui.row(chips),
				ui.presence(function(): string
					return cat:get()
				end, Lists, {
					w_full = true,
					enter = motion.transition { opacity = { 0, 1 }, duration = 200, delay = 90, ease = EASE },
					exit = motion.transition { opacity = 0, duration = 160, ease = EASE },
				}),
			},
		},
	}
end)

local function Section(words: any): Node
	return ui.text {
		words,
		mt = ui.raw(18, "the mockup's detail section"),
		mb = ui.raw(8, "the mockup's detail section"),
		text_size = ui.raw(12.5, "the mockup's detail section"),
		weight = "$font.weight.semibold",
		color = "$text.primary",
	}
end

local function Sets(id: string, icon: string, words: any): Node
	return ui.row {
		id = id,
		h = ui.raw(22, "the mockup's chip"),
		px = ui.raw(8, "the mockup's chip"),
		gap = ui.raw(5, "the mockup's chip"),
		items = "center",
		rounded = "$radius.full",
		bg = "$zeron.secondary.bg",
		color = "$text.secondary",
		ds.Icon { name = icon :: any, size = 12 },
		ui.text { words, text_size = ui.raw(11.5, "the mockup's chip"), color = "$text.secondary" },
	}
end

local function lines_of(text: string): number
	local n = 1
	for _ in string.gmatch(text, "\n") do
		n += 1
	end
	return n
end

local function Detail(t: templates.Template): Node
	local sets: { [any]: any } = {
		id = "tpl-sets",
		gap = ui.raw(6, "the mockup's chips"),
		flex_wrap = true,
		Sets("tpl-sets-instructions", "pen", ui.t("bots.templates.sets_instructions", { n = lines_of(t.instructions) })),
	}
	if t.schedules then
		table.insert(sets, Sets("tpl-sets-schedules", "clock-circle", ui.t("bots.templates.sets_schedules")))
	end
	if t.memory then
		table.insert(sets, Sets("tpl-sets-memory", "lightbulb-minimalistic", ui.t("bots.templates.sets_memory")))
	end
	return ui.column {
		id = "bots-template",
		w_full = true,
		h_full = true,
		Crumb {
			id = "tpl-head",
			label = ui.t("bots.templates.to_library"),
			back = function()
				store.show("templates")
			end,
			tail = ui.row {
				gap = ui.raw(7, "the mockup's crumb"),
				items = "center",
				min_w = 0,
				ui.div { rotate = -90, color = "$text.tertiary", ds.Icon { name = "alt-arrow-down", size = 12 } },
				avatar.Avatar { size = 14, look = t.avatar :: avatar.Look },
				ui.text { t.name, literal = true, truncate = true, text_size = "$font.size.sm", weight = "$font.weight.medium", color = "$text.primary" },
			},
		},
		ui.scroll {
			id = "bots-template-scroll",
			w_full = true,
			grow = 1,
			min_h = 0,
			ui.column {
				w_full = true,
				max_w = ui.raw(640, "the mockup's detail column"),
				px = ui.raw(34, "the mockup's detail inset"),
				pt = ui.raw(6, "the mockup's detail inset"),
				pb = "$space.6",
				items = "start",
				avatar.Avatar { id = "tpl-avatar", size = 48, look = t.avatar :: avatar.Look, blinks = avatar.phase(t.name) },
				ui.text {
					t.name,
					id = "tpl-name",
					role = "heading",
					literal = true,
					mt = ui.raw(10, "the mockup's detail heading"),
					text_size = ui.raw(17, "the mockup's detail heading"),
					weight = "$font.weight.semibold",
					color = "$text.primary",
				},
				ui.row {
					mt = ui.raw(3, "the mockup's detail heading"),
					gap = "$space.2",
					items = "center",
					ui.text { ui.t("bots.templates.by"), text_size = "$font.size.sm", color = "$text.tertiary" },
					Tag(t.category),
				},
				ui.text {
					t.about,
					id = "tpl-about",
					literal = true,
					w_full = true,
					wrap = true,
					mt = ui.raw(8, "the mockup's detail text"),
					line_height = ui.raw(19, "the mockup's detail text"),
					text_size = ui.raw(12.5, "the mockup's detail text"),
					color = "$text.secondary",
				},
				ui.row {
					mt = ui.raw(12, "the mockup's detail actions"),
					items = "center",
					Split { t = t, name = "tpl-split", primary = true },
				},
				ui.column {
					id = "tpl-sample",
					w_full = true,
					mt = ui.raw(14, "the mockup's sample"),
					px = ui.raw(14, "the mockup's sample"),
					py = ui.raw(16, "the mockup's sample"),
					gap = ui.raw(6, "the mockup's sample"),
					items = "end",
					rounded = ui.raw(14, "the mockup's sample"),
					bg = "$hover",
					border = 1,
					border_color = "$border.subtle",
					ui.text { ui.t("bots.templates.sample"), text_size = ui.raw(11.5, "the mockup's sample"), color = "$text.tertiary" },
					rise(1, ui.text {
						t.sample,
						id = "tpl-sample-msg",
						literal = true,
						wrap = true,
						max_w = ui.raw(372, "the mockup's sample bubble"),
						px = ui.raw(11, "the mockup's sample bubble"),
						py = ui.raw(8, "the mockup's sample bubble"),
						rounded = ui.raw(12, "the mockup's sample bubble"),
						bg = "$zeron.secondary.bg",
						line_height = ui.raw(17, "the mockup's sample bubble"),
						text_size = ui.raw(11.5, "the mockup's sample bubble"),
						color = "$text.primary",
					}, 8),
				},
				Section(ui.t("bots.templates.sets_up")),
				ui.row(sets),
				Section(ui.t("bots.templates.instructions")),
				ui.scroll {
					id = "tpl-instructions",
					w_full = true,
					max_h = ui.raw(240, "the mockup's instructions card"),
					rounded = ui.raw(12, "the mockup's instructions card"),
					border = 1,
					border_color = "$border.subtle",
					ui.text {
						t.instructions,
						literal = true,
						selectable = true,
						w_full = true,
						wrap = true,
						px = ui.raw(14, "the mockup's instructions card"),
						py = ui.raw(12, "the mockup's instructions card"),
						line_height = ui.raw(19.5, "the mockup's instructions line"),
						text_size = "$font.size.md",
						color = "$text.secondary",
					},
				},
			},
		},
	}
end

local function Missing(): Node
	return ui.column {
		id = "bots-template",
		w_full = true,
		h_full = true,
		Crumb {
			id = "tpl-head",
			label = ui.t("bots.templates.to_library"),
			back = function()
				store.show("templates")
			end,
		},
		ui.column {
			id = "tpl-missing",
			w_full = true,
			grow = 1,
			min_h = 0,
			ds.EmptyState {
				icon = "search",
				title = ui.t("bots.templates.not_found") :: any,
				body = ui.t("bots.templates.not_found_body") :: any,
				action = {
					label = ui.t("bots.templates.to_library") :: any,
					on_click = function()
						store.show("templates")
					end,
				},
				fill = true,
			},
		},
	}
end

M.Template = ui.component(function(props: { id: string }): Node
	local t = templates.find(props.id)
	return if t then Detail(t) else Missing()
end)

return M
