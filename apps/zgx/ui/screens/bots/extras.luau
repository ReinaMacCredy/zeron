local ds = require("@ds")
local locale = require("@ds/locale")
local store = require("@app/screens/bots/store")
local sessions = require("@account/sessions")

local M = {}

M.DAYS = { "mon", "tue", "wed", "thu", "fri", "sat", "sun" }

export type Schedule = { id: string, kind: string?, prompt: string, time: string?, days: { string }?, everyMinutes: number?, nextAt: number?, enabled: boolean }

function M.when(s: Schedule): string
	if s.everyMinutes then
		return locale.s("bots.schedule.every_minutes", { n = s.everyMinutes })
	end
	local days = s.days or {}
	if #days == 0 or #days == 7 then
		return locale.s("bots.schedule.every_day", { time = s.time or "" })
	end
	local words: { string } = {}
	for _, d in M.DAYS do
		if table.find(days, d) then
			table.insert(words, locale.s(`bots.days.{d}`))
		end
	end
	return locale.s("bots.schedule.on_days", { days = table.concat(words, ", "), time = s.time or "" })
end

local function first_line(s: string): string
	return string.match(s, "^%s*([^\n]*)") or ""
end

local function card(props: { [any]: any }): { [any]: any }
	props.grow = 1
	props.basis = 0
	props.min_w = 0
	props.px = ui.raw(12, "the mockup's extra card")
	props.py = ui.raw(12, "the mockup's extra card")
	props.gap = "$space.2"
	props.rounded = "$zeron.corner.12"
	props.border = 1
	props.border_color = "$border.subtle"
	return props
end

local function lines(top: any, bottom: any, id: string?, wraps: boolean?): Node
	return ui.column {
		grow = 1,
		min_w = 0,
		gap = ui.raw(2, "the mockup's extra card"),
		ui.text { top, id = id, literal = true, truncate = true, text_size = "$font.size.md", color = "$text.primary" },
		ui.text { bottom, id = if wraps and id then `{id}-line` else nil, literal = true, truncate = not wraps, wrap = wraps, text_size = "$font.size.sm", color = "$text.secondary" },
	}
end

