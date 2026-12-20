-- A Tandem hand-off as the transcript shows it: a divider "[mark] From →
-- [mark] To · why" between rules (marks only when the two are different
-- agents), Open on it when the executor works in a chat of its own (its
-- device beside its name). Over a hand-off, the plan it carries: open while
-- it is the latest, else folded to its line, opened by a click. Under a
-- hand-back, the report it brought, folded; and a branch not merged yet
-- under the last hand-back naming it.
--
--   Divider { id, m = fn, named, standing, ... }
--   Start { id, start = fn, named, device }   the mode reaching the planner

local Icon = require("@self/icon")
local Mark = require("@self/mark")
local DeviceMark = require("@self/device_mark")
local control = require("@self/control")
local locale = require("@self/locale")

local M = {}

export type Side = { harness: string?, model: string? }
export type Record = {
	leg: "executor" | "planner",
	planner: Side?,
	executor: Side?,
	why: string?,
	text: string?,
	replan_if: string?,
	chat: string?,
	device: string?,
	branch: string?,
}
export type Named = { name: string, mark: Mark.Name? }
-- Where a hand-off stands among the chat's others (the transcript's scan).
export type Standing = { latest: boolean?, revised: boolean?, replaced: boolean?, unmerged: boolean? }
export type Props = {
	id: string,
	m: () -> any,
	named: (side: Side?) -> Named,
	standing: () -> Standing,
	prose: (text: () -> string, ink: string?) -> Node,
	device: ((id: string) -> DeviceMark.Look?)?,
	chat_title: ((chat: string) -> string?)?,
	can_diff: ((chat: string) -> boolean)?,
	on_open: ((chat: string, title: string) -> ())?,
	on_diff: ((chat: string) -> ())?,
}

ui.theme.tokens { ["zeron.tandem.badge"] = "alpha({accent}, 0.14)" }

local SWAP = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M5 8h14m-3.25-3.25L19 8l-3.25 3.25M19 16H5m3.25-3.25L5 16l3.25 3.25"/></svg>'
local FOLD = 220
-- Kept across remounts: a plan opened or folded by hand, a report opened.
local PLANS = ui.state("tandem_plans", {} :: { [string]: boolean })
local REPORTS = ui.state("tandem_reports", {} :: { [string]: boolean })

local function t(key: string): any
	return locale.t(`ds.transcript.tandem.{key}`)
end

local function record(props: Props): Record
	return props.m().tandem or { leg = "executor" }
end

local function rule(): Node
	return ui.div { grow = 1, min_w = 12, h = 1, bg = "$zeron.divider.subtle", aria_hidden = true }
end

local function pill(words: any, label: any, on_click: () -> ()): Node
	return ui.button {
		label = label,
		shrink = 0,
		h = 20,
		px = "$space.2",
		items = "center",
		rounded = "$radius.full",
		border = 1,
		border_color = "$border",
		bg = "#00000000",
		color = "$text.primary",
		hover = { bg = "$hover" },
		active = { bg = "$pressed" },
		focus = control.ring,
		cursor = "pointer",
		selectable = false,
		on_click = on_click,
		ui.text { words, text_size = "$font.size.xs" },
	}
end

local function chip(words: () -> string): Node
	return ui.row {
		class = "tandem-branch",
		shrink = 1,
		min_w = ui.raw(64, "a few letters of a branch's name"),
		h = 20,
		px = ui.raw(6, "the mockup's chip"),
		items = "center",
		rounded = "$zeron.corner.6",
		bg = "$zeron.tool_badge.bg",
		ui.text { words, literal = true, truncate = true, min_w = 0, font = "$font.mono", text_size = "$font.size.xs", color = "$text.primary" },
	}
end

local function name(now: () -> Named, marked: () -> boolean): Node
	return ui.row {
		gap = ui.raw(5, "Zeron's caption mark-to-name gap"),
		items = "center",
		shrink = 0,
		ui.show(marked, ui.div {
			aria_hidden = true,
			ui.presence(function(): string?
				return now().mark
			end, function(mark: string): Node
				return Mark { name = mark :: any, size = 14, bare = true }
			end),
		}),
		ui.text {
			function(): string
				return now().name
			end,
			literal = true,
			weight = "$font.weight.semibold",
			color = "$text.primary",
		},
	}
end

