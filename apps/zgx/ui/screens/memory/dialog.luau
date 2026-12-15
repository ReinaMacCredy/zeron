--!strict
local Dialog = require("@ds/dialog")
local Button = require("@ds/button")
local IconButton = require("@ds/icon_button").IconButton
local TextArea = require("@ds/text_area")
local SearchField = require("@ds/search_field")
local banner = require("@ds/banner")
local control = require("@ds/control")
local motion = require("@ds/motion")
local locale = require("@ds/locale")
local store = require("@app/screens/memory/store")

local M = {}

local BODY_H = 320
local LIST_W = 214
local ROW_H = 28
local SWAP_MS = 140
local COLLAPSE_MS = 160
local FADE_MS = 140
local SEARCH_MS = 150
local WIDTH = ui.raw(664, "the mockup's Memory dialog width")
local INSET = ui.raw(18, "the mockup's dialog inset")
local RADIUS = ui.raw(10, "the mockup's note box corner")
local BOX_PAD = ui.raw(10, "the mockup's note box padding")

local collapsers: { [string]: (done: () -> ()) -> () } = {}

local function saved_line(n: store.Note): string
	if not n.modified then
		return locale.s("memory.shared")
	end
	return locale.s("memory.saved", { when = locale.ago(os.time() - n.modified) })
end

local function list_row(id: () -> string, n: store.Note): Node
	local room = ui.use_state(1)
	local fade = ui.use_state(1)
	local key = `{id()}|{n.name}`
	local function collapse(done: () -> ())
		local a: any = anime
		if not motion.reduced_now() then
			a.animate(room, { value = 0, duration = COLLAPSE_MS, ease = "out(3)" })
		end
		a.animate(fade, motion.params({ value = 0, duration = FADE_MS, ease = "out(2)" }))
		ui.after(if motion.reduced_now() then motion.FADE else math.max(COLLAPSE_MS, FADE_MS), function()
			if collapsers[key] then
				collapsers[key] = nil
			end
			done()
		end)
	end
	collapsers[key] = collapse
	ui.on_cleanup(function()
		if collapsers[key] == collapse then
			collapsers[key] = nil
		end
	end)
	local function on(): boolean
		local c = store.of(id())
		return c ~= nil and c.sel == n.name
	end
	return ui.row {
		id = `memory-note-{n.name}`,
		role = "button",
		label = n.title,
		selected = on,
		focusable = true,
		cursor = "pointer",
		w_full = true,
		shrink = 0,
		h = function(): number
			return ROW_H * room:get()
		end,
		opacity = function(): number
			return fade:get()
		end,
		overflow = "hidden",
		px = "$space.2",
		items = "center",
		rounded = "$radius.md",
		bg = function(): string
			return if on() then "$zeron.secondary.bg" else "#00000000"
		end,
		hover = { bg = "$hover" },
		focus = control.ring,
		on_click = function()
			store.select(id(), n.name)
		end,
		on_key = function(e: any): boolean?
			if (e.key == "Enter" or e.key == " ") and not (e.cmd or e.ctrl or e.alt) then
				store.select(id(), n.name)
				return true
			end
			return nil
		end,
		ui.text { n.title, literal = true, truncate = true, wrap = false, grow = 1, min_w = 0, text_size = "$font.size.md", color = "$text.primary" },
	}
end

local EditField = ui.component(function(props: { id: string }): Node
	local c = store.of(props.id)
	local text = ui.use_state(if c and c.edit then c.edit.text else "")
	ui.effect(function()
		store.set_text(props.id, text:get())
	end)
	return TextArea {
		value = text,
		name = locale.t("memory.note"),
		rows = 8,
		max_rows = 8,
		w_full = true,
		autofocus = true,
		on_submit = function()
			store.save(props.id)
		end,
	}
end)

local function body_box(n: () -> store.Note, why: (() -> string?)?, retry: (() -> ())?): Node
	local function failed(): string?
		return if why and not n().body then why() else nil
	end
	return ui.scroll {
		id = "memory-body",
		w_full = true,
		grow = 1,
		min_h = 0,
		border = 1,
		border_color = "$border.subtle",
		rounded = RADIUS,
		bg = "$surface.raised",
		ui.text {
			function(): string
				local now = n()
				return now.body or failed() or locale.s(if now.hash then "memory.reading" else "memory.unreadable")
			end,
			literal = true,
			selectable = true,
			wrap = true,
			w_full = true,
			px = "$space.3",
			py = BOX_PAD,
			text_size = "$font.size.md",
			color = function(): string
				return if n().body then "$text.primary" elseif failed() then "$danger" else "$text.secondary"
			end,
		},
		if retry
			then ui.show(function(): boolean
				return failed() ~= nil
			end, function(): Node
				return ui.row {
					px = "$space.3",
					pb = BOX_PAD,
					Button {
						id = "memory-retry",
						size = "sm",
						tone = "secondary",
						on_click = retry,
						locale.t("common.try_again"),
					},
				}
			end)
			else nil,
	}
