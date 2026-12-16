local K = require("@app/screens/shell/whats_new_visuals/kit")
local avatar = require("@app/screens/bots/avatar")

local ASK, SCHEDULED = "Review PR 42", "Daily summary"
local TYPE_AT, SEND_AT, DONE_AT, DUE_AT, SETTLED_AT = 0.4, 1.8, 3.2, 4.0, 5.8
local WIDTH, HEIGHT, PANEL_W, PAD = 316, 136, 124, 6
local TILE_W, TILE_H, CHAT_H = 36, 30, 14

local REVIEWER: avatar.Look = { frame = "flower", color = "violet" }
local PINNED: { { any } } = {
	{ "Writer", { frame = "sun", color = "yellow" } },
	{ "Triage", { frame = "cloud", color = "blue" } },
}
local LOOSE, LOOSE_LINE = "Docs", "Fixed two typos"
local LOOSE_LOOK: avatar.Look = { frame = "round", color = "pink" }

local function blob(look: avatar.Look, size: number): Node
	return ui.svg { src = "code:" .. avatar.svg(look), w = size, h = size, shrink = 0, aria_hidden = true }
end

local function wash(ink: string, shown: (() -> number)?, ring: boolean?): Node
	return ui.div {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		rounded = K.r(6),
		bg = ink,
		border = if ring then 1 else nil,
		border_color = if ring then "$border" else nil,
		opacity = shown,
	}
end

local function tile(props: { name: string, look: avatar.Look, lit: (() -> number)?, bump: (() -> number)? }): Node
	local lit = props.lit
	return ui.column {
		relative = true,
		shrink = 0,
		w = TILE_W,
		h = TILE_H,
		gap = K.sp(2),
		items = "center",
		justify = "center",
		if lit then wash("$zeron.whats_new.wash_08", lit, true) else nil,
		ui.div { shrink = 0, scale = props.bump, blob(props.look, 15) },
		ui.text {
			props.name,
			text_size = K.raw(7.5),
			color = if lit then "$text.primary" else "$text.secondary",
			truncate = true,
			max_w = TILE_W,
		},
	}
end

local function row(name: string, look: avatar.Look, line: string): Node
	return ui.row {
		shrink = 0,
		h = 24,
		px = K.sp(4),
		gap = K.sp(6),
		items = "center",
		blob(look, 15),
		ui.column {
			grow = 1,
			min_w = 0,
			ui.text { name, text_size = K.raw(9.5), weight = "$font.weight.semibold", color = "$text.primary", truncate = true, min_w = 0 },
			K.clip(8, "$text.tertiary", line),
		},
	}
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

local function chat(clock: K.Clock, title: string, arrived: () -> number, working: () -> number, top: (() -> number)?, at: boolean?): Node
	return ui.row {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		y = top,
		h = CHAT_H,
		px = K.sp(4),
		gap = K.sp(4),
		items = "center",
		opacity = arrived,
		mark(clock, working),
		K.clip(9, "$text.secondary", title),
		if at then K.glyph("clock-circle", 9, "$text.tertiary") else nil,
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
	local function count(): string
		local t = clock.t()
		return if t >= DUE_AT then "2" elseif t >= SEND_AT then "1" else "0"
	end
	local tiles: { [any]: any } = {
		shrink = 0,
		w_full = true,
		justify = "center",
		gap = K.sp(2),
		tile {
			name = "Reviewer",
			look = REVIEWER,
			lit = function(): number
				return 1
			end,
			bump = function(): number
				return 1 + 0.18 * math.max(bump(SEND_AT), bump(DUE_AT))
			end,
		},
	}
	for _, p in PINNED do
		table.insert(tiles, tile { name = p[1], look = p[2] })
	end
	local chats = ui.column {
		shrink = 0,
		w_full = true,
		ui.row {
			shrink = 0,
			h = 13,
			px = K.sp(4),
			gap = K.sp(4),
			items = "center",
			ui.text { "Chats", text_size = K.raw(9), weight = "$font.weight.semibold", color = "$text.secondary", wrap = false },
			K.text(9, "$text.tertiary", count),
			ui.div { grow = 1 },
			if hero then nil else K.glyph("alt-arrow-down", 8, "$text.tertiary"),
		},
		ui.div {
			relative = true,
			shrink = 0,
			w_full = true,
			h = function(): number
				return CHAT_H * (sent() + due())
			end,
			chat(clock, SCHEDULED, due, function(): number
				return 1 - K.ramp(clock.t(), SETTLED_AT, 200, K.EASE_OUT)
			end, nil, hero),
			chat(clock, ASK, sent, function(): number
				return 1 - K.ramp(clock.t(), DONE_AT, 200, K.EASE_OUT)
			end, function(): number
				return CHAT_H * due()
			end),
		},
	}
	if hero then
		return ui.row {
			w_full = true,
			h = 84,
			shrink = 0,
			px = K.sp(8),
			pt = K.sp(6),
			gap = K.sp(6),
			items = "start",
			ui.column { shrink = 0, w = 3 * TILE_W + 4, gap = K.sp(2), ui.row(tiles), row(LOOSE, LOOSE_LOOK, LOOSE_LINE) },
			ui.column { grow = 1, min_w = 0, pt = K.sp(2), chats },
		}
	end
	local function lit(): number
		local t = clock.t()
		return K.ramp(t, DUE_AT - 0.45, 200, K.EASE_OUT) * (1 - K.ramp(t, DUE_AT + 0.5, 320, K.EASE_IN))
	end
	local function draft(): string
		local t = clock.t()
		return if t < SEND_AT then K.typed(ASK, t, TYPE_AT, 0.07) else ""
	end
	return K.card {
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		overflow = "hidden",
		ui.row {
			w_full = true,
			h_full = true,
			ui.column {
				w = PANEL_W,
				shrink = 0,
				h_full = true,
				p = K.sp(PAD),
				gap = K.sp(2),
				border_sides = { 0, 1, 0, 0 },
				border_color = "$zeron.divider.line",
				ui.row {
					shrink = 0,
					h = 16,
					px = K.sp(4),
					gap = K.sp(4),
					items = "center",
					ui.text { "Bots", text_size = K.raw(10.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, grow = 1 },
					K.glyph("plus", 9, "$text.tertiary"),
					K.glyph("more-horizontal", 9, "$text.tertiary"),
				},
				ui.row(tiles),
				row(LOOSE, LOOSE_LOOK, LOOSE_LINE),
				ui.div { shrink = 0, w_full = true, h = 1, my = K.sp(2), bg = "$zeron.divider.line" },
				chats,
			},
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
				K.card {
					shrink = 0,
					h = 26,
					px = K.sp(8),
					justify = "center",
					bg = "$background",
					ui.row {
						items = "center",
						ui.show(function(): boolean
							return draft() == ""
						end, K.text(10, "$text.tertiary", "Message Reviewer\u{2026}")),
						K.text(10, "$text.primary", draft),
					},
				},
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
		},
	}
end

return {
	blob = blob,
	wash = wash,
	tile = tile,
	row = row,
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
