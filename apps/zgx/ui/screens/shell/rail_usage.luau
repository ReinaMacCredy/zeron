local ds = require("@ds")
local AgentMark = require("@ds/agent_mark")
local context_usage = require("@ds/context_usage")
local HoverCard = require("@ds/hover_card")
local locale = require("@ds/locale")
local Menu = require("@ds/menu")
local motion = require("@ds/motion")
local PrivateText = require("@ds/private_text")
local agents = require("@account/agents")
local route = require("@app/screens/shell/route")

local M = {}

local BUTTON = 34
local RING_RADIUS, RING_STROKE, RING_GLYPH = 13, 2.5, 14
local CARD_W = 290
local HOVER_FADE = "cubicBezier(.4, 0, .2, 1)"

local PROVIDERS = {
	{ id = "claude-code", name = "Claude Code", mark = "claude" },
	{ id = "codex", name = "Codex", mark = "openai" },
	{ id = "cursor", name = "Cursor", mark = "cursor" },
	{ id = "grok", name = "Grok", mark = "grok" },
	{ id = "devin", name = "Devin", mark = "devin" },
	{ id = "opencode", name = "OpenCode", mark = "opencode" },
	{ id = "pi", name = "Pi", mark = "pi" },
	{ id = "hermes", name = "Hermes", mark = "hermes" },
	{ id = "muse", name = "Muse Code", mark = "muse" },
}

local WINDOW_NAMES: { [string]: string } = {
	Session = "shell.rail.usage.window.session",
	Week = "shell.rail.usage.window.week",
	Day = "shell.rail.usage.window.day",
}

type Live = { provider: any, account: any }

-- One a provider: its account in use, while that reports windows.
local function live_accounts(): { Live }
	local on = agents.on_device:get()[""]
	local out: { Live } = {}
	for _, provider in PROVIDERS do
		for _, account in (on and on[provider.id]) or {} do
			if account.active and #account.windows > 0 then
				table.insert(out, { provider = provider, account = account })
				break
			end
		end
	end
	return out
end

local function most_used(account: any): number
	local most = 0
	for _, w in account.windows do
		most = math.max(most, math.clamp(w.used, 0, 1))
	end
	return most
end

local function tightest(list: { Live }): Live?
	local best: Live? = nil
	for _, live in list do
		if best == nil or most_used(live.account) >= most_used(best.account) then
			best = live
		end
	end
	return best
end

local function window_name(label: string): string
	local key = WINDOW_NAMES[label]
	return if key then locale.s(key) else label
end

local function percent(used: number): string
	return `{math.floor(math.clamp(used, 0, 1) * 100 + 0.5)}%`
end

local function ring_label(): string
	local shown = tightest(live_accounts())
	if not shown then
		local loading = agents.on_device:get()[""] == nil
		return locale.s(if loading then "shell.rail.usage.loading" else "shell.rail.usage.none")
	end
	if most_used(shown.account) >= 1 then
		return locale.s("shell.rail.usage.limit")
	end
	local parts: { string } = {}
	for _, w in shown.account.windows do
		table.insert(parts, `{window_name(w.label)} {percent(w.used)}`)
	end
	return locale.s("shell.rail.usage.line", { name = shown.provider.name, windows = table.concat(parts, ", ") })
end

local function window_row(w: any, binding: boolean): Node
	local hot = w.used >= 1
	local tone = if hot then "$danger" else "$text.secondary"
	return ui.column {
		gap = ui.raw(2, "a window's bar and the line under it, as gpui's card"),
		ui.row {
			items = "center",
			gap = "$space.2",
			ui.text { window_name(w.label), w = ui.raw(62, "gpui's window column"), shrink = 0, truncate = true, color = tone },
			ds.ProgressBar {
				value = function(): number
					return math.clamp(w.used, 0, 1)
				end,
				tone = if w.used >= 0.95 then "danger" elseif w.used >= 0.8 then "warning" else "accent",
				grow = 1,
			},
			ui.text {
				percent(w.used),
				w = ui.raw(44, "gpui's percent column"),
				shrink = 0,
				tabular = true,
				align = "right",
				color = if hot then "$danger" else "$text.primary",
			},
		},
		if hot and binding
			then ui.text {
				ui.t("shell.rail.usage.limit_reached"),
				pl = ui.raw(70, "under the bar: the name's column and its gap"),
				color = tone,
			}
			else nil,
	}
end

local function account_section(live: Live, binding: any): Node
	local a = live.account
	local rows: { any } = {
		gap = "$space.2",
		ui.row {
			items = "center",
			gap = "$zeron.space.tight",
			AgentMark.Mark { label = live.provider.name, mark = live.provider.mark, seed = live.provider.id, size = 13, bare = true },
			ui.text { live.provider.name, shrink = 0, weight = "$font.weight.medium", text_size = "$font.size.sm" },
			if a.plan ~= "" then ui.text { a.plan, shrink = 0, color = "$text.secondary" } else nil,
			ui.div { grow = 1 },
			PrivateText { a.email, reveal = false, truncate = true, shrink = 1, min_w = 0, color = "$text.secondary", text_size = "$font.size.xs" },
		},
	}
	if a.error then
		table.insert(rows, ui.text { a.error, wrap = true, color = "$warning" })
	end
	for _, w in a.windows do
		table.insert(rows, window_row(w, w == binding))
	end
	return ui.column(rows)
end

