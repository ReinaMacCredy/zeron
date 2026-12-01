local K = require("@app/screens/shell/whats_new_visuals/kit")
local avatar = require("@app/screens/bots/avatar")

local ASK, SCHEDULED = "Review PR 42", "Daily summary"
local TYPE_AT, SEND_AT, DONE_AT, DUE_AT, SETTLED_AT = 0.4, 1.8, 3.2, 4.0, 5.8
local WIDTH, HEIGHT, PANEL_W, PAD = 316, 136, 120, 6
local ROW_H, HERO_ROW_H, CHAT_H = 24, 22, 15

local REVIEWER: avatar.Look = { frame = "flower", color = "violet" }
local OTHERS: { { any } } = {
	{ "Writer", { frame = "sun", color = "yellow" } },
	{ "Triage", { frame = "cloud", color = "blue" } },
}

local function blob(look: avatar.Look, size: number): Node
	return ui.svg { src = "code:" .. avatar.svg(look), w = size, h = size, shrink = 0, aria_hidden = true }
end

local function wash(ink: string, shown: (() -> number)?): Node
	return ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(6), bg = ink, opacity = shown }
end

local function mark(clock: K.Clock, working: () -> number): Node
	return ui.overlay {
		shrink = 0,
		w = 9,
		h = 9,
		ui.div { w = 9, h = 9, opacity = working, K.spinner(clock, 9) },
		ui.row {
			w = 9,
			h = 9,
			items = "center",
			justify = "center",
			opacity = function(): number
				return 1 - working()
			end,
			ui.div { w = 5, h = 5, rounded = "$radius.full", bg = "$text.tertiary" },
		},
	}
end

local function chat(clock: K.Clock, title: string, arrived: () -> number, working: () -> number, top: (() -> number)?, at: string?): Node
	return ui.row {
		absolute = true,
		left = 6,
		right = 0,
		top = 0,
		y = top,
		h = CHAT_H,
		gap = K.sp(4),
		items = "center",
		opacity = arrived,
		mark(clock, working),
		K.clip(9, "$text.secondary", title),
		if at then K.glyph("clock-circle", 9, "$text.tertiary") else nil,
		if at then K.text(8.5, "$text.tertiary", at) else nil,
	}
end

local function bot(props: { name: string, look: Node, h: number, selected: boolean?, gone: (() -> number)? }): Node
	local gone = props.gone
	local row: { [any]: any } = {
		relative = true,
		shrink = 0,
		h = props.h,
		px = K.sp(4),
		gap = K.sp(6),
		items = "center",
		if props.selected then wash("$zeron.whats_new.wash_08") else nil,
		props.look,
		K.clip(10, "$text.primary", props.name),
	}
	if not gone then
		return ui.row(row)
	end
	row.relative = nil
	row.absolute = true
	row.left = 0
	row.right = 0
	row.top = 0
	return ui.div {
		relative = true,
		shrink = 0,
		h = function(): number
			return props.h * (1 - gone())
		end,
		opacity = function(): number
			return 1 - gone()
		end,
		ui.row(row),
	}
end

local function chip(icon: any, label: string, lit: (() -> number)?): Node
	return ui.row {
		relative = true,
		shrink = 0,
		h = 20,
		px = K.sp(6),
		gap = K.sp(4),
		items = "center",
		rounded = K.r(6),
		border = 1,
		border_color = "$border",
		if lit then wash("$zeron.whats_new.accent_16", lit) else nil,
		K.glyph(icon, 10, "$text.secondary"),
		K.text(9.5, "$text.secondary", label),
	}
end

