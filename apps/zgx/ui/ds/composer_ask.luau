local Icon = require("@self/icon")
local IconButton = require("@self/icon_button").IconButton
local Badge = require("@self/badge").Badge
local control = require("@self/control")
local SelectionMenu = require("@self/selection_menu")
local locale = require("@self/locale")

local M = {}

export type Option = { value: string, label: string, detail: string? }
export type Question = {
	header: string?,
	text: string,
	options: { Option },
	multi: boolean?,
	page: number?,
	pages: number?,
}
export type QuestionProps = {
	question: Question,
	chosen: State<{ [string]: boolean }>,
	on_pick: ((value: string) -> ())?,
	on_close: (() -> ())?,
	closes_on_escape: (() -> boolean)?,
}

export type Approval = {
	title: string,
	command: string?,
	cwd: string?,
	detail: string?,
	-- With choices of its own it is ds/control_ask's card, over the composer.
	choices: { any }?,
}
export type ApprovalProps = { approval: Approval }

local COMMAND_MAX, COMMAND_MAX_SMALL = 240, 150

-- The command an approval asks about, whole: past its cap it scrolls, and says so until its end is in view.
M.Command = ui.component(function(props: { command: string, small: boolean? }): Node
	local inner = ui.ref()
	local offset = ui.use_state(0)
	local cap = if props.small then COMMAND_MAX_SMALL else COMMAND_MAX
	return ui.column {
		w_full = true,
		overflow = "hidden",
		rounded = "$zeron.composer.chip.radius",
		bg = "$zeron.code.wash",
		border = 1,
		border_color = "$zeron.prose.code.edge",
		ui.scroll {
			w_full = true,
			max_h = cap,
			overscroll = "contain",
			offset = offset,
			ui.column {
				ref = inner,
				w_full = true,
				shrink = 0,
				px = if props.small then "$space.2" else "$space.3",
				py = if props.small then "$space.1" else "$space.2",
				SelectionMenu { w_full = true, ui.text {
					props.command,
					literal = true,
					wrap = true,
					font = "$font.mono",
					text_size = if props.small then "$font.size.xs" else "$zeron.prose.code.size",
					line_height = if props.small then "$font.line.xs" else "$zeron.prose.code.line",
					color = "$text.primary",
				} },
			},
		},
		ui.show(function(): boolean
			return (inner.height or 0) - cap - offset:get() > 8
		end, ui.row {
			class = "approval-more",
			role = "button",
			w_full = true,
			h = 26,
			shrink = 0,
			items = "center",
			justify = "center",
			gap = "$space.1",
			cursor = "pointer",
			color = "$text.secondary",
			hover = { bg = "$hover" },
			on_click = function()
				offset:set(offset:peek() + cap - 40)
			end,
			ui.text { locale.t("ds.composer_ask.more"), text_size = "$font.size.xs", weight = "$font.weight.medium" },
			Icon { name = "alt-arrow-down", size = 12 },
		}),
	}
end)

local function head(kind: string | () -> string, page: string?, on_close: (() -> ())?, close_hint: (() -> string)?): Node
	return ui.row {
		h = 28,
		items = "center",
		gap = "$space.2",
		ui.text {
			function(): string
				return string.upper(if type(kind) == "function" then kind() else kind)
			end,
			text_size = "$font.size.xs",
			line_height = "$font.line.xs",
			weight = "$font.weight.medium",
			letter_spacing = 0.6,
			color = "$text.tertiary",
		},
		if page then Badge { page, size = "sm", tabular = true } else nil,
		ui.div { grow = 1 },
		if on_close
			then IconButton {
				icon = "close",
				label = locale.t("ds.composer_ask.close"),
				tooltip = if close_hint then close_hint() else locale.s("ds.composer_ask.close"),
				size = "sm",
				tone = "quiet",
				mr = ui.raw(-4, "the ×'s glyph sits on the text's edge, its box past it"),
				on_click = on_close,
			}
			else nil,
	}
end

local function key(n: number): Node
	return ui.div {
		w = "$zeron.composer.option.key",
		h = "$zeron.composer.option.key",
		shrink = 0,
		items = "center",
		justify = "center",
		rounded = "$zeron.composer.option.key_radius",
		bg = "$zeron.secondary.bg",
		ui.text {
			tostring(n),
			text_size = "$font.size.xs",
			weight = "$font.weight.medium",
			tabular = true,
			color = "$text.secondary",
		},
	}