end

local function detail(id: string, n: store.Note): Node
	local function chat(): store.Chat?
		return store.of(id)
	end
	local function editing(): boolean
		local c = chat()
		return c ~= nil and c.edit ~= nil and c.edit.name == n.name
	end
	local function confirming(): boolean
		local c = chat()
		return c ~= nil and c.confirm == n.name and not editing()
	end
	local function note(): store.Note
		local c = chat()
		for _, m in (if c then c.notes else {}) do
			if m.name == n.name then
				return m
			end
		end
		return n
	end
	ui.effect(function()
		local now = note()
		if not now.body and now.hash then
			store.fetch(id, now.name)
		end
	end)
	return ui.column {
		id = "memory-detail",
		w_full = true,
		h_full = true,
		min_w = 0,
		ui.text {
			function(): string
				return note().title
			end,
			id = "memory-title",
			literal = true,
			wrap = true,
			weight = "$font.weight.semibold",
			text_size = "$font.size.md",
			color = "$text.primary",
		},
		ui.text {
			function(): string
				return note().path
			end,
			id = "memory-path",
			literal = true,
			truncate = true,
			wrap = false,
			mt = ui.raw(3, "the mockup's path gap"),
			font = "$font.mono",
			text_size = "$font.size.xs",
			color = "$text.secondary",
		},
		ui.text {
			function(): string
				return saved_line(note())
			end,
			id = "memory-saved",
			wrap = true,
			mt = ui.raw(3, "the mockup's meta gap"),
			text_size = "$font.size.sm",
			color = "$text.secondary",
		},
		ui.row {
			id = "memory-actions",
			w_full = true,
			min_h = 28,
			mt = BOX_PAD,
			mb = "$space.2",
			gap = ui.raw(6, "the mockup's button gap"),
			items = "center",
			ui.show(function(): boolean
				local c = chat()
				return c ~= nil and c.own == true and not editing() and not confirming() and not store.pending(id, n.name)
			end, function(): Node
				return ui.row {
					gap = ui.raw(6, "the mockup's button gap"),
					Button {
						id = "memory-edit",
						size = "sm",
						tone = "secondary",
						disabled = function(): boolean
							return note().body == nil or store.pending(id, n.name)
						end,
						on_click = function()
							store.start_edit(id)
						end,
						locale.t("common.edit"),
					},
					Button {
						id = "memory-delete",
						size = "sm",
						tone = "secondary",
						disabled = function(): boolean
							return note().body == nil or note().hash == nil or store.pending(id, n.name)
						end,
						on_click = function()
							store.ask_delete(id)
						end,
						locale.t("common.delete"),
					},
				}
			end),
			ui.show(function(): boolean
				return store.pending(id, n.name) and not confirming()
			end, function(): Node
				return ui.text {
					locale.t("memory.deleting"),
					id = "memory-deleting",
					text_size = "$font.size.sm",
					color = "$text.secondary",
				}
			end),
			ui.show(confirming, function(): Node
				return ui.row {
					id = "memory-confirm",
					w_full = true,
					gap = ui.raw(6, "the mockup's button gap"),
					items = "center",
					ui.text { locale.t("memory.confirm"), grow = 1, min_w = 0, wrap = true, text_size = "$font.size.sm", color = "$text.secondary" },
					ui.show(function(): boolean
						local c = chat()
						return c ~= nil and not store.pending(id, n.name)
					end, function(): Node
						return Button {
							id = "memory-confirm-cancel",
							size = "sm",
							tone = "secondary",
							on_click = function()
								store.cancel(id)
							end,
							locale.t("common.cancel"),
						}
					end),
					Button {
						id = "memory-confirm-delete",
						size = "sm",
						tone = "danger",
						busy = function(): boolean
							local c = chat()
							return c ~= nil and store.pending(id, n.name)
						end,
						on_click = function()
							store.delete(id, function(name: string, finish: () -> ())
								local go = collapsers[`{id}|{name}`]
								if go then
									go(finish)
								else
									finish()
								end
							end)
						end,
						locale.t("common.delete"),
					},
				}
			end),
		},
		ui.show(function(): boolean
			return not editing()
		end, function(): Node
			return body_box(note, function(): string?
				return store.unread(id, n.name)
			end, function()
				store.retry(id, n.name)
			end)
		end),
		ui.show(function(): boolean
			local c = chat()
			return editing() and c ~= nil and not c.own
		end, function(): Node
			return body_box(function(): store.Note
				local c = chat()
				local copy = table.clone(note())
				copy.body = if c and c.edit then c.edit.text else copy.body
				return copy
			end)
		end),
		ui.show(function(): boolean
			local c = chat()
			return editing() and c ~= nil and c.own == true
		end, function(): Node
			return EditField { id = id }
		end),
		ui.show(editing, function(): Node
			return ui.column {
				w_full = true,
				gap = "$space.2",
				mt = "$space.2",
				ui.row {
					w_full = true,
					justify = "end",
					items = "center",
					gap = ui.raw(6, "the mockup's button gap"),
					ui.show(function(): boolean
						local c = chat()
						return c ~= nil and c.blocked == true
					end, function(): Node
						return ui.text {
							locale.t("memory.held"),
							id = "memory-held",
							grow = 1,
							min_w = 0,
							wrap = true,
							text_size = "$font.size.sm",
							color = "$text.secondary",
						}
					end),
					Button {
						id = "memory-cancel",
						size = "sm",
						tone = "secondary",
						on_click = function()
							store.cancel(id)
						end,
						locale.t("common.cancel"),
					},
					ui.show(function(): boolean
						local c = chat()
						return c ~= nil and c.own == true
					end, function(): Node
						return Button {
							id = "memory-save",
							size = "sm",
							busy = function(): boolean
								local c = chat()
								return c ~= nil and c.saving == true
							end,
							disabled = function(): boolean
								local c = chat()
								return c ~= nil and c.conflict ~= nil
							end,
							on_click = function()
								store.save(id)
							end,
							locale.t("common.save"),
						}
					end),
				},
			}
		end),
	}
