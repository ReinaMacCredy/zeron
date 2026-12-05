--!strict
local Dialog = require("@ds/dialog")
local Button = require("@ds/button")
local IconButton = require("@ds/icon_button").IconButton
local Icon = require("@ds/icon")
local FileIcon = require("@ds/file_icons")
local Segmented = require("@ds/segmented")
local banner = require("@ds/banner")
local control = require("@ds/control")
local motion = require("@ds/motion")
local locale = require("@ds/locale")
local toast = require("@ds/toast")
local sessions = require("@account/sessions")
local store = require("@app/screens/instructions/store")

local M = {}

local PANE_H = 300
local TAB_MS = 160
local PANE_MS = 140
local STAGGER_MS = 70
local RISE_MS = 180
local RISE = 5
local COLLAPSE_MS = 160
local FADE_MS = 140
local LINE = 19
local RADIUS = ui.raw(10, "the mockup's list and field corner")
local ROW_Y = ui.raw(7, "the mockup's line row padding")
local BOX_PAD = ui.raw(10, "the mockup's field and tab padding")
local INSET = ui.raw(18, "the mockup's dialog inset")

local function tilde(path: string): string
	local home = sessions.now:get().home
	if home and string.sub(path, 1, #home + 1) == home .. "/" then
		return "~" .. string.sub(path, #home + 1)
	end
	return path
end

local function placeholder(id: string, name: string): string
	if name == "CLAUDE.md" and store.needs_import(id, name) then
		return locale.s("instructions.placeholder.beyond_agents")
	end
	return locale.s(if name == "CLAUDE.md" then "instructions.placeholder.claude" else "instructions.placeholder.agents")
end

local function status(id: string, name: string): string
	local f = store.file(id, name)
	local s = store.of(id)
	if store.dirty(f) then
		return locale.s("instructions.status.unsaved")
	elseif not s or not s.known then
		return locale.s("instructions.status.reading")
	elseif f.unread then
		return locale.s("instructions.status.unread")
	elseif f.readonly == "symlink" then
		return locale.s("instructions.status.symlink")
	elseif f.readonly then
		return locale.s("instructions.status.readonly")
	elseif not f.exists then
		return locale.s("instructions.status.created_on_save")
	end
	local c = store.chat(id)
	if c and c.work_path then
		return locale.s("instructions.status.worktree")
	end
	return locale.s("instructions.status.folder", { folder = tilde(store.folder(c) or "") })
end

local function bare_text(props: { value: () -> string, on_change: (text: string) -> (), placeholder: string?, label: string, weight: string?, size: string?, on_enter: (() -> ())?, autofocus: boolean? }): Node
	local measure = ui.ref()
	local size = props.size or "$font.size.md"
	return ui.div {
		relative = true,
		w_full = true,
		min_w = 0,
		ui.textarea {
			value = props.value,
			on_change = props.on_change,
			label = props.label,
			placeholder = props.placeholder,
			placeholder_color = "$text.tertiary",
			wrap = true,
			w_full = true,
			h = function(): number
				return math.max(LINE, measure.height or LINE)
			end,
			px = 0,
			py = 0,
			bg = "#00000000",
			rounded = 0,
			border = 0,
			text_size = size,
			line_height = LINE,
			weight = props.weight,
			color = "$text.primary",
			on_mount = if props.autofocus
				then function(el: any)
					ui.after(0, function()
						el:focus()
					end)
				end
				else nil,
			on_key = function(e: any): boolean?
				if e.key == "Enter" and not (e.shift or e.cmd or e.alt or e.ctrl) then
					if props.on_enter then
						props.on_enter()
					end
					return true
				end
				return nil
			end,
		},
		ui.text {
			ref = measure,
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			opacity = 0,
			pointer_events = "none",
			aria_hidden = true,
			wrap = true,
			text_size = size,
			line_height = LINE,
			weight = props.weight,
			function(): string
				return props.value() .. "\u{200B}"
			end,
		},
	}
end

local kept = ui.state("instructions_typed", {} :: { [string]: string })

local function add_field(props: { placeholder: string, label: string, on_add: (text: string) -> (), autofocus: boolean?, id: string?, keep: string }): Node
	local was = kept:peek()[props.keep] or ""
	local typed = ui.use_state(was)
	ui.effect(function()
		local now = typed:get()
		if (kept:peek()[props.keep] or "") ~= now then
			kept:set_key(props.keep, now)
		end
	end)
	return ui.input {
		id = props.id,
		value = typed,
		label = props.label,
		placeholder = props.placeholder,
		placeholder_color = "$text.tertiary",
		w_full = true,
		h = LINE,
		px = 0,
		py = 0,
		bg = "#00000000",
		rounded = 0,
		border = 0,
		text_size = "$font.size.md",
		color = "$text.primary",
		on_mount = if props.autofocus or was ~= ""
			then function(el: any)
				ui.after(0, function()
					el:focus()
				end)
			end
			else nil,
		on_key = function(e: any): boolean?
			if e.key == "Enter" and not (e.shift or e.cmd or e.alt or e.ctrl) then
				local text = typed:peek()
				if string.find(text, "%S") then
					typed:set("")
					kept:set_key(props.keep, "")
					props.on_add(text)
				end
				return true
			end
			return nil
		end,
	}
end

local function remove_button(label: string, on_click: () -> ()): Node
	return IconButton {
		icon = "close",
		label = label,
		size = "sm",
		tone = "quiet",
		tooltip = label,
		shrink = 0,
		on_click = on_click,
	}
end

local function list_box(children: { any }): Node
	return ui.column {
		w_full = true,
		shrink = 0,
		border = 1,
		border_color = "$border.subtle",
		rounded = RADIUS,
		overflow = "hidden",
		bg = "$surface.raised",
		table.unpack(children),
	}
end

local function line_box(props: any): Node
	local out: any = {
		w_full = true,
		gap = "$space.2",
		items = "start",
		pl = "$space.3",
		pr = "$space.2",
		py = ROW_Y,
		border_sides = { 0, 0, 1, 0 },
		border_color = "$border.subtle",
	}
	for k, v in props do
		out[k] = v
	end
	return ui.row(out)
end

local function include_row(id: string, name: string, path: string, in_source: boolean): Node
	return line_box {
		items = "center",
		color = "$text.secondary",
		Icon { name = "document", size = 14 },
		ui.rich {
			grow = 1,
			min_w = 0,
			text_size = "$font.size.md",
			ui.span { locale.t("instructions.includes.before") },
			ui.span { path, font = "$font.mono", color = "$text.primary" },
		},
		if in_source
			then Button {
				locale.t("instructions.edit_in_source"),
				size = "sm",
				tone = "secondary",
				on_click = function()
					store.set_view(id, name, "source")
				end,
			}
			else ui.text { locale.t("instructions.includes.note"), shrink = 0, text_size = "$font.size.xs", color = "$text.tertiary" },
	}
end

local function rise(fresh: boolean, order: number): (State<number>, () -> number)
	local shown = ui.use_state(if fresh then 0 else 1)
	if fresh then
		ui.after(0, function()
			(anime :: any).animate(shown, motion.params({ value = 1, duration = RISE_MS, delay = order * STAGGER_MS, ease = "out(3)" }) :: any)
		end)
	end
	return shown, function(): number
		return if motion.reduced() then 0 else RISE * (1 - shown:get())
	end
end

local function each_opts(key: (item: any) -> string): any
	return { key = key, w_full = true }
end

local leaving: { [() -> ()]: boolean } = {}
local function let_go()
	local now = leaving
	leaving = {}
	for finish in now do
		finish()
	end
end

local function collapsing(): (any, (done: () -> ()) -> ())
	local box = ui.ref()
	local fade = ui.use_state(1)
	local room = ui.use_state(-1)
	local from = 0
	local props = {
		ref = box,
		w_full = true,
		overflow = "hidden",
		h = function(): number?
			local r = room:get()
			return if r < 0 then nil else from * r
		end,
		opacity = function(): number
			return fade:get()
		end,
	}
	local function go(done: () -> ())
		if room:peek() >= 0 then
			return
		end
		from = box.height or 0
		room:set(1)
		local a: any = anime
		a.animate(room, motion.params({ value = 0, duration = COLLAPSE_MS, ease = "out(3)" }))
		a.animate(fade, motion.params({ value = 0, duration = FADE_MS, ease = "out(2)" }))
		local finished = false
		local function finish()
			if finished then
				return
			end
			finished = true
			leaving[finish] = nil
			done()
		end
		leaving[finish] = true
		ui.after(if motion.reduced_now() then motion.FADE else math.max(COLLAPSE_MS, FADE_MS), finish)
	end
	return props, go
end

local function review_pane(id: string, name: string, focus_add: boolean): Node
	local f = function(): store.File
		return store.file(id, name)
	end
	local rows = ui.computed(function(): { store.Row }
		return f().rows
	end)
	local fresh_count = 0
	for _, r in f().rows do
		if r.fresh then
			fresh_count += 1
		end
	end
	if fresh_count > 0 then
		ui.after(motion.ms(fresh_count * STAGGER_MS + RISE_MS), function()
			store.settle_rows(id, name)
		end)
	end
	local drafted = f().drafted_by
	local order = 0
	return ui.column {
		w_full = true,
		gap = "$space.2",
		if drafted
			then ui.text { locale.t("instructions.drafted_by", { model = drafted }), text_size = "$font.size.sm", color = "$text.secondary" }
			else nil,
		list_box {
			if store.needs_import(id, name) then include_row(id, name, "AGENTS.md", false) else nil,
			ui.each(rows, function(r: store.Row, _i: number, row: State<store.Row>): Node
				order += 1
				local shown, lift = rise(r.fresh == true, order - 1)
				local wrap, go = collapsing()
				table.insert(wrap, line_box {
					id = `instructions-row-{r.key}`,
					opacity = function(): number
						return shown:get()
					end,
					y = lift,
					ui.column {
						grow = 1,
						min_w = 0,
						gap = ui.raw(1, "the mockup's source line under its text"),
						bare_text {
							value = function(): string
								return row:get().text
							end,
							on_change = function(text: string)
								store.set_row(id, name, r.key, text)
							end,
							label = locale.s("instructions.line"),
						},
						if r.source
							then ui.rich {
								text_size = "$font.size.sm",
								color = "$text.secondary",
								ui.span { locale.t("instructions.from") },
								ui.span { r.source, font = "$font.mono" },
							}
							else nil,
					},
					remove_button(locale.s("instructions.remove_line"), function()
						go(function()
							store.remove_row(id, name, r.key)
						end)
					end),
				})
				return ui.column(wrap)
			end, each_opts(function(r: store.Row): string
				return r.key
			end)),
			line_box {
				border_sides = { 0, 0, 0, 0 },
				add_field {
					id = "instructions-add",
					placeholder = locale.s("instructions.add_line"),
					label = locale.s("instructions.add_line"),
					autofocus = focus_add,
					keep = `{id}|{name}`,
					on_add = function(text: string)
						store.add_row(id, name, text)
					end,
				},
			},
		},
	}
end

local function draft_button(id: string, name: string): Node
	return Button {
		id = "instructions-draft",
		size = "sm",
		tone = "secondary",
		on_click = function()
			store.start_draft(id, name)
		end,
		Icon { name = "magic-stick", size = 12 },
		locale.t("instructions.draft"),
	}
end

local function empty_pane(id: string, name: string, on_first: () -> ()): Node
	local function first(text: string)
		on_first()
		store.add_row(id, name, text)
	end
	if store.needs_import(id, name) then
		return ui.column {
			w_full = true,
			gap = "$space.2",
			list_box {
				include_row(id, name, "AGENTS.md", false),
				line_box {
					border_sides = { 0, 0, 0, 0 },
					add_field { id = "instructions-first", placeholder = placeholder(id, name), label = placeholder(id, name), keep = `{id}|{name}`, on_add = first },
				},
			},
			ui.row { w_full = true, justify = "end", draft_button(id, name) },
		}
	end
	return ui.column {
		w_full = true,
		relative = true,
		min_h = 150,
		px = "$space.3",
		py = BOX_PAD,
		border = 1,
		border_color = "$border.subtle",
		rounded = RADIUS,
		bg = "$surface.raised",
		add_field { id = "instructions-first", placeholder = placeholder(id, name), label = placeholder(id, name), keep = `{id}|{name}`, on_add = first },
		ui.div { absolute = true, right = 8, bottom = 8, draft_button(id, name) },
	}
end

local function drafting_pane(id: string, name: string): Node
	return ui.column {
		w_full = true,
		relative = true,
		min_h = 150,
		px = "$space.3",
		py = BOX_PAD,
		border = 1,
		border_color = "$border.subtle",
		rounded = RADIUS,
		bg = "$surface.raised",
		ui.text { id = "instructions-drafting", locale.t("instructions.drafting"), text_size = "$font.size.md", color = "$text.secondary" },
		ui.div {
			absolute = true,
			right = 8,
			bottom = 8,
			Button {
				id = "instructions-stop",
				size = "sm",
				tone = "secondary",
				on_click = function()
					store.stop_draft(id, name)
				end,
				Icon { name = "stop", size = 12 },
				locale.t("instructions.stop"),
			},
		},
	}
end

type Shown = { key: string, kind: string, text: string, depth: number, raw: string, first: boolean, last: boolean, heading_first: boolean }

local function shown_items(id: string, name: string): { Shown }
	local doc = store.doc(id, name, store.file(id, name).text)
	local out: { Shown } = {}
	local seen = false
	for _, it in doc.items do
		if it.kind ~= "blank" then
			local prev = out[#out]
			table.insert(out, {
				key = it.key,
				kind = it.kind,
				text = it.text,
				depth = it.depth,
				raw = string.gsub(it.raw, "\r?\n$", ""),
				first = it.kind ~= "heading" and (prev == nil or prev.kind == "heading"),
				last = false,
				heading_first = it.kind == "heading" and not seen,
			})
			seen = true
		end
	end
	for i, s in out do
		local nxt = out[i + 1]
		s.last = s.kind ~= "heading" and nxt ~= nil and nxt.kind == "heading"
	end
	return out
end

local function lines_pane(id: string, name: string): Node
	local items = ui.computed(function(): { Shown }
		return shown_items(id, name)
	end)
	local function tail_open(): boolean
		local all = items:get()
		local last = all[#all]
		return last == nil or last.kind == "heading"
	end
	local function edge(s: () -> Shown): any
		return {
			border_sides = function(): any
				local now = s()
				return { if now.first then 1 else 0, 1, 1, 1 }
			end,
			border_color = "$border.subtle",
			bg = "$surface.raised",
			rounded_tl = function(): any
				return if s().first then RADIUS else 0
			end,
			rounded_tr = function(): any
				return if s().first then RADIUS else 0
			end,
			rounded_bl = function(): any
				return if s().last then RADIUS else 0
			end,
			rounded_br = function(): any
				return if s().last then RADIUS else 0
			end,
		}
	end
	return ui.column {
		w_full = true,
		ui.each(items, function(it: Shown, _i: number, row: State<Shown>): Node
			local function now(): Shown
				return row:get()
			end
			if it.kind == "heading" then
				return ui.row {
					w_full = true,
					pt = if it.heading_first then 0 else "$space.3",
					pb = ui.raw(5, "the mockup's heading gap"),
					px = ui.raw(2, "the mockup's heading inset"),
					bare_text {
						value = function(): string
							return now().text
						end,
						on_change = function(text: string)
							store.edit_item(id, name, it.key, text)
						end,
						label = locale.s("instructions.heading"),
						weight = "$font.weight.semibold",
						size = if it.depth == 1 then "$font.size.lg" else "$font.size.md",
					},
				}
			end
			local base = edge(now)
			if it.kind == "import" or it.kind == "locked" then
				base.w_full = true
				base.gap = BOX_PAD
				base.items = "center"
				base.pl = "$space.3"
				base.pr = "$space.2"
				base.py = "$space.2"
				if it.kind == "import" then
					base.color = "$text.secondary"
					table.insert(base, Icon { name = "document", size = 14 })
					table.insert(base, ui.rich {
						grow = 1,
						min_w = 0,
						text_size = "$font.size.md",
						ui.span { locale.t("instructions.includes.before") },
						ui.span { it.text, font = "$font.mono", color = "$text.primary" },
					})
				else
					table.insert(base, ui.text {
						function(): string
							return now().raw
						end,
						literal = true,
						grow = 1,
						min_w = 0,
						font = "$font.mono",
						text_size = "$font.size.sm",
						line_height = 18,
						color = "$text.secondary",
						max_h = 18 * 6,
						overflow = "hidden",
					})
				end
				table.insert(base, Button {
					locale.t("instructions.edit_in_source"),
					size = "sm",
					tone = "secondary",
					shrink = 0,
					on_click = function()
						store.set_view(id, name, "source")
					end,
				})
				return ui.row(base)
			end
			base.pl = ui.raw(12 + it.depth * 16, "the mockup's line inset, a step a nesting level")
			base.pr = "$space.2"
			base.py = ROW_Y
			base.gap = "$space.2"
			base.items = "start"
			base.w_full = true
			table.insert(base, if it.kind == "bullet" then ui.div { w = 4, h = 4, mt = "$space.2", shrink = 0, rounded = "$radius.full", bg = "$text.tertiary" } else nil)
			table.insert(base, ui.div {
				grow = 1,
				min_w = 0,
				bare_text {
					value = function(): string
						return now().text
					end,
					on_change = function(text: string)
						store.edit_item(id, name, it.key, text)
					end,
					label = locale.s("instructions.line"),
				},
			})
			local wrap, go = collapsing()
			table.insert(base, remove_button(locale.s("instructions.remove_line"), function()
				go(function()
					store.remove_item(id, name, it.key)
				end)
			end))
			table.insert(wrap, ui.row(base))
			return ui.column(wrap)
		end, each_opts(function(it: Shown): string
			return it.key
		end)),
		ui.row {
			w_full = true,
			pl = "$space.3",
			pr = "$space.2",
			py = ROW_Y,
			mt = function(): any
				return if tail_open() and #items:get() > 0 then "$space.3" else 0
			end,
			border_sides = function(): any
				return { if tail_open() then 1 else 0, 1, 1, 1 }
			end,
			border_color = "$border.subtle",
			bg = "$surface.raised",
			rounded_tl = function(): any
				return if tail_open() then RADIUS else 0
			end,
			rounded_tr = function(): any
				return if tail_open() then RADIUS else 0
			end,
			rounded_bl = RADIUS,
			rounded_br = RADIUS,
			add_field {
				id = "instructions-add",
				placeholder = locale.s("instructions.add_line"),
				label = locale.s("instructions.add_line"),
				keep = `{id}|{name}`,
				on_add = function(text: string)
					store.add_item(id, name, text)
				end,
			},
		},
	}
end

local function source_pane(id: string, name: string): Node
	local f = store.file(id, name)
	local text = ui.use_state(f.text)
	ui.effect(function()
		local now = text:get()
		if now ~= store.peek_file(id, name).text then
			store.set_text(id, name, now)
		end
	end)
	local CodeEditor = require("@ds/code_editor")
	return CodeEditor {
		value = text,
		language = "markdown",
		readonly = f.readonly ~= nil,
		line_numbers = true,
		status = false,
		h = PANE_H,
		w_full = true,
		on_save = function()
			M.save(id)
		end,
	}
end

local function note_pane(id: string, text: string): Node
	return ui.column {
		id = id,
		w_full = true,
		min_h = 150,
		px = "$space.3",
		py = BOX_PAD,
		border = 1,
		border_color = "$border.subtle",
		rounded = RADIUS,
		bg = "$surface.raised",
		ui.text { text, wrap = true, text_size = "$font.size.md", color = "$text.secondary" },
	}
end

local function pane_kind(id: string, name: string): string
	local f = store.file(id, name)
	local c = store.of(id)
	if f.mode == "drafting" or f.mode == "review" or store.dirty(f) then
		return f.mode
	elseif not c or not c.known then
		return "reading"
	elseif f.unread then
		return "unread"
	elseif f.readonly and f.text == "" then
		return "locked"
	end
	return f.mode
end

local function pane(id: string, name: string, focus_add: boolean, on_first: () -> ()): Node
	local f = store.file(id, name)
	local kind = pane_kind(id, name)
	if kind == "drafting" then
		return drafting_pane(id, name)
	elseif kind == "review" then
		return review_pane(id, name, focus_add)
	elseif kind == "reading" then
		return note_pane("instructions-reading", locale.s("instructions.reading"))
	elseif kind == "unread" then
		return note_pane("instructions-unread", locale.s("instructions.unread", { name = name, why = f.unread or "" }))
	elseif kind == "locked" then
		return note_pane("instructions-locked", locale.s(if f.readonly == "symlink" then "instructions.locked.symlink" else "instructions.locked.other", { name = name }))
	elseif kind == "empty" then
		return empty_pane(id, name, on_first)
	elseif f.view == "source" or f.readonly then
		return source_pane(id, name)
	end
	return lines_pane(id, name)
end

local function tab(chat: () -> string, name: string): Node
	local function on(): boolean
		return store.first_tab(chat()) == name
	end
	return ui.button {
		id = `instructions-tab-{name}`,
		role = "tab",
		label = name,
		selected = on,
		relative = true,
		h = 34,
		px = BOX_PAD,
		gap = "$space.2",
		items = "center",
		bg = "#00000000",
		cursor = "pointer",
		focus = control.ring,
		color = function(): string
			return if on() then "$text.primary" else "$text.secondary"
		end,
		on_click = function()
			store.set_tab(chat(), name)
		end,
		FileIcon { name = name, size = 15 },
		ui.text { name, font = "$font.mono", text_size = "$font.size.md" },
		ui.show(function(): boolean
			local c = store.of(chat())
			local f = store.file(chat(), name)
			return c ~= nil and c.known and not f.exists and not f.unread
		end, ui.text { locale.t("instructions.badge.not_created"), text_size = "$font.size.xs", color = "$text.tertiary" }),
		ui.show(function(): boolean
			return store.dirty(store.file(chat(), name))
		end, ui.div { class = "instructions-dirty", w = 6, h = 6, rounded = "$radius.full", bg = "$warning", role = "img", label = locale.t("instructions.status.unsaved") }),
		ui.presence(function(): string?
			return if on() then "on" else nil
		end, function(): Node
			return ui.div {
				absolute = true,
				left = 8,
				right = 8,
				bottom = -1,
				h = 2,
				rounded = ui.raw(2, "the mockup's tab underline"),
				bg = "$accent",
				layout_id = "instructions-underline",
				layout_duration = motion.ms(TAB_MS),
				layout_ease = "out(3)",
			}
		end),
	}
end

local function saved_body(id: string): Message | string
	local c = store.chat(id)
	if c and c.work_path then
		return locale.t("instructions.toast.worktree")
	elseif c and c.harness == "claude-code" then
		return locale.t("instructions.toast.compact")
	end
	return locale.t("instructions.toast.new_sessions")
end

function M.save(id: string)
	let_go()
	store.save(id, function(keep_open: boolean)
		store.dismiss(id)
		if not keep_open and store.open:peek() == id and not store.any_dirty(id) then
			store.open:set(nil)
		end
		toast.show { title = locale.t("instructions.toast.title"), body = saved_body(id), tone = "success" }
	end)
end

function M.open(id: string, opts: { draft: boolean? }?)
	store.load(id)
	if opts and opts.draft then
		local name = store.harness_file(id)
		store.set_tab(id, name)
		if store.file(id, name).mode == "empty" then
			store.start_draft(id, name)
		end
	end
	store.open:set(id)
end

M.Dialog = ui.component(function(): Node
	local open = ui.use_state(false)
	local shown = ui.use_state(store.open:peek() or "")
	local focus_add = false
	ui.effect(function()
		local id = store.open:get()
		if id and shown:peek() ~= id then
			shown:set(id)
		end
		if open:peek() ~= (id ~= nil) then
			open:set(id ~= nil)
		end
	end)
	ui.effect(function()
		if open:get() then
			return
		end
		local id = shown:peek()
		if store.open:peek() ~= nil then
			store.open:set(nil)
		end
		if id ~= "" then
			store.stop_drafts(id)
		end
	end)
	local function id_now(): string
		return shown:get()
	end
	return Dialog.stage {
		open = open,
		label = function(): string
			return locale.s("instructions.title", { project = store.project_name(id_now()) })
		end,
		dismissable = true,
		w = "$zeron.dialog.lg",
		panel = function(phase: State<number>): Node
			return ui.column(Dialog.panel {
				id = "instructions-dialog",
				w_full = true,
				px = INSET,
				py = "$space.4",
				opacity = function(): number
					return phase:get()
				end,
				scale = function(): number
					return 0.97 + 0.03 * phase:get()
				end,
				on_key = function(e: any): boolean
					if e.key == "s" and e.cmd and not (e.shift or e.alt or e.ctrl) then
						M.save(id_now())
						return true
					end
					return false
				end,
				ui.row {
					w_full = true,
					min_h = 28,
					items = "center",
					gap = "$space.2",
					ui.text {
						function(): string
							return locale.s("instructions.title", { project = store.project_name(id_now()) })
						end,
						heading = 2,
						grow = 1,
						min_w = 0,
						truncate = true,
						text_size = "$font.size.lg",
						weight = "$font.weight.semibold",
						color = "$text.primary",
					},
					ui.presence(function(): string?
						local id = id_now()
						local name = store.first_tab(id)
						local f = store.file(id, name)
						return if pane_kind(id, name) == "file" and not f.readonly then name else nil
					end, function(name: string): Node
						return Segmented {
							id = "instructions-view",
							label = locale.t("instructions.view"),
							value = ui.computed(function(): string
								return store.file(id_now(), name).view
							end),
							on_pick = function(v: any)
								store.set_view(id_now(), name, v)
							end,
							options = {
								{ value = "lines", label = locale.t("instructions.lines") },
								{ value = "source", label = locale.t("instructions.source") },
							},
						}
					end),
					IconButton {
						id = "instructions-close",
						icon = "close",
						label = locale.t("common.close"),
						size = "sm",
						tone = "quiet",
						tooltip = false,
						on_click = function()
							open:set(false)
						end,
					},
				},
				ui.text { locale.t("instructions.sub"), mt = ui.raw(2, "the mockup's sub line"), mb = "$space.3", text_size = "$font.size.sm", color = "$text.secondary", wrap = true },
				ui.row {
					id = "instructions-tabs",
					role = "tablist",
					w_full = true,
					gap = "$space.1",
					mb = "$space.3",
					border_sides = { 0, 0, 1, 0 },
					border_color = "$border.subtle",
					tab(id_now, "AGENTS.md"),
					tab(id_now, "CLAUDE.md"),
				},
				ui.scroll {
					w_full = true,
					h = PANE_H,
					fade = { 8, 8 },
					fade_overflow = true,
					ui.presence(function(): string
						local id = id_now()
						local name = store.first_tab(id)
						local f = store.file(id, name)
						local kind = pane_kind(id, name)
						return `{id}|{name}|{kind}|{if kind == "file" then f.view else ""}|{f.epoch or 0}`
					end, function(key: string): Node
						local id, name = string.match(key, "^([^|]*)|([^|]+)")
						id = id or ""
						name = name or "AGENTS.md"
						local node = pane(id, name, focus_add, function()
							focus_add = true
						end)
						focus_add = false
						return ui.column { w_full = true, p = ui.raw(3, "a focus ring's reach inside the scroll"), node }
					end, {
						w_full = true,
						enter = motion.transition({ opacity = { 0, 1 }, duration = PANE_MS, ease = "out(2)" }),
						exit = motion.transition({ opacity = 0, duration = PANE_MS, ease = "out(2)" }),
					}),
				},
				ui.presence(function(): string?
					local id = id_now()
					local name = store.conflicted(id)
					if not name then
						return nil
					end
					local f = store.file(id, name)
					local d = f.conflict
					local kind = if d and d.deleted then "deleted" elseif store.blocked(d) then (if d and d.file and d.file.readonly == "symlink" then "link" else "locked") else "changed"
					return `{name}|{kind}`
				end, function(key: string): Node
					local matched_name, matched_kind = string.match(key, "^([^|]+)|(.+)$")
					local name: string = matched_name or ""
					local kind: string = matched_kind or "changed"
					local function act(run: (id: string, name: string) -> ())
						return function()
							local id = id_now()
							if store.conflicted(id) == name then
								run(id, name)
							end
						end
					end
					local blocked = kind == "link" or kind == "locked"
					local actions: { any } = if blocked
						then {
							{ label = locale.t("instructions.conflict.discard") :: any, primary = true, on_click = act(store.take_disk) },
						}
						else {
							{ label = locale.t("instructions.conflict.keep_mine") :: any, on_click = act(store.keep_mine) },
							{ label = locale.t("common.reload") :: any, primary = true, on_click = act(store.take_disk) },
						}
					return ui.column {
						id = "instructions-conflict",
						w_full = true,
						mt = "$space.2",
						banner.Callout {
							tone = "warning",
							title = locale.s(`instructions.conflict.{kind}`, { name = name }),
							body = locale.s(`instructions.conflict.{kind}_body`),
							actions = actions,
						},
					}
				end),
				ui.show(function(): boolean
					local id = id_now()
					local c = store.of(id)
					return (c ~= nil and c.error ~= nil) or store.file(id, store.first_tab(id)).error ~= nil
				end, function(): Node
					return ui.text {
						id = "instructions-error",
						function(): string
							local id = id_now()
							local c = store.of(id)
							return (if c then c.error else nil) or store.file(id, store.first_tab(id)).error or ""
						end,
						mt = "$space.2",
						wrap = true,
						text_size = "$font.size.sm",
						color = "$danger",
					}
				end),
				ui.row {
					w_full = true,
					mt = "$space.3",
					min_h = 30,
					items = "center",
					justify = "between",
					ui.rich {
						id = "instructions-status",
						min_w = 0,
						text_size = "$font.size.sm",
						color = "$text.secondary",
						ui.span {
							function(): string
								return store.first_tab(id_now())
							end,
							font = "$font.mono",
						},
						ui.span {
							function(): string
								local id = id_now()
								return " " .. status(id, store.first_tab(id))
							end,
						},
					},
					Button {
						id = "instructions-save",
						size = "sm",
						busy = function(): boolean
							local c = store.of(id_now())
							return c ~= nil and c.saving == true
						end,
						disabled = function(): boolean
							local id = id_now()
							return not store.any_dirty(id) or store.conflicted(id) ~= nil
						end,
						on_click = function()
							M.save(id_now())
						end,
						locale.t("instructions.save"),
					},
				},
			})
		end,
	}
end)

return M