local Schedules = ui.component(function(props: { bot: () -> store.Bot }): Node
	local id = props.bot().id
	local list = ui.use_state({} :: { Schedule })
	local adding = ui.use_state(false)
	local prompt = ui.use_state("")
	local time = ui.use_state("9:00")
	local days = ui.use_state({} :: { string })
	local making = ui.use_state(false)
	local said = ui.use_state(nil :: string?)
	local away = ui.use_state(nil :: string?)
	local function load()
		local p = store.host.schedule { botId = id, action = "list" }
		if p then
			p:after(function(reply: any)
				ui.batch(function()
					away:set(nil)
					list:set(if type(reply) == "table" then reply.schedules or {} else {})
				end)
			end, function(err: any)
				ui.batch(function()
					away:set(sessions.work_words(err))
					list:set({})
				end)
			end)
		end
	end
	local function act(args: { [string]: any }, back: (() -> ())?)
		args.botId = id
		local p = store.host.schedule(args)
		if p then
			p:after(load, function(err: any)
				ds.toast.show { title = locale.s("bots.schedule.failed"), body = sessions.work_words(err), tone = "danger" }
				if back then
					back()
				end
				load()
			end)
		end
	end
	ui.effect(function()
		local b = props.bot()
		local _ = b.schedules
		local _home = b.home
		load()
	end)
	local function Row(s: Schedule): Node
		local on = ui.use_state(s.enabled)
		return ui.row {
			id = `bot-schedule-{s.id}`,
			w_full = true,
			gap = "$space.2",
			items = "center",
			lines(first_line(s.prompt), M.when(s)),
			ds.Switch {
				value = on,
				label = ui.t("bots.schedule.on"),
				on_change = function(v: boolean)
					act({ action = if v then "resume" else "pause", id = s.id }, function()
						on:set(not v)
					end)
				end,
			},
			ds.IconButton {
				id = `bot-schedule-delete-{s.id}`,
				icon = "trash-bin-minimalistic",
				label = ui.t("bots.schedule.delete"),
				size = "sm",
				tone = "quiet",
				on_click = function()
					act { action = "delete", id = s.id }
				end,
			},
		}
	end
	local day_row: { [any]: any } = { gap = "$space.1", flex_wrap = true }
	for _, d in M.DAYS do
		local function on(): boolean
			return table.find(days:get(), d) ~= nil
		end
		table.insert(day_row, ui.button {
			id = `bot-schedule-day-{d}`,
			role = "checkbox",
			checked = on,
			label = ui.t(`bots.days.{d}`),
			h = 26,
			px = "$space.2",
			items = "center",
			rounded = "$radius.md",
			cursor = "pointer",
			text_size = "$font.size.sm",
			bg = function(): string
				return if on() then "$zeron.selected.flat.bg" else "$zeron.secondary.bg"
			end,
			color = function(): string
				return if on() then "$text.primary" else "$text.secondary"
			end,
			on_click = function()
				local now = table.clone(days:peek())
				local at = table.find(now, d)
				if at then
					table.remove(now, at)
				else
					table.insert(now, d)
				end
				days:set(now)
			end,
			ui.text { ui.t(`bots.days.{d}`) },
		})
	end
	local function add()
		local t = string.match(time:peek(), "^%s*(%d%d?:%d%d)%s*$")
		local words = string.match(prompt:peek(), "^%s*(.-)%s*$") or ""
		if not t or words == "" then
			said:set(locale.s(if words == "" then "bots.schedule.need_prompt" else "bots.schedule.need_time"))
			return
		end
		if #t == 4 then
			t = "0" .. t
		end
		local p = store.host.schedule { botId = id, action = "create", prompt = words, time = t, days = days:peek() }
		if not p then
			return
		end
		ui.batch(function()
			said:set(nil)
			making:set(true)
		end)
		p:after(function()
			ui.batch(function()
				making:set(false)
				adding:set(false)
				prompt:set("")
				days:set({})
			end)
			load()
		end, function(err: any)
			ui.batch(function()
				making:set(false)
				said:set(locale.s("bots.schedule.add_failed", { reason = sessions.work_words(err) }))
			end)
		end)
	end
	return ui.column(card {
		id = "bot-schedules",
		ui.row {
			w_full = true,
			gap = "$space.2",
			items = "center",
			color = "$text.secondary",
			ds.Icon { name = "clock-circle", size = 15 },
			ui.text { ui.t("bots.schedules"), grow = 1, text_size = "$font.size.md", color = "$text.primary" },
			ui.show(function(): boolean
				return away:get() == nil
			end, ds.IconButton { id = "bot-schedule-add", icon = "plus", label = ui.t("bots.schedule.add"), size = "sm", tone = "quiet", on_click = ui.toggle(adding) }),
		},
		ui.show(function(): boolean
			return away:get() == nil and store.kept_on(props.bot()) ~= nil
		end, ui.text {
			function(): string
				local d = store.kept_on(props.bot())
				return locale.s("bots.schedule.runs_on", { device = if d then d.name else "" })
			end,
			id = "bot-schedules-where",
			literal = true,
			wrap = true,
			text_size = "$font.size.sm",
			color = "$text.secondary",
		}),
		ui.each(list, function(s: Schedule): Node
			return Row(s)
		end, {
			key = function(s: Schedule): string
				return `{s.id}:{tostring(s.enabled)}:{s.prompt}:{M.when(s)}`
			end,
		}),
		ui.show(function(): boolean
			return #list:get() == 0
		end, ui.text {
			function(): string
				return away:get() or locale.s("bots.schedule.none")
			end,
			id = "bot-schedules-none",
			literal = true,
			wrap = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
		}),
		ds.Dialog {
			open = adding,
			title = ui.t("bots.schedule.add") :: any,
			size = "sm",
			hold = function(): boolean
				return making:get()
			end,
			confirm = {
				label = ui.t("bots.schedule.save") :: any,
				on_click = add,
				keep_open = true,
				busy = function(): boolean
					return making:get()
				end,
			},
			ui.column {
				w_full = true,
				gap = "$space.3",
				ds.TextArea { value = prompt, label = ui.t("bots.schedule.prompt"), rows = 3, max_rows = 6, w_full = true },
				ds.TextField { value = time, label = ui.t("bots.schedule.time"), placeholder = "09:00", w_full = true },
				ui.column {
					w_full = true,
					gap = "$space.1",
					ui.text { ui.t("bots.schedule.days"), text_size = "$font.size.sm", weight = "$font.weight.medium", color = "$text.secondary" },
					ui.row(day_row),
					ui.text { ui.t("bots.schedule.days_hint"), text_size = "$font.size.xs", color = "$text.tertiary" },
				},
				ui.show(function(): boolean
					return said:get() ~= nil
				end, ui.text {
					function(): string
						return said:get() or ""
					end,
					literal = true,
					wrap = true,
					id = "bot-schedule-said",
					role = "alert",
					text_size = "$font.size.xs",
					color = "$danger",
				}),
			},
		},
	})
end)