end

local function empty(): Node
	return ui.column {
		id = "memory-empty",
		w_full = true,
		h = BODY_H,
		items = "center",
		justify = "center",
		gap = "$space.1",
		ui.text { locale.t("memory.empty.title"), text_size = "$font.size.sm", color = "$text.secondary" },
		ui.text { locale.t("memory.empty.body"), id = "memory-empty-body", wrap = true, align = "center", text_size = "$font.size.sm", color = "$text.secondary" },
	}
end

local function columns(id_now: () -> string, query: State<string>): Node
	local notes = ui.computed(function(): { store.Note }
		return store.matches(id_now(), query:get())
	end)
	ui.effect(function()
		local shown = notes:get()
		local id = id_now()
		local c = store.of(id)
		if query:get() == "" or #shown == 0 or not c or c.edit or c.confirm then
			return
		end
		for _, n in shown do
			if n.name == c.sel then
				return
			end
		end
		store.select(id, shown[1].name)
	end)
	return ui.row {
		id = "memory-columns",
		w_full = true,
		h = BODY_H,
		gap = ui.raw(14, "the mockup's column gap"),
		ui.column {
			id = "memory-side",
			w = LIST_W,
			shrink = 0,
			h_full = true,
			pr = BOX_PAD,
			gap = "$space.2",
			border_sides = { 0, 1, 0, 0 },
			border_color = "$zeron.divider.subtle",
			SearchField {
				value = query,
				placeholder = locale.t("memory.search"),
				name = locale.t("memory.search"),
				size = "sm",
				w_full = true,
				results = function(): number
					return #notes:get()
				end,
			},
			ui.scroll {
				id = "memory-list",
				w_full = true,
				grow = 1,
				min_h = 0,
				ui.column {
					w_full = true,
					ui.text { locale.t("memory.caption"), px = "$space.2", pb = ui.raw(6, "the mockup's caption gap"), text_size = "$font.size.sm", color = "$text.secondary" },
					ui.each(notes, function(n: store.Note): Node
						return list_row(id_now, n)
					end, {
						key = function(n: store.Note): string
							return `{n.name}|{n.hash or ""}|{n.title}`
						end,
						w_full = true,
					}),
					ui.show(function(): boolean
						return #notes:get() == 0
					end, function(): Node
						return ui.text {
							function(): string
								return locale.s("memory.no_match", { query = query:get() })
							end,
							id = "memory-no-match",
							literal = true,
							wrap = true,
							px = "$space.2",
							pt = "$space.2",
							text_size = "$font.size.sm",
							color = "$text.secondary",
						}
					end),
				},
			},
		},
		ui.column {
			grow = 1,
			min_w = 0,
			h_full = true,
			ui.presence(function(): string?
				local id = id_now()
				local c = store.of(id)
				local n = store.selected(id)
				return if c and n then `{id}|{n.name}` else nil
			end, function(key: string): Node
				local id, name = string.match(key, "^([^|]*)|(.+)$")
				local c = store.of(id or "")
				local found: store.Note? = nil
				for _, m in (if c then c.notes else {}) do
					if m.name == name then
						found = m
					end
				end
				if not found then
					return ui.column {}
				end
				return detail(id or "", found)
			end, {
				w_full = true,
				h_full = true,
				enter = motion.transition({ opacity = { 0, 1 }, duration = SWAP_MS, ease = "out(2)" }),
				exit = motion.transition({ opacity = 0, duration = SWAP_MS, ease = "out(2)" }),
			}),
		},
	}