end

M.Question = ui.component(function(props: QuestionProps): Node
	local q = props.question
	local chosen = props.chosen
	local function picked(v: string): boolean
		return chosen:get()[v] == true
	end
	local rows: { Node } = {}
	for i, o in q.options do
		local function on(): boolean
			return picked(o.value)
		end
		table.insert(
			rows,
			ui.row {
				mx = ui.raw(-8, "the row's wash hangs a step past the text's edge"),
				pl = "$space.2",
				pr = "$space.2",
				py = "$zeron.space.tight",
				gap = "$zeron.space.snug",
				items = "center",
				rounded = "$zeron.composer.option.radius",
				role = if q.multi then "checkbox" else "radio",
				checked = on,
				label = o.label,
				focusable = true,
				cursor = "pointer",
				bg = "#00000000",
				border = 1,
				border_over = true,
				border_color = function()
					return if on() then "$zeron.composer.option.ring" else "#00000000"
				end,
				hover = { bg = "$hover" },
				active = { bg = "$pressed" },
				focus = control.ring,
				on_click = function()
					if props.on_pick then
						props.on_pick(o.value)
					end
				end,
				on_key = function(e)
					if e.key == " " or e.key == "Enter" then
						if props.on_pick then
							props.on_pick(o.value)
						end
						return true
					end
					return false
				end,
				if i <= 9 then key(i) else ui.div { w = "$zeron.composer.option.key", shrink = 0 },
				ui.column {
					grow = 1,
					min_w = 0,
					gap = 0,
					ui.text {
						o.label,
						literal = true,
						wrap = true,
						text_size = "$font.size.md",
						line_height = "$font.line.md",
						weight = "$font.weight.medium",
						color = "$text.primary",
					},
					if o.detail
						then ui.text {
							o.detail,
							literal = true,
							wrap = true,
							text_size = "$font.size.sm",
							line_height = "$font.line.sm",
							color = "$text.tertiary",
						}
						else nil,
				},
				ui.div {
					w = 14,
					shrink = 0,
					items = "center",
					color = "$accent",
					ui.show(on, Icon { name = "check", size = 14 }),
				},
			}
		)
	end
	local page = if q.pages and q.pages > 1 then `{q.page or 1}/{q.pages}` else nil
	return ui.column {
		w_full = true,
		px = "$space.4",
		pt = "$space.2",
		gap = "$space.1",
		head(q.header or function(): string
			return locale.s("ds.composer_ask.question")
		end, page, props.on_close, if props.closes_on_escape
			then function()
				return locale.s(if (props.closes_on_escape :: () -> boolean)() then "ds.composer_ask.close_esc" else "ds.composer_ask.close")
			end
			else nil),
		ui.column {
			pb = "$space.2",
			gap = "$zeron.space.hair",
			ui.text {
				q.text,
				literal = true,
				wrap = true,
				text_size = "$font.size.lg",
				line_height = "$font.line.lg",
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
			if q.multi
				then ui.text { locale.t("ds.composer_ask.multi"), text_size = "$font.size.sm", line_height = "$font.line.sm", color = "$text.tertiary" }
				else nil,
		},
		ui.column { w_full = true, gap = "$zeron.space.hair", role = if q.multi then "group" else "radiogroup", label = q.text, table.unpack(rows) },
	}
end)

M.Approval = ui.component(function(props: ApprovalProps): Node
	local a = props.approval
	return ui.column {
		w_full = true,
		px = "$space.4",
		pt = "$space.2",
		gap = "$space.1",
		head(function(): string
			return locale.s("ds.composer_ask.approval")
		end, nil, nil, nil),
		ui.column {
			pb = "$space.2",
			gap = "$space.2",
			ui.text {
				a.title,
				literal = true,
				wrap = true,
				text_size = "$font.size.lg",
				line_height = "$font.line.lg",
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
			if a.command then M.Command { command = a.command } else nil,
			ui.row {
				gap = "$space.2",
				items = "center",
				if a.cwd
					then ui.text { a.cwd, literal = true, truncate = true, shrink = 1, min_w = 0, font = "$font.mono", text_size = "$font.size.xs", color = "$text.tertiary" }
					else nil,
				if a.detail
					then ui.text { a.detail, literal = true, wrap = true, grow = 1, min_w = 0, text_size = "$font.size.sm", line_height = "$font.line.sm", color = "$text.secondary" }
					else nil,
			},
		},
	}
end)

return M