local Memory = ui.component(function(props: { bot: () -> store.Bot }): Node
	local id = props.bot().id
	local notes = ui.use_state({} :: { string })
	local open = ui.use_state(false)
	local shown = ui.use_state("MEMORY.md")
	local text = ui.use_state("")
	local ready = ui.use_state(false)
	local saving = ui.use_state(false)
	local said = ui.use_state(nil :: string?)
	local away = ui.use_state(nil :: string?)
	local function load()
		local p = store.host.memory { botId = id, action = "list" }
		if p then
			p:after(function(reply: any)
				ui.batch(function()
					away:set(nil)
					notes:set(if type(reply) == "table" then reply.notes or {} else {})
				end)
			end, function(err: any)
				ui.batch(function()
					away:set(sessions.work_words(err))
					notes:set({})
				end)
			end)
		end
	end
	local asked = 0
	local function read(path: string)
		asked += 1
		local mine = asked
		ui.batch(function()
			shown:set(path)
			text:set("")
			ready:set(false)
			said:set(nil)
		end)
		local p = store.host.memory { botId = id, action = "read", path = path }
		if p then
			p:after(function(reply: any)
				if asked == mine and type(reply) == "table" then
					ui.batch(function()
						text:set(reply.content or "")
						ready:set(true)
					end)
				end
			end, function(err: any)
				if asked == mine then
					said:set(locale.s("bots.memory_read_failed", { reason = sessions.work_words(err) }))
				end
			end)
		end
	end
	local function save()
		local p = store.host.memory { botId = id, action = "write", path = shown:peek(), content = text:peek() }
		if p then
			ui.batch(function()
				saving:set(true)
				said:set(nil)
			end)
			p:after(function()
				ui.batch(function()
					saving:set(false)
					open:set(false)
				end)
				load()
			end, function(err: any)
				ui.batch(function()
					saving:set(false)
					said:set(locale.s("bots.editor.save_failed", { reason = sessions.work_words(err) }))
				end)
			end)
		end
	end
	ui.effect(function()
		local b = props.bot()
		local _ = b.memory
		local _home = b.home
		load()
	end)
	return ui.column(card {
		ui.button {
			id = "bot-memory",
			label = ui.t("bots.memory"),
			w_full = true,
			p = 0,
			gap = "$space.2",
			items = "center",
			justify = "start",
			bg = "#00000000",
			hover = { bg = "#00000000" },
			cursor = "pointer",
			color = "$text.secondary",
			on_click = function()
				if away:peek() then
					load()
					return
				end
				read("MEMORY.md")
				open:set(true)
			end,
			ds.Icon { name = "document", size = 15 },
			ui.show(function(): boolean
				return away:get() == nil
			end, lines(ui.t("bots.memory"), function(): string
				return locale.s("bots.memory_line", { n = #notes:get() })
			end, "bot-memory-title"), lines(ui.t("bots.memory"), function(): string
				return away:get() or ""
			end, "bot-memory-title", true)),
			ui.div { shrink = 0, color = "$text.tertiary", ds.Icon { name = "chevron-right", size = 14 } },
		},
		ds.Dialog {
			open = open,
			title = function(): string
				return shown:get()
			end,
			size = "lg",
			hold = function(): boolean
				return saving:get()
			end,
			confirm = {
				label = ui.t("bots.memory_save") :: any,
				keep_open = true,
				busy = function(): boolean
					return saving:get()
				end,
				disabled = function(): boolean
					return not ready:get()
				end,
				on_click = save,
			},
			ui.column {
				w_full = true,
				gap = "$space.3",
				ui.row {
					id = "bot-memory-notes",
					w_full = true,
					gap = "$space.1",
					flex_wrap = true,
					ui.each(notes, function(path: string): Node
						return ui.button {
							id = `bot-memory-note-{path}`,
							label = path,
							h = 24,
							px = "$space.2",
							items = "center",
							rounded = "$radius.md",
							cursor = "pointer",
							text_size = "$font.size.sm",
							bg = function(): string
								return if shown:get() == path then "$zeron.secondary.bg" else "#00000000"
							end,
							hover = { bg = "$zeron.secondary.hover" },
							color = "$text.primary",
							on_click = function()
								if not saving:peek() then
									read(path)
								end
							end,
							ui.text { path, literal = true },
						}
					end),
				},
				ds.TextArea {
					value = text,
					name = ui.t("bots.memory"),
					error = function(): string?
						return said:get()
					end,
					rows = 10,
					max_rows = 18,
					mono = true,
					w_full = true,
				},
			},
		},
	})
end)

M.Where = ui.component(function(props: { bot: () -> store.Bot }): Node
	local function moving(): sessions.Device?
		return store.moving_to(props.bot())
	end
	local function kept(): sessions.Device?
		local b = props.bot()
		return if b.schedules or b.memory then store.kept_on(b) else nil
	end
	return ui.show(function(): boolean
		return moving() ~= nil or kept() ~= nil
	end, ui.row {
		id = "bot-home-where",
		w_full = true,
		mt = ui.raw(12, "the mockup's extras"),
		px = ui.raw(2, "the mockup's chats head"),
		gap = "$space.2",
		items = "center",
		color = function(): string
			return if moving() then "$info" else "$text.secondary"
		end,
		ds.Icon {
			name = (function(): string
				local d = moving() or kept()
				return sessions.device_icon(if d then d.platform else "")
			end) :: any,
			size = 14,
		},
		ui.text {
			function(): string
				local to = moving()
				if to then
					return locale.s("bots.move.moving", { device = to.name })
				end
				local d = kept()
				return locale.s("bots.move.kept_on", { device = if d then d.name else "" })
			end,
			literal = true,
			truncate = true,
			min_w = 0,
			text_size = "$font.size.sm",
			color = function(): string
				return if moving() then "$info" else "$text.secondary"
			end,
		},
	})
end)

M.Cards = ui.component(function(props: { bot: () -> store.Bot }): Node
	return ui.presence(function(): string
		local b = props.bot()
		return `{if b.schedules then "s" else ""}{if b.memory then "m" else ""}`
	end, function(key: string): Node
		if key == "" then
			return ui.div {}
		end
		return ui.row {
			id = "bot-extras",
			w_full = true,
			mt = ui.raw(12, "the mockup's extras"),
			gap = ui.raw(10, "the mockup's extras"),
			items = "start",
			if string.find(key, "s", 1, true) then Schedules { bot = props.bot } else nil,
			if string.find(key, "m", 1, true) then Memory { bot = props.bot } else nil,
		}
	end, { w_full = true })
end)

return M