local function folding(open: () -> boolean, body: Node): Node
	return ui.column {
		w_full = true,
		overflow = "hidden",
		layout = "height",
		layout_clip = true,
		layout_duration = FOLD,
		layout_ease = "outQuart",
		max_h = function(): number
			return if open() then 1e6 else 0
		end,
		ui.show(open, body),
	}
end

local function line(props: Props): Node
	local function r(): Record
		return record(props)
	end
	local function to_executor(): boolean
		return r().leg ~= "planner"
	end
	local function marked(): boolean
		local x = r()
		return (x.planner and x.planner.harness) ~= (x.executor and x.executor.harness)
	end
	local function from(): Named
		local x = r()
		return props.named(if to_executor() then x.planner else x.executor)
	end
	local function to(): Named
		local x = r()
		return props.named(if to_executor() then x.executor else x.planner)
	end
	local function look(): DeviceMark.Look?
		local d = r().device
		return if d and props.device then props.device(d) else nil
	end
	local function on(executor_side: boolean): Node
		return ui.show(function(): boolean
			return to_executor() == executor_side
		end, DeviceMark.Tag { look = look, lead = locale.s("ds.transcript.tandem.on"), text_size = "$font.size.xs", color = "$text.primary", shrink = 0 })
	end
	-- The executor's own chat, once it is listed (a delegated chat's Open waits as long).
	local function title(): string?
		local c = r().chat
		return if c and props.chat_title then props.chat_title(c) else nil
	end
	local function said(): string
		local x = r()
		local words = `{from().name} → {to().name}`
		return if x.why then `{words} · {x.why}` else words
	end
	return ui.row {
		id = `{props.id}-line`,
		class = "tandem-line",
		w_full = true,
		gap = "$space.2",
		items = "center",
		selectable = false,
		rule(),
		ui.row {
			role = "group",
			label = said,
			shrink = 1,
			min_w = 0,
			max_w = "82%",
			gap = ui.raw(6, "Zeron's caption gap"),
			items = "center",
			overflow = "hidden",
			text_size = "$font.size.xs",
			color = "$text.tertiary",
			ui.svg { src = `code:{SWAP}`, w = 12, h = 12, shrink = 0, aria_hidden = true, tint = "currentColor" },
			name(from, marked),
			on(false),
			ui.div { aria_hidden = true, shrink = 0, Icon { name = "arrow-right", size = 12 } },
			name(to, marked),
			on(true),
			ui.show(function(): boolean
				return r().why ~= nil
			end, ui.text {
				function(): string
					return `· {r().why or ""}`
				end,
				literal = true,
				truncate = true,
				min_w = 0,
				shrink = 1,
			}),
			ui.show(function(): boolean
				return title() ~= nil and props.on_open ~= nil
			end, pill(t("open"), function(): string
				return locale.s("ds.transcript.delegated.open_chat", { title = title() or "" })
			end, function()
				local x, named = r(), title()
				if x.chat and named and props.on_open then
					props.on_open(x.chat, named)
				end
			end)),
		},
		rule(),
	}
end

export type Start = { planner: Side?, executor: Side?, device: string?, no_handoff: boolean? }
export type StartProps = {
	id: string,
	start: () -> Start,
	named: (side: Side?) -> Named,
	device: ((id: string) -> DeviceMark.Look?)?,
}

