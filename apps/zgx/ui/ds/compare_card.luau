-- Compare's card under the person's message: a column for each agent asked,
-- each answering in a chat of its own (how it stands, the start of its
-- answer, what it changed, Open and Keep). Kept, the card folds to one line
-- over the kept answer.
--
--   CompareCard.Card { compare = id, columns = fn, open_chat = fn, split = fn, on_open = … }

local Button = require("@self/button")
local Icon = require("@self/icon")
local Mark = require("@self/mark")
local Markdown = require("@self/markdown")
local locale = require("@self/locale")
local motion = require("@self/motion")
local status = require("@self/status")

local M = {}

export type State = "working" | "done" | "failed"
export type Column = {
	chat: string,
	mark: Mark.Name?,
	name: string,
	model: string?,
	state: State,
	-- Failed by a stop rather than an error.
	stopped: boolean?,
	took: number?,
	-- Done, the start of its answer; failed, why.
	summary: string?,
	files: number?,
	kept: boolean?,
	merged: { string }?,
}
export type Props = {
	compare: string,
	columns: () -> { Column },
	-- The child shown in the right pane, while it is open.
	open_chat: () -> string?,
	split: () -> boolean,
	-- A line under the columns (a merge that didn't happen, and why).
	note: (() -> string?)?,
	answer: (chat: string) -> string?,
	on_open: (chat: string) -> (),
	on_keep: (chat: string) -> (),
	on_undo: (chat: string) -> (),
	on_retry: (chat: string) -> (),
}

local COLUMN_MIN, LINE, LINES = 165, 18, 3
local PANEL_EASE = "cubicBezier(.22,1,.36,1)"
ui.theme.tokens { ["zeron.compare.open"] = "mix({border}, {accent}, 0.55)" }

local function took(seconds: number): string
	local t = math.max(0, math.floor(seconds))
	if t < 60 then
		return locale.s("time.short.seconds", { n = t })
	elseif t < 3600 then
		return locale.s("time.short.minutes", { n = t // 60 })
	end
	return locale.s("time.short.hours_minutes", { h = t // 3600, m = t // 60 % 60 })
end

local function standing(c: Column): Node
	local row: { [any]: any } = {
		items = "center",
		gap = ui.raw(5, "the mockup's status"),
		min_w = 0,
		text_size = "$font.size.xs",
		color = if c.state == "failed" then "$zeron.status.failed" else "$text.tertiary",
		status.StatusIcon { kind = c.state, size = 12 },
	}
	local words = if c.state == "working"
		then locale.s("ds.compare_card.working")
		elseif c.state == "done" then (if c.took then locale.s("ds.compare_card.done_in", { took = took(c.took) }) else locale.s("ds.compare_card.done"))
		elseif c.stopped then locale.s("ds.compare_card.stopped")
		else (if c.summary and c.summary ~= "" then locale.s("ds.compare_card.failed_why", { why = c.summary }) else locale.s("ds.compare_card.failed"))
	table.insert(row, ui.text { words, literal = true, truncate = true, min_w = 0 })
	return ui.row(row)
end

local function column(now: () -> Column, props: Props): Node
	local function shown_here(): boolean
		return props.split() and props.open_chat() == now().chat
	end
	return ui.column {
		class = "compare-column",
		id = `compare-column-{now().chat}`,
		grow = 1,
		w = COLUMN_MIN,
		min_w = COLUMN_MIN,
		gap = ui.raw(6, "the mockup's column"),
		px = ui.raw(10, "the mockup's column"),
		py = ui.raw(9, "the mockup's column"),
		rounded = ui.raw(10, "the mockup's column"),
		border = 1,
		border_color = ui.tween(ui.computed(function(): number
			return if shown_here() then 1 else 0
		end), { from = "$border", to = "$zeron.compare.open", duration = 150 }),
		text_size = "$font.size.sm",
		ui.row {
			items = "center",
			gap = ui.raw(6, "the mockup's column"),
			min_w = 0,
			Mark {
				name = function(): any
					return now().mark
				end,
				size = 18,
			},
			ui.text {
				function(): string
					return now().name
				end,
				literal = true,
				shrink = 0,
				weight = "$font.weight.semibold",
			},
			ui.text {
				function(): string
					return now().model or ""
				end,
				literal = true,
				truncate = true,
				min_w = 0,
				color = "$text.tertiary",
			},
		},
		ui.presence(function(): string
			local c = now()
			return `{c.state}:{c.took or ""}:{if c.state == "failed" then c.summary or "" else ""}`
		end, function(): Node
			return standing(now())
		end, { w_full = true }),
		ui.div {
			h = LINE * LINES,
			w_full = true,
			overflow = "hidden",
			ui.presence(function(): string
				return now().state
			end, function(state: string): Node
				if state == "working" then
					return ui.column {
						w_full = true,
						gap = ui.raw(10, "the mockup's skeleton"),
						pt = ui.raw(5, "the mockup's skeleton"),
						ui.div { w = "92%", h = 8, rounded = 4, bg = "$zeron.inset.bg" },
						ui.div { w = "70%", h = 8, rounded = 4, bg = "$zeron.inset.bg" },
						ui.div { w = "84%", h = 8, rounded = 4, bg = "$zeron.inset.bg" },
					}
				end
				return ui.text {
					function(): string
						local c = now()
						return if c.state == "done" then c.summary or "" else locale.s("ds.compare_card.no_answer")
					end,
					literal = true,
					wrap = true,
					lines = LINES,
					truncate = true,
					w_full = true,
					min_w = 0,
					line_height = LINE,
					color = if state == "done" then "$text.primary" else "$text.tertiary",
				}
			end, { w_full = true }),
		},
		ui.show(function(): boolean
			local c = now()
			return c.state == "done" and (c.files or 0) > 0
		end, ui.text {
			function(): string
				return locale.s("ds.compare_card.files", { n = now().files or 0 })
			end,
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		}),
		ui.div { grow = 1 },
		ui.show(function(): boolean
			return now().state == "failed"
		end, ui.row {
			gap = ui.raw(6, "the mockup's buttons"),
			Button {
				class = "compare-retry",
				tone = "secondary",
				size = "xs",
				label = locale.t("ds.compare_card.retry"),
				on_click = function()
					props.on_retry(now().chat)
				end,
				Icon { name = "refresh", size = 12 },
				ui.text { locale.t("ds.compare_card.retry") },
			},
		}, ui.row {
			gap = ui.raw(6, "the mockup's buttons"),
			Button {
				class = "compare-open",
				tone = "secondary",
				size = "xs",
				label = locale.t("ds.compare_card.open"),
				on_click = function()
					props.on_open(now().chat)
				end,
				ui.text { locale.t("ds.compare_card.open") },
			},
			Button {
				class = "compare-keep",
				tone = "secondary",
				size = "xs",
				label = locale.t("ds.compare_card.keep"),
				disabled = function(): boolean
					return now().state ~= "done"
				end,
				on_click = function()
					props.on_keep(now().chat)
				end,
				ui.text { locale.t("ds.compare_card.keep") },
			},
		}),
	}
end

local function head(props: Props): Node
	local function working(): number
		local n = 0
		for _, c in props.columns() do
			if c.state == "working" then
				n += 1
			end
		end
		return n
	end
	return ui.row {
		w_full = true,
		items = "center",
		gap = ui.raw(7, "the mockup's head"),
		px = ui.raw(2, "the mockup's head"),
		pb = ui.raw(8, "the mockup's head"),
		min_w = 0,
		text_size = "$font.size.sm",
		Icon { name = "users-group-rounded", size = 14 },
		ui.text { locale.t("ds.compare_card.title"), shrink = 0, weight = "$font.weight.semibold" },
		ui.show(function(): boolean
			return not props.split()
		end, ui.text {
			function(): string
				return locale.s("ds.compare_card.each", { n = #props.columns() })
			end,
			truncate = true,
			min_w = 0,
			color = "$text.tertiary",
		}),
		ui.div { grow = 1 },
		ui.text {
			function(): string
				local n = working()
				if n > 0 then
					return locale.s("ds.compare_card.working_n", { n = n })
				end
				for _, c in props.columns() do
					if c.state == "done" then
						return locale.s("ds.compare_card.keep_one")
					end
				end
				return locale.s("ds.compare_card.none_done")
			end,
			shrink = 0,
			color = "$text.tertiary",
		},
	}
end

local function note_line(props: Props): Node
	return ui.show(function(): boolean
		return props.note ~= nil and props.note() ~= nil
	end, ui.text {
		function(): string
			return if props.note then props.note() or "" else ""
		end,
		class = "compare-note",
		literal = true,
		wrap = true,
		pt = "$space.2",
		text_size = "$font.size.xs",
		color = "$zeron.status.failed",
	})
end

local function kept_line(c: Column, props: Props): Node
	local others = #props.columns() - 1
	local parts = { locale.s("ds.compare_card.kept", { name = c.name }) }
	if c.merged and #c.merged > 0 then
		table.insert(parts, locale.s("ds.compare_card.merged", { files = table.concat(c.merged, ", ") }))
	end
	if others > 0 then
		table.insert(parts, locale.s("ds.compare_card.not_kept", { n = others }))
	end
	local function link(id: string, key: string, run: () -> ()): Node
		return ui.button {
			class = id,
			label = locale.t(key),
			h = "auto" :: any,
			px = 0,
			py = 0,
			bg = "#00000000",
			color = "$accent",
			hover = { underline = true },
			on_click = run,
			ui.text { locale.t(key) },
		}
	end
	return ui.column {
		w_full = true,
		gap = ui.raw(10, "the mockup's kept answer"),
		ui.row {
			class = "compare-kept",
			w_full = true,
			items = "center",
			gap = "$space.2",
			px = ui.raw(10, "the mockup's card"),
			py = ui.raw(8, "the mockup's card"),
			rounded = ui.raw(14, "the mockup's card"),
			border = 1,
			border_color = "$border",
			text_size = "$font.size.sm",
			Mark { name = c.mark, size = 18 },
			ui.text { table.concat(parts, " · "), literal = true, truncate = true, min_w = 0 },
			ui.div { grow = 1 },
			link("compare-kept-open", "ds.compare_card.open", function()
				props.on_open(c.chat)
			end),
			ui.text { "·", literal = true, color = "$text.tertiary" },
			link("compare-undo", "ds.compare_card.undo", function()
				props.on_undo(c.chat)
			end),
		},
		note_line(props),
		ui.row {
			items = "center",
			gap = ui.raw(6, "the mockup's caption"),
			text_size = "$font.size.xs",
			color = "$text.tertiary",
			Mark { name = c.mark, size = 14 },
			ui.text {
				if c.model and c.model ~= "" then locale.s("ds.compare_card.from", { name = c.name, model = c.model }) else locale.s("ds.compare_card.from_agent", { name = c.name }),
				literal = true,
			},
		},
		ui.div {
			class = "compare-answer",
			w_full = true,
			Markdown {
				text = function(): string
					return props.answer(c.chat) or c.summary or ""
				end,
			},
		},
	}
end

function M.Card(props: Props): Node
	local function kept(): Column?
		for _, c in props.columns() do
			if c.kept then
				return c
			end
		end
		return nil
	end
	local columns = ui.computed(function(): { Column }
		return props.columns()
	end)
	return ui.column {
		class = "compare-card",
		id = `compare-card-{props.compare}`,
		w_full = true,
		min_w = 0,
		layout_duration = if motion.reduced_now() then 0 else 260,
		layout_ease = PANEL_EASE,
		layout_clip = true,
		ui.presence(function(): string
			local c = kept()
			return if c then `kept:{c.chat}` else "open"
		end, function(key: string): Node
			local c = kept()
			if key ~= "open" and c then
				return kept_line(c, props)
			end
			return ui.column {
				w_full = true,
				p = ui.raw(10, "the mockup's card"),
				rounded = ui.raw(14, "the mockup's card"),
				border = 1,
				border_color = "$border",
				head(props),
				ui.row {
					w_full = true,
					flex_wrap = true,
					gap = "$space.2",
					items = "stretch",
					ui.each(columns, function(_c: Column, i: number): Node
						return column(function(): Column
							return columns:get()[i] or _c
						end, props)
					end, {
						key = function(c: Column): string
							return c.chat
						end,
					}),
				},
				note_line(props),
			}
		end, {
			w_full = true,
			enter = motion.transition({ opacity = { 0, 1 }, duration = 160 }),
			exit = motion.transition({ opacity = 0, duration = 120 }),
		}),
	}
end

return M
