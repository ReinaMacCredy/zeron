local ds = require("@ds")
local dialog = require("@ds/dialog")
local locale = require("@ds/locale")
local motion = require("@ds/motion")
local store = require("@app/screens/bots/store")
local avatar = require("@app/screens/bots/avatar")
local editor = require("@app/screens/bots/editor")
local templates = require("@app/screens/bots/templates")

local M = {}

local IN = { duration = 160, ease = "out(3)" }
local OUT = { duration = 130, ease = "in(2)" }
local STEP = { duration = 200, ease = "outCubic" }
local POP = { duration = 300, ease = "outCubic" }
local CLEAR = "#00000000"

local CLUSTER = {
	{ frame = "sun", color = "yellow", size = 62, left = 18, top = 30 },
	{ frame = "hexagon", color = "green", size = 58, left = 96, top = 14 },
	{ frame = "cloud", color = "red", size = 86, left = 54, top = 52 },
	{ frame = "flower", color = "violet", size = 54, left = 128, top = 70 },
}

local function trimmed(s: string): string
	return string.match(s, "^%s*(.-)%s*$") or ""
end

local function reason(err: any): string
	local why = if type(err) == "table" or type(err) == "userdata" then err.message else err
	return if why ~= nil and tostring(why) ~= "" then tostring(why) else ""
end

local function choices(extra: string?): { templates.Template }
	local out: { templates.Template } = {}
	for _, t in templates.all do
		if t.featured or t.id == extra then
			table.insert(out, t)
		end
	end
	return out
end

local function step_in(): { [string]: any }?
	return motion.transition { opacity = { 0, 1 }, x = { 10, 0 }, duration = STEP.duration, ease = STEP.ease }
end

local function step_out(): { [string]: any }?
	return motion.transition { opacity = 0, duration = 120, ease = "outQuad" }
end

local function pop(): { [string]: any }?
	return motion.transition { opacity = { 0.2, 1 }, scale = { 0.88, 1 }, duration = POP.duration, ease = POP.ease }
end

local function focus_soon(el: Element)
	ui.after(0, function()
		el:focus()
	end)
end

local function heading(words: any): Node
	return ui.text { words, role = "heading", text_size = ui.raw(15, "the mockup's dialog heading"), weight = "$font.weight.semibold", color = "$text.primary" }
end

local function para(words: any): Node
	return ui.text {
		words,
		w_full = true,
		max_w = ui.raw(320, "the mockup's dialog line"),
		mt = ui.raw(4, "the mockup's dialog line"),
		mb = ui.raw(12, "the mockup's dialog line"),
		wrap = true,
		line_height = ui.raw(17.5, "the mockup's dialog line"),
		text_size = "$font.size.sm",
		color = "$text.secondary",
	}
end

local function face_title(words: any): Node
	return ui.text {
		words,
		literal = true,
		truncate = true,
		max_w = ui.raw(200, "the mockup's art face"),
		mt = ui.raw(10, "the mockup's art face"),
		text_size = ui.raw(15, "the mockup's art face"),
		weight = "$font.weight.semibold",
		color = "$text.primary",
	}
end

local function face_line(words: any): Node
	return ui.text {
		words,
		literal = true,
		wrap = true,
		align = "center",
		max_w = ui.raw(180, "the mockup's art face"),
		text_size = ui.raw(11.5, "the mockup's art face"),
		color = "$text.tertiary",
	}
end

local function face(children: { any }): Node
	local props: { [any]: any } = { w_full = true, h_full = true, items = "center", justify = "center", gap = ui.raw(6, "the mockup's art face") }
	for _, c in children do
		table.insert(props, c)
	end
	return ui.column(props)
end

local function Cluster(): Node
	local spots: { [any]: any } = { relative = true, w = ui.raw(196, "the mockup's blob cluster"), h = ui.raw(148, "the mockup's blob cluster") }
	for i, b in CLUSTER do
		table.insert(spots, ui.div {
			absolute = true,
			left = ui.raw(b.left, "the mockup's blob cluster"),
			top = ui.raw(b.top, "the mockup's blob cluster"),
			avatar.Avatar { size = b.size, blinks = i - 1, look = { frame = b.frame, color = b.color } },
		})
	end
	return ui.div(spots)
end

local function Foot(children: { any }): Node
	local props: { [any]: any } = { w_full = true, shrink = 0, pt = ui.raw(10, "the mockup's dialog foot"), gap = "$space.2", items = "center", justify = "end" }
	for _, c in children do
		table.insert(props, c)
	end
	return ui.row(props)
end

local function Pill(props: { [any]: any }): Node
	props.size = "sm"
	props.shape = "pill"
	return ds.Button(props)
end