-- The line under the message that brought the planner its role: "Tandem on · X plans, Y runs", or that no plan can be handed over.
function M.Start(props: StartProps): Node
	local function r(): Start
		return props.start()
	end
	local function off(): boolean
		return r().no_handoff == true
	end
	-- (The names keep their own weight wherever a language puts them.)
	local function words(): { { text: string, name: boolean } }
		local x = r()
		local out = { { text = locale.s("ds.transcript.tandem.start"), name = true }, { text = " · ", name = false } }
		if off() then
			table.insert(out, { text = locale.s("ds.transcript.tandem.start_off"), name = false })
			return out
		end
		local names = { ["\1"] = props.named(x.planner).name, ["\2"] = props.named(x.executor).name }
		for before, mark in string.gmatch(locale.s("ds.composer.mode.tandem_hint", { planner = "\1", executor = "\2" }) .. "\3", "([^\1\2\3]*)([\1\2\3])") do
			if before ~= "" then
				table.insert(out, { text = before, name = false })
			end
			if names[mark] then
				table.insert(out, { text = names[mark], name = true })
			end
		end
		return out
	end
	local function said(): string
		local all = ""
		for _, w in words() do
			all ..= w.text
		end
		return all
	end
	local function look(): DeviceMark.Look?
		local d = r().device
		return if d and props.device then props.device(d) else nil
	end
	return ui.row {
		id = `{props.id}-line`,
		class = "tandem-start",
		w_full = true,
		gap = "$space.2",
		items = "center",
		selectable = false,
		rule(),
		ui.row {
			role = "group",
			label = said,
			shrink = 1,
			min_w = 0,
			max_w = "82%",
			gap = ui.raw(6, "Zeron's caption gap"),
			items = "center",
			overflow = "hidden",
			text_size = "$font.size.xs",
			color = function(): string
				return if off() then "$zeron.tone.warning.ink" else "$text.tertiary"
			end,
			ui.svg { src = `code:{SWAP}`, w = 12, h = 12, shrink = 0, aria_hidden = true, tint = "currentColor" },
			ui.presence(said, function(): Node
				local line: { [any]: any } = { text_size = "$font.size.xs", truncate = true, min_w = 0, shrink = 1 }
				local ink = if off() then nil else "$text.primary"
				for _, w in words() do
					table.insert(line, ui.span { w.text, literal = true, weight = if w.name then "$font.weight.semibold" else nil, color = if w.name then ink else nil })
				end
				return ui.rich(line)
			end),
			DeviceMark.Tag { look = look, lead = locale.s("ds.transcript.tandem.on"), text_size = "$font.size.xs", color = "$text.primary", shrink = 0 },
		},
		rule(),
	}
end

local function plan(props: Props): Node
	local id = props.id
	local function open(): boolean
		local by_hand = PLANS:get()[id]
		if by_hand ~= nil then
			return by_hand
		end
		return props.standing().latest == true
	end
	local function badge(): string?
		local s = props.standing()
		if s.replaced then
			return "replaced"
		elseif s.latest then
			return if s.revised then "revised" else "started"
		end
		return nil
	end
	local function toggle()
		PLANS:set_key(id, not open())
	end
	return ui.column {
		id = `{id}-plan`,
		class = "tandem-plan",
		w_full = true,
		mb = ui.raw(10, "the mockup's plan card, over the divider that sends it"),
		px = ui.raw(13, "the mockup's plan card"),
		py = function(): number
			return ui.raw(if open() then 11 else 7, "the mockup's plan card, folded to its line")
		end,
		rounded = "$zeron.corner.14",
		border = 1,
		border_color = "$border",
		bg = "$surface.raised",
		ui.row {
			id = `{id}-plan-head`,
			role = "button",
			label = locale.s("ds.transcript.tandem.plan"),
			expanded = open,
			focusable = true,
			cursor = "pointer",
			selectable = false,
			w_full = true,
			gap = "$space.2",
			items = "center",
			on_click = toggle,
			on_key = function(e: any): boolean
				if e.key == "Enter" or e.key == " " or e.key == "Space" then
					toggle()
					return true
				end
				return false
			end,
			ui.text {
				t("plan"),
				text_size = "$font.size.sm",
				weight = function(): string
					return if open() then "$font.weight.semibold" else "$font.weight.medium"
				end,
				color = function(): string
					return if open() then "$text.primary" else "$text.secondary"
				end,
			},
			ui.presence(badge, function(kind: string): Node
				local quiet = kind == "replaced"
				return ui.row {
					class = "tandem-badge",
					h = 20,
					px = "$space.2",
					items = "center",
					rounded = "$radius.full",
					bg = if quiet then "$zeron.secondary.bg" else "$zeron.tandem.badge",
					color = if quiet then "$text.secondary" else "$accent",
					ui.text { t(kind), text_size = "$font.size.xs" },
				}
			end),
		},
		folding(
			open,
			ui.column {
				w_full = true,
				pt = ui.raw(8, "the mockup's plan steps"),
				props.prose(function(): string
					return record(props).text or ""
				end),
				ui.show(function(): boolean
					return record(props).replan_if ~= nil
				end, ui.column {
					class = "tandem-again",
					w_full = true,
					mt = ui.raw(8, "the mockup's plan card"),
					gap = ui.raw(8, "the mockup's plan card"),
					ui.div { w_full = true, h = 1, bg = "$border", aria_hidden = true },
					ui.row {
						w_full = true,
						gap = ui.raw(6, "the mockup's plan card"),
						items = "start",
						text_size = "$font.size.sm",
						ui.text { t("plans_again_if"), shrink = 0, color = "$text.secondary" },
						ui.text {
							function(): string
								return record(props).replan_if or ""
							end,
							literal = true,
							wrap = true,
							grow = 1,
							min_w = 0,
							color = "$text.primary",
						},
					},
				}),
			}
		),
	}