local function visual(clock: K.Clock, hero: boolean): Node
	local function sent(): number
		return K.ramp(clock.t(), SEND_AT, 260, K.EASE_OUT_QUINT)
	end
	local function due(): number
		return K.ramp(clock.t(), DUE_AT, 260, K.EASE_OUT_QUINT)
	end
	local function bump(at: number): number
		local t = clock.t()
		return K.ramp(t, at, 160, K.EASE_OUT) * (1 - K.ramp(t, at + 0.16, 260, K.EASE_IN_OUT))
	end
	local row_h = if hero then HERO_ROW_H else ROW_H
	local list: { [any]: any } = {
		bot {
			name = "Reviewer",
			h = row_h,
			selected = true,
			look = ui.div {
				shrink = 0,
				scale = function(): number
					return 1 + 0.18 * math.max(bump(SEND_AT), bump(DUE_AT))
				end,
				blob(REVIEWER, 16),
			},
		},
		ui.div {
			relative = true,
			shrink = 0,
			ml = K.raw(11),
			h = function(): number
				return CHAT_H * (sent() + due())
			end,
			border_sides = { 0, 0, 0, 1 },
			border_color = "$border",
			chat(clock, SCHEDULED, due, function(): number
				return 1 - K.ramp(clock.t(), SETTLED_AT, 200, K.EASE_OUT)
			end, nil, if hero then "09:00" else nil),
			chat(clock, ASK, sent, function(): number
				return 1 - K.ramp(clock.t(), DONE_AT, 200, K.EASE_OUT)
			end, function(): number
				return CHAT_H * due()
			end),
		},
	}
	for i, other in OTHERS do
		table.insert(list, bot { name = other[1], look = blob(other[2], 16), h = row_h, gone = if hero and i == #OTHERS then due else nil })
	end
	if hero then
		list.w_full = true
		list.h = 84
		list.shrink = 0
		list.px = K.sp(10)
		return ui.column(list)
	end
	local function lit(): number
		local t = clock.t()
		return K.ramp(t, DUE_AT - 0.45, 200, K.EASE_OUT) * (1 - K.ramp(t, DUE_AT + 0.5, 320, K.EASE_IN))
	end
	local function draft(): string
		local t = clock.t()
		return if t < SEND_AT then K.typed(ASK, t, TYPE_AT, 0.07) else ""
	end
	local function count(): string
		local t = clock.t()
		return if t >= DUE_AT then "2" elseif t >= SEND_AT then "1" else "0"
	end
	local panel: { [any]: any } = {
		w = PANEL_W,
		shrink = 0,
		h_full = true,
		p = K.sp(PAD),
		border_sides = { 0, 1, 0, 0 },
		border_color = "$border",
		ui.row {
			shrink = 0,
			h = 18,
			px = K.sp(4),
			items = "center",
			ui.text { "Bots", text_size = K.raw(10.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, grow = 1 },
			K.glyph("plus", 9, "$text.tertiary"),
		},
	}
	for _, row in ipairs(list) do
		table.insert(panel, row)
	end
	return ui.row(K.surface {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		overflow = "hidden",
		ui.column(panel),
		ui.column {
			grow = 1,
			min_w = 0,
			h_full = true,
			p = K.sp(10),
			gap = K.sp(8),
			ui.row {
				shrink = 0,
				gap = K.sp(6),
				items = "center",
				blob(REVIEWER, 26),
				ui.column {
					grow = 1,
					min_w = 0,
					gap = K.raw(1),
					ui.text { "Reviewer", text_size = K.raw(11), weight = "$font.weight.semibold", color = "$text.primary", wrap = false },
					ui.text { "Review each change for correctness first.", text_size = K.raw(9), color = "$text.tertiary", truncate = true, min_w = 0 },
				},
			},
			ui.row(K.surface {
				shrink = 0,
				h = 26,
				px = K.sp(8),
				items = "center",
				bg = "$background",
				ui.show(function(): boolean
					return draft() == ""
				end, K.text(10, "$text.tertiary", "Message Reviewer\u{2026}")),
				K.text(10, "$text.primary", draft),
			}),
			ui.row {
				shrink = 0,
				gap = K.sp(6),
				chip("clock-circle", "Every day 09:00", lit),
				chip("document", "Memory"),
			},
			ui.row {
				shrink = 0,
				gap = K.sp(4),
				items = "center",
				K.text(9.5, "$text.secondary", "Chats"),
				K.text(9.5, "$text.tertiary", count),
			},
		},
	})
end

return {
	card = {
		period = 7.4,
		rest = 6.2,
		build = function(clock: K.Clock): Node
			return visual(clock, false)
		end,
	},
	hero = {
		period = 7.4,
		rest = 6.2,
		build = function(clock: K.Clock): Node
			return visual(clock, true)
		end,
	},
}