local Body = ui.component(function(props: { close: () -> () }): Node
	local asked = store.creating:peek()
	local named = templates.find(asked and asked.template)
	local list = choices(named and named.id)
	local pick = ui.use_state(if named then named.id else "")
	local step = ui.use_state("pick")
	local name = ui.use_state("")
	local look = ui.use_state(avatar.random())
	local working = ui.use_state(false)
	local said = ui.use_state(nil :: string?)
	local seeded: string? = nil

	local function chosen(): templates.Template?
		return templates.find(pick:get())
	end
	local function go_on()
		local id = pick:peek()
		if seeded ~= id then
			seeded = id
			local t = templates.find(id)
			ui.batch(function()
				name:set(if t then t.name else "")
				look:set(if t then { frame = t.avatar.frame, color = t.avatar.color } else avatar.random())
			end)
		end
		said:set(nil)
		step:set("look")
	end
	local function ready(): boolean
		return trimmed(name:get()) ~= ""
	end
	local function create()
		local typed = trimmed(name:peek())
		if working:peek() or typed == "" then
			return
		end
		local t = templates.find(pick:peek())
		local l = look:peek()
		ui.batch(function()
			working:set(true)
			said:set(nil)
		end)
		local p = store.create {
			name = string.sub(typed, 1, editor.NAME_MAX),
			avatar = { frame = l.frame, color = l.color },
			instructions = if t then t.instructions else nil,
			schedules = if t then t.schedules else nil,
			memory = if t then t.memory else nil,
		}
		if not p then
			ui.batch(function()
				working:set(false)
				said:set(locale.s("bots.create.failed_plain"))
			end)
			return
		end
		p:after(function()
			working:set(false)
			props.close()
		end, function(err: any)
			local why = reason(err)
			ui.batch(function()
				working:set(false)
				said:set(if why ~= "" then locale.s("bots.create.failed", { reason = why }) else locale.s("bots.create.failed_plain"))
			end)
		end)
	end

	local function Choice(t: templates.Template?): Node
		local key = if t then t.id else ""
		local function on(): boolean
			return pick:get() == key
		end
		return ui.button {
			id = `bot-create-choice-{if t then t.id else "blank"}`,
			role = "radio",
			checked = on,
			label = if t then t.name else ui.t("bots.create.blank"),
			w_full = true,
			h = ui.raw(30, "the mockup's starter row"),
			shrink = 0,
			px = ui.raw(9, "the mockup's starter row"),
			gap = ui.raw(9, "the mockup's starter row"),
			items = "center",
			justify = "start",
			rounded = ui.raw(8, "the mockup's starter row"),
			border = 1,
			border_color = function(): string
				return if on() then "$border.subtle" else CLEAR
			end,
			bg = function(): string
				return if on() then "$zeron.selected.flat.bg" else CLEAR
			end,
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			cursor = "pointer",
			on_mount = if pick:peek() == key then focus_soon else nil,
			on_click = function()
				pick:set(key)
			end,
			on_double_click = function()
				pick:set(key)
				go_on()
			end,
			on_key = function(e: any): boolean?
				if e.key == "Enter" and not (e.shift or e.cmd or e.alt or e.ctrl) then
					pick:set(key)
					go_on()
					return true
				end
				return nil
			end,
			if t
				then avatar.Avatar { size = 18, look = { frame = t.avatar.frame, color = t.avatar.color } }
				else ui.div {
					w = 18,
					h = 18,
					shrink = 0,
					items = "center",
					justify = "center",
					color = "$text.secondary",
					ds.Icon { name = "plus", size = 13 },
				},
			ui.text {
				if t then t.name else ui.t("bots.create.blank"),
				literal = t ~= nil,
				shrink = 0,
				text_size = ui.raw(12.5, "the mockup's starter row"),
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
			ui.text {
				if t then t.tagline else ui.t("bots.create.blank_line"),
				literal = t ~= nil,
				truncate = true,
				grow = 1,
				min_w = 0,
				text_size = ui.raw(11.5, "the mockup's starter row"),
				color = "$text.tertiary",
			},
		}
	end

	local function PickStep(): Node
		local rows: { [any]: any } = { id = "bot-create-choices", role = "radiogroup", label = ui.t("bots.create.start_from"), w_full = true, Choice(nil) }
		for _, t in list do
			table.insert(rows, Choice(t))
		end
		return ui.column {
			id = "bot-create-pick",
			w_full = true,
			h_full = true,
			heading(ui.t("bots.create.pick_title")),
			para(ui.t("bots.create.pick_body")),
			ui.scroll { w_full = true, grow = 1, min_h = 0, mt = ui.raw(6, "the mockup's starter list"), ui.column(rows) },
			Foot {
				ui.button {
					ui.t("bots.create.browse"),
					id = "bot-create-browse",
					label = ui.t("bots.create.browse"),
					p = 0,
					bg = CLEAR,
					hover = { bg = CLEAR, color = "$text.primary" },
					active = { bg = CLEAR },
					cursor = "pointer",
					text_size = "$font.size.sm",
					color = "$text.secondary",
					on_click = function()
						props.close()
						store.show("templates")
					end,
				},
				ui.div { grow = 1 },
				Pill { ui.t("bots.create.continue"), id = "bot-create-continue", tone = "primary", on_click = go_on },
			},
		}
	end

	local function Shape(s: string): Node
		local function on(): boolean
			return look:get().frame == s
		end
		return ui.button {
			id = `bot-create-shape-{s}`,
			role = "radio",
			checked = on,
			label = s,
			grow = 1,
			basis = 0,
			min_w = 0,
			h = ui.raw(54, "the mockup's shape cell"),
			p = 0,
			items = "center",
			justify = "center",
			rounded = ui.raw(12, "the mockup's shape cell"),
			border = ui.raw(1.5, "the mockup's shape ring"),
			border_color = function(): string
				return if on() then "$text.tertiary" else CLEAR
			end,
			bg = function(): string
				return if on() then "$zeron.selected.flat.bg" else CLEAR
			end,
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			cursor = "pointer",
			on_click = function()
				look:set({ frame = s, color = look:peek().color })
			end,
			avatar.Avatar {
				size = 38,
				look = function(): avatar.Look
					return { frame = s, color = look:get().color }
				end,
			},
		}
	end

	local function Color(c: string): Node
		local function on(): boolean
			return look:get().color == c
		end
		return ui.button {
			id = `bot-create-color-{c}`,
			role = "radio",
			checked = on,
			label = c,
			w = 26,
			h = 26,
			p = 0,
			items = "center",
			justify = "center",
			rounded = "$radius.full",
			bg = CLEAR,
			hover = { bg = CLEAR },
			border = 2,
			border_color = function(): string
				return if on() then "$text.primary" else CLEAR
			end,
			cursor = "pointer",
			on_click = function()
				look:set({ frame = look:peek().frame, color = c })
			end,
			ui.div { w = 18, h = 18, rounded = "$radius.full", bg = ui.raw(avatar.hex(c), "a Bot colour") },
		}
	end

	local function LookStep(): Node
		local half = #avatar.SHAPES // 2
		local top: { [any]: any } = { w_full = true, gap = ui.raw(8, "the mockup's shape grid") }
		local bottom: { [any]: any } = { w_full = true, gap = ui.raw(8, "the mockup's shape grid") }
		for i, s in avatar.SHAPES do
			table.insert(if i <= half then top else bottom, Shape(s))
		end
		local colors: { [any]: any } = {
			id = "bot-create-colors",
			role = "radiogroup",
			label = ui.t("bots.create.color"),
			w_full = true,
			mt = ui.raw(12, "the mockup's colour row"),
			px = ui.raw(4, "the mockup's colour row"),
			justify = "between",
			items = "center",
		}
		for _, c in avatar.COLORS do
			table.insert(colors, Color(c))
		end
		return ui.column {
			id = "bot-create-look",
			w_full = true,
			h_full = true,
			heading(ui.t("bots.create.look_title")),
			para(ui.t("bots.create.look_body")),
			ui.column {
				id = "bot-create-shapes",
				role = "radiogroup",
				label = ui.t("bots.create.shape"),
				w_full = true,
				gap = ui.raw(8, "the mockup's shape grid"),
				ui.row(top),
				ui.row(bottom),
			},
			ui.row(colors),
			ui.div { grow = 1 },
			ui.show(function(): boolean
				return said:get() ~= nil
			end, ui.text {
				function(): string
					return said:get() or ""
				end,
				id = "bot-create-said",
				role = "alert",
				literal = true,
				w_full = true,
				wrap = true,
				pt = "$space.2",
				text_size = "$font.size.sm",
				color = "$danger",
			}),
			Foot {
				Pill {
					ui.t("bots.create.back"),
					id = "bot-create-back",
					tone = "secondary",
					on_click = function()
						said:set(nil)
						step:set("pick")
					end,
				},
				Pill {
					ui.t("bots.create.create"),
					id = "bot-create-create",
					tone = "primary",
					busy = working,
					disabled = function(): boolean
						return not ready()
					end,
					on_click = create,
				},
			},
		}
	end

	local function PickFace(): Node
		return face {
			ui.presence(function(): string
				return pick:get()
			end, function(id: string): Node
				local t = templates.find(id)
				if not t then
					return Cluster()
				end
				return avatar.Avatar { size = 96, blinks = avatar.phase(t.name), look = { frame = t.avatar.frame, color = t.avatar.color } }
			end, { enter = pop() }),
			face_title(function(): string
				local t = chosen()
				return if t then t.name else locale.s("bots.create.your_bot")
			end),
			face_line(function(): string
				local t = chosen()
				return if t then t.tagline else locale.s("bots.create.blank_line")
			end),
		}
	end

	local function LookFace(): Node
		return face {
			ui.presence(function(): string
				return look:get().frame or "round"
			end, function(): Node
				return avatar.Avatar {
					id = "bot-create-preview",
					size = 104,
					blinks = 0,
					look = function(): avatar.Look
						return look:get()
					end,
				}
			end, { enter = pop() }),
			ui.div {
				mt = ui.raw(10, "the mockup's name field"),
				on_mount = focus_soon,
				ds.TextField {
					value = name,
					name = ui.t("bots.create.name"),
					placeholder = ui.t("bots.create.name_hint"),
					w = 180,
					select_on_focus = true,
					on_key = function(e: any): boolean?
						if e.key == "Enter" and not (e.shift or e.cmd or e.alt or e.ctrl) then
							create()
							return true
						end
						return nil
					end,
				},
			},
			face_line(function(): string
				local t = chosen()
				return if t then t.tagline else locale.s("bots.create.blank_line")
			end),
		}
	end

	local function steps(build: (string) -> Node): Node
		return ui.presence(function(): string
			return step:get()
		end, build, { absolute = true, left = 0, top = 0, right = 0, bottom = 0, enter = step_in(), exit = step_out() })
	end

	return ui.row {
		w_full = true,
		h_full = true,
		ui.div {
			id = "bot-create-art",
			relative = true,
			w = ui.raw(236, "the mockup's art pane"),
			shrink = 0,
			m = ui.raw(8, "the mockup's art pane"),
			rounded = ui.raw(12, "the mockup's art pane"),
			bg = "$zeron.secondary.bg",
			overflow = "hidden",
			steps(function(s: string): Node
				return if s == "look" then LookFace() else PickFace()
			end),
		},
		ui.div {
			relative = true,
			grow = 1,
			min_w = 0,
			steps(function(s: string): Node
				return ui.column {
					w_full = true,
					h_full = true,
					pt = ui.raw(22, "the mockup's dialog step"),
					pr = ui.raw(22, "the mockup's dialog step"),
					pb = ui.raw(16, "the mockup's dialog step"),
					pl = ui.raw(14, "the mockup's dialog step"),
					if s == "look" then LookStep() else PickStep(),
				}
			end),
			ui.div {
				absolute = true,
				right = ui.raw(12, "the mockup's close mark"),
				top = ui.raw(12, "the mockup's close mark"),
				ds.IconButton { id = "bot-create-close", icon = "close", label = ui.t("common.close"), size = "sm", tone = "quiet", on_click = props.close },
			},
		},
	}
end)

M.Dialog = ui.component(function(): Node
	local wanted = ui.computed(function(): boolean
		return store.creating:get() ~= nil
	end)
	local phase = ui.use_state(if store.creating:peek() then 1 else 0)
	local shown = ui.use_state(store.creating:peek() ~= nil)
	local moving: any = nil
	ui.effect(function()
		local want = wanted:get()
		if moving then
			moving:cancel()
			moving = nil
		end
		if want then
			shown:set(true)
			local opening: TableParams = { value = 1, duration = IN.duration, ease = IN.ease }
			moving = anime.animate(phase, motion.params(opening))
		elseif shown:peek() then
			local closing: TableParams = {
				value = 0,
				duration = OUT.duration,
				ease = OUT.ease,
				onComplete = function()
					shown:set(false)
				end,
			}
			moving = anime.animate(phase, motion.params(closing))
		end
	end)
	local function close()
		store.creating:set(nil)
	end
	return ui.modal {
		open = function(): boolean
			return shown:get()
		end,
		on_close = close,
		label = ui.t("bots.create.title"),
		w = ui.raw(640, "the mockup's dialog"),
		h = ui.raw(398, "the mockup's dialog"),
		p = 0,
		gap = 0,
		rounded = ui.raw(18, "the mockup's dialog"),
		bg = CLEAR,
		border = 0,
		shadow = "$zeron.dialog.stage",
		build = function(): Node
			local box = dialog.panel {
				id = "bot-create",
				w_full = true,
				h_full = true,
				p = 0,
				gap = 0,
				overflow = "hidden",
				opacity = function(): number
					return phase:get()
				end,
				scale = function(): number
					return 0.96 + 0.04 * phase:get()
				end,
				Body { close = close },
			}
			box.rounded = ui.raw(18, "the mockup's dialog")
			return ui.column(box)
		end,
	}
end)

return M