end

local function row_glyph(icon: string): Node
	return ui.div { aria_hidden = true, shrink = 0, color = "$text.tertiary", Icon { name = icon :: any, size = 14 } }
end

local function report(props: Props): Node
	local id = props.id
	local function open(): boolean
		return REPORTS:get()[id] == true
	end
	local function toggle()
		REPORTS:set_key(id, if open() then nil else true)
	end
	local function from(): string
		return locale.s("ds.transcript.tandem.report_from", { name = props.named(record(props).executor).name })
	end
	return ui.column {
		w_full = true,
		mt = ui.raw(6, "the mockup's rows under a divider"),
		ui.row {
			id = `{id}-report`,
			class = "tandem-report",
			role = "button",
			label = function(): string
				return `{locale.s("ds.transcript.tandem.report")} {from()}`
			end,
			expanded = open,
			focusable = true,
			cursor = "pointer",
			selectable = false,
			h = 26,
			gap = ui.raw(7, "the mockup's row"),
			items = "center",
			min_w = 0,
			text_size = "$font.size.sm",
			on_click = toggle,
			on_key = function(e: any): boolean
				if e.key == "Enter" or e.key == " " or e.key == "Space" then
					toggle()
					return true
				end
				return false
			end,
			row_glyph("document"),
			ui.text { t("report"), shrink = 0, color = "$text.secondary" },
			ui.show(function(): boolean
				return record(props).branch ~= nil
			end, chip(function(): string
				return record(props).branch or ""
			end)),
			ui.text { from, literal = true, truncate = true, min_w = 0, shrink = 1, color = "$text.primary" },
			ui.div {
				aria_hidden = true,
				shrink = 0,
				color = "$text.tertiary",
				Icon {
					name = function(): any
						return if open() then "alt-arrow-up" else "alt-arrow-down"
					end,
					size = 12,
				},
			},
		},
		folding(
			open,
			ui.row {
				w_full = true,
				pt = ui.raw(2, "the mockup's report box"),
				pl = ui.raw(21, "under the row's words, past its glyph"),
				ui.column {
					class = "tandem-report-text",
					grow = 1,
					min_w = 0,
					px = ui.raw(10, "the mockup's report box"),
					py = ui.raw(7, "the mockup's report box"),
					rounded = "$zeron.corner.8",
					bg = "$zeron.secondary.bg",
					props.prose(function(): string
						return record(props).text or ""
					end, "$text.secondary"),
				},
			}
		),
	}
end

local function unmerged(props: Props): Node
	return ui.row {
		class = "tandem-unmerged",
		h = 26,
		gap = ui.raw(7, "the mockup's row"),
		items = "center",
		min_w = 0,
		text_size = "$font.size.sm",
		row_glyph("terminal"),
		ui.text { t("not_merged"), shrink = 0, color = "$text.secondary" },
		chip(function(): string
			return record(props).branch or ""
		end),
		ui.show(function(): boolean
			local c = record(props).chat
			return c ~= nil and props.on_diff ~= nil and props.can_diff ~= nil and props.can_diff(c)
		end, pill(locale.t("ds.transcript.delegated.view_diff"), locale.s("ds.transcript.delegated.view_diff"), function()
			local c = record(props).chat
			if c and props.on_diff then
				props.on_diff(c)
			end
		end)),
	}
end

M.Divider = ui.component(function(props: Props): Node
	local function r(): Record
		return record(props)
	end
	return ui.column {
		class = "tandem",
		w_full = true,
		ui.show(function(): boolean
			local x = r()
			return x.leg ~= "planner" and x.text ~= nil and x.text ~= ""
		end, plan(props)),
		line(props),
		ui.show(function(): boolean
			local x = r()
			return x.leg == "planner" and x.text ~= nil and x.text ~= ""
		end, report(props)),
		ui.show(function(): boolean
			return r().branch ~= nil and props.standing().unmerged == true
		end, unmerged(props)),
	}
end)

return M