local function hover_card(): Node
	return HoverCard.Card {
		id = "rail-usage-hover-card",
		w = function(): any
			return if #live_accounts() > 0 then CARD_W else "auto"
		end,
		p = 0,
		gap = 0,
		text_size = "$font.size.xs",
		ui.switch(function(): string
			return if #live_accounts() > 0 then "accounts" else "none"
		end, {
			accounts = ui.column {
				w_full = true,
				gap = 0,
				ui.column {
					w_full = true,
					p = "$space.2",
					gap = "$space.3",
					ui.row {
						w_full = true,
						items = "baseline",
						justify = "between",
						ui.text { ui.t("shell.rail.usage.title"), weight = "$font.weight.medium", text_size = "$font.size.sm" },
						ui.text { ui.t("shell.rail.usage.used"), color = "$text.secondary" },
					},
					ui.column {
						w_full = true,
						gap = "$space.3",
						ui.each(ui.computed(function(): { any }
							local list = live_accounts()
							local best = tightest(list)
							local binding: any = nil
							if best then
								for _, w in best.account.windows do
									if binding == nil or w.used > binding.used then
										binding = w
									end
								end
							end
							local out: { any } = {}
							for _, live in list do
								table.insert(out, { live = live, binding = binding })
							end
							return out
						end), function(item: any): Node
							return account_section(item.live, item.binding)
						end, {
							key = function(item: any): string
								return `{item.live.provider.id}:{item.live.account.id}`
							end,
							gap = "$space.3",
						}),
					},
				},
				Menu.Rule {},
				ui.row {
					w_full = true,
					px = "$space.2",
					py = "$space.2",
					items = "center",
					justify = "between",
					color = "$text.secondary",
					ui.text { ui.t("shell.rail.usage.open_page") },
					ds.Icon { name = "alt-arrow-right", size = 12 },
				},
			},
			none = ui.text { ring_label, px = "$space.2", py = "$space.1", color = "$text.primary", wrap = true },
		}),
	}
end

local function usage_ring(): Node
	ui.effect(function()
		agents.watch_device("")
	end)
	local over = ui.use_state(false)
	local clicked = ui.use_state(false)
	local function shown(): Live?
		return tightest(live_accounts())
	end
	local function hot(): boolean
		local s = shown()
		return s ~= nil and most_used(s.account) >= 1
	end
	local function lit(): boolean
		local c = route.current:get()
		return c.name == "settings" and c.page == "usage"
	end
	local bright = ui.computed(function(): number
		return if over:get() or lit() then 1 else 0
	end)
	local card = ui.show(function(): boolean
		return not clicked:get()
	end, hover_card())
	return ui.button {
		id = "rail-usage",
		label = ring_label,
		tooltip = card,
		tooltip_placement = { side = "right", align = "end", offset = 6 },
		tooltip_interactive = true,
		tooltip_delay = 120,
		relative = true,
		w = BUTTON,
		h = BUTTON,
		shrink = 0,
		p = 0,
		items = "center",
		justify = "center",
		rounded = "$radius.lg",
		bg = "#00000000",
		hover = { bg = "#00000000" },
		active = { bg = "$pressed" },
		cursor = "pointer",
		color = "$text.primary",
		on_hover = function(inside: boolean)
			over:set(inside)
			if inside then
				agents.refresh_device("")
			else
				clicked:set(false)
			end
		end,
		on_click = function()
			clicked:set(true)
			route.settings("usage")
		end,
		ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			rounded = "$radius.lg",
			bg = "$hover",
			opacity = ui.tween(bright, { duration = math.max(motion.ms(150), 1), ease = HOVER_FADE }),
			pointer_events = "none",
		},
		ui.canvas {
			absolute = true,
			left = 0,
			top = 0,
			w = BUTTON,
			h = BUTTON,
			pointer_events = "none",
			draw = function(c, w, h)
				local s = shown()
				local f = if hot() then 1 elseif s then most_used(s.account) else 0
				c:stroke(ui.path():arc(w / 2, h / 2, RING_RADIUS, 0, 360), "$zeron.faint", RING_STROKE)
				if f > 0 then
					local ink = if hot() then "$danger" else context_usage.usage_ink(f)
					c:stroke(ui.path():arc(w / 2, h / 2, RING_RADIUS, -90, 360 * f), ink, RING_STROKE, { cap = "round" })
				end
			end,
		},
		ui.presence(function(): string
			local s = shown()
			return if s then s.provider.id else ""
		end, function(id: string): Node
			if id == "" then
				return ui.div { opacity = 0.5, ds.Icon { name = "usage-chart", size = RING_GLYPH } }
			end
			for _, provider in PROVIDERS do
				if provider.id == id then
					return AgentMark.Mark { label = provider.name, mark = provider.mark, seed = id, size = RING_GLYPH, bare = true }
				end
			end
			return ui.div {}
		end),
		ui.show(hot, ui.row {
			id = "rail-usage-limit",
			absolute = true,
			top = ui.raw(1, "gpui's badge on the ring's corner"),
			right = 0,
			w = 12,
			h = 12,
			items = "center",
			justify = "center",
			rounded = "$radius.full",
			bg = "$danger",
			pointer_events = "none",
			ui.text { "!", text_size = "$font.size.xs", weight = "$font.weight.bold", color = "$accent.text" },
		}),
	}
end

M.live_accounts = live_accounts
M.most_used = most_used
M.Ring = usage_ring

return M