end

function M.open(id: string)
	store.open_for(id)
end

M.Dialog = ui.component(function(): Node
	local open = ui.use_state(false)
	local shown = ui.use_state(store.open:peek() or "")
	local query = ui.use_state("")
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
		if query:peek() ~= "" then
			query:set("")
		end
		if store.open:peek() ~= nil then
			store.open:set(nil)
		end
		if id ~= "" then
			store.close(id)
		end
	end)
	local function id_now(): string
		return shown:get()
	end
	local settled = ui.debounced(query, SEARCH_MS)
	local searched = ""
	ui.effect(function()
		local id = id_now()
		local q = settled:get()
		local key = `{id}\n{q}\n{store.signature(id)}`
		if key ~= searched then
			searched = key
			store.search(id, q)
		end
	end)
	return Dialog.stage {
		open = open,
		label = function(): string
			return locale.s("memory.title")
		end,
		dismissable = true,
		w = WIDTH,
		panel = function(phase: State<number>): Node
			return ui.column(Dialog.panel {
				id = "memory-dialog",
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
						store.save(id_now())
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
						locale.t("memory.title"),
						heading = 2,
						grow = 1,
						min_w = 0,
						text_size = "$font.size.lg",
						weight = "$font.weight.semibold",
						color = "$text.primary",
					},
					IconButton {
						id = "memory-close",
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
				ui.text { locale.t("memory.sub"), id = "memory-sub", mt = ui.raw(2, "the mockup's sub line"), mb = "$space.3", text_size = "$font.size.sm", color = "$text.secondary", wrap = true },
				ui.show(function(): boolean
					local c = store.of(id_now())
					return c ~= nil and c.known and c.folder ~= nil and not c.own
				end, function(): Node
					return ui.text {
						function(): string
							local c = store.of(id_now())
							return locale.s("memory.readonly", { folder = if c then c.folder or "" else "" })
						end,
						id = "memory-readonly",
						mb = "$space.3",
						wrap = true,
						text_size = "$font.size.sm",
						color = "$warning",
					}
				end),
				ui.show(function(): boolean
					local c = store.of(id_now())
					return c ~= nil and #c.notes == 0
				end, empty),
				ui.show(function(): boolean
					local c = store.of(id_now())
					return c ~= nil and #c.notes > 0
				end, function(): Node
					return columns(id_now, query)
				end),
				ui.presence(function(): string?
					local id = id_now()
					local c = store.of(id)
					local d = c and c.conflict
					if not d or not c or not c.edit or c.edit.name ~= d.name then
						return nil
					end
					return `{id}|{if d.deleted or not (d.note and d.note.hash) then "gone" else "changed"}`
				end, function(key: string): Node
					local id, kind = string.match(key, "^([^|]*)|(.+)$")
					local chat_id: string = id or ""
					local actions: { any } = if kind == "gone"
						then {
							{ label = locale.t("memory.conflict.discard") :: any, primary = true, on_click = function()
								store.reload(chat_id)
							end },
						}
						else {
							{ label = locale.t("memory.conflict.keep_mine") :: any, on_click = function()
								store.keep_mine(chat_id)
							end },
							{ label = locale.t("common.reload") :: any, primary = true, on_click = function()
								store.reload(chat_id)
							end },
						}
					return ui.column {
						id = "memory-conflict",
						w_full = true,
						mt = "$space.2",
						banner.Callout {
							tone = "warning",
							title = locale.s(`memory.conflict.{kind or "changed"}`),
							body = locale.s(`memory.conflict.{kind or "changed"}_body`),
							actions = actions,
						},
					}
				end),
				ui.show(function(): boolean
					local c = store.of(id_now())
					return c ~= nil and c.error ~= nil
				end, function(): Node
					return ui.text {
						id = "memory-error",
						function(): string
							local c = store.of(id_now())
							return if c then c.error or "" else ""
						end,
						mt = "$space.2",
						wrap = true,
						text_size = "$font.size.sm",
						color = "$danger",
					}
				end),
			})
		end,
	}
end)

return M
