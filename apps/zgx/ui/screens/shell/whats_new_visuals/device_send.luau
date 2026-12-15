local K = require("@app/screens/shell/whats_new_visuals/kit")

local HOVER_AT, PICK_AT, TYPE_AT, SEND_AT, LAND_AT = 0.5, 1.0, 1.5, 2.7, 3.5
local TYPED = "Run the tests there"
local LIST_W, CARD_W, GAP = 256, 140, 24
local LIST_H, COMPOSER_H = 90, 26

local function wash(ink: string, shown: () -> number): Node
	return ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(6), bg = ink, opacity = shown }
end

local function dot(ink: string): Node
	return ui.div { shrink = 0, w = 5, h = 5, rounded = "$radius.full", bg = ink }
end

local function state(ink: string, copy: string): Node
	return ui.row { shrink = 0, items = "center", gap = K.raw(4), dot(ink), K.text(9.5, "$text.tertiary", copy) }
end

local function device(props: { icon: string, name: string, h: number, note: Node, lit: (() -> number)?, picked: (() -> number)? }): Node
	return ui.row {
		relative = true,
		shrink = 0,
		h = props.h,
		px = K.sp(6),
		gap = K.raw(5),
		items = "center",
		if props.lit then wash("$zeron.whats_new.wash_08", props.lit) else nil,
		if props.picked then wash("$zeron.whats_new.selection", props.picked) else nil,
		K.glyph(props.icon :: any, 11, "$text.secondary"),
		K.text(10.5, "$text.primary", props.name),
		ui.div { grow = 1 },
		props.note,
	}
end

local function composer(clock: K.Clock, h: number): Node
	local function typing(): boolean
		local t = clock.t()
		return t >= TYPE_AT and t < SEND_AT
	end
	local function kept(): boolean
		local t = clock.t()
		return t >= TYPE_AT and t < LAND_AT
	end
	return K.card {
		h = h,
		shrink = 0,
		pl = K.sp(8),
		pr = K.raw(3),
		justify = "center",
		ui.row {
			items = "center",
			gap = K.raw(1),
			K.text(11, function(): string
				return if kept() then "$text.primary" else "$text.tertiary"
			end, function(): string
				return if kept() then K.typed(TYPED, clock.t(), TYPE_AT, 0.05) else "Do anything\u{2026}"
			end),
			ui.show(typing, K.caret(clock)),
			ui.div { grow = 1 },
			ui.row {
				shrink = 0,
				w = h - 6,
				h = h - 6,
				items = "center",
				justify = "center",
				rounded = "$radius.full",
				bg = function(): string
					return if typing() then "$text.primary" else "$zeron.whats_new.wash_10"
				end,
				K.glyph("arrow-up", 10, function(): string
					return if typing() then "$background" else "$text.tertiary"
				end),
			},
		},
	}
end

local function packet(clock: K.Clock, props: { [any]: any }): Node
	props.absolute = true
	props.h = 18
	props.px = K.sp(6)
	props.items = "center"
	props.gap = K.raw(4)
	props.rounded = "$radius.full"
	props.border = 1
	props.border_color = "$border"
	props.bg = "$zeron.whats_new.raised"
	props.opacity = function(): number
		local t = clock.t()
		return K.ramp(t, SEND_AT, 120, K.EASE_OUT) * (1 - K.ramp(t, LAND_AT, 200, K.EASE_OUT))
	end
	table.insert(props, K.glyph("git-branch", 10, "$text.primary"))
	table.insert(props, K.mono(9.5, "$text.primary", "main"))
	if not props.bare then
		table.insert(props, K.mono(9.5, "$text.secondary", "+2"))
	end
	props.bare = nil
	return ui.row(props)
end

local function sending(clock: K.Clock): Node
	return ui.row {
		shrink = 0,
		items = "center",
		gap = K.raw(5),
		opacity = function(): number
			local t = clock.t()
			return K.ramp(t, SEND_AT, 160, K.EASE_OUT) * (1 - K.ramp(t, LAND_AT, 200, K.EASE_OUT))
		end,
		K.spinner(clock, 10),
		K.text(9.5, "$text.secondary", "Sending main to Gaming PC\u{2026}"),
	}
end

local function card(clock: K.Clock): Node
	local function sent(): number
		return K.ramp(clock.t(), SEND_AT, 800, K.EASE_IN_OUT)
	end
	local function rise(): number
		return K.ramp(clock.t(), SEND_AT, 800, K.EASE_IN)
	end
	local function landed(): number
		return K.ramp(clock.t(), LAND_AT, 240, K.EASE_OUT)
	end
	local function lit(): number
		local t = clock.t()
		return K.ramp(t, HOVER_AT, 140, K.EASE_OUT) * (1 - K.ramp(t, PICK_AT, 120, K.EASE_OUT))
	end
	local function picked(): number
		return K.ramp(clock.t(), PICK_AT, 160, K.EASE_OUT)
	end
	local list = K.card {
		w = LIST_W,
		h = LIST_H,
		shrink = 0,
		p = K.sp(4),
		bg = "$zeron.whats_new.raised",
		device { icon = "laptop", name = "MacBook Pro", h = 20, note = K.text(9.5, "$text.tertiary", "You") },
		device { icon = "global", name = "Gaming PC", h = 20, note = state("$zeron.tone.success.ink", "has shop"), lit = lit, picked = picked },
		device { icon = "global", name = "devbox", h = 20, note = state("$zeron.tone.warning.ink", "clones shop first") },
		ui.row {
			shrink = 0,
			h = 20,
			mt = K.sp(2),
			px = K.sp(6),
			items = "center",
			border_sides = { 1, 0, 0, 0 },
			border_color = "$zeron.divider.line",
			K.text(9.5, "$text.tertiary", "Your branch and unsaved changes go with the chat."),
		},
	}
	local goes = ui.row {
		shrink = 0,
		items = "center",
		gap = K.raw(5),
		opacity = function(): number
			local t = clock.t()
			return K.ramp(t, PICK_AT + 0.15, 220, K.EASE_OUT) * (1 - K.ramp(t, SEND_AT, 120, K.EASE_IN))
		end,
		dot("$zeron.tone.success.ink"),
		K.text(9.5, "$text.secondary", "main and its unsaved changes go to Gaming PC."),
	}
	local there = ui.column {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		gap = K.sp(4),
		opacity = landed,
		y = function(): number
			return (1 - landed()) * 4
		end,
		ui.row {
			h = 22,
			px = K.sp(6),
			items = "center",
			gap = K.raw(5),
			rounded = K.raw(6),
			bg = "$zeron.whats_new.wash_06",
			K.spinner(clock, 11),
			K.text(10.5, "$text.primary", "Run the tests"),
		},
		ui.row {
			px = K.sp(6),
			items = "center",
			gap = K.raw(4),
			K.text(9.5, "$text.secondary", "Working"),
			ui.div { grow = 1 },
			K.glyph("git-branch", 10, "$text.tertiary"),
			K.mono(9.5, "$text.tertiary", "main"),
		},
	}
	local body_h = LIST_H + COMPOSER_H + 14 + 12
	return ui.row {
		relative = true,
		shrink = 0,
		gap = K.raw(GAP),
		items = "start",
		ui.column {
			w = LIST_W,
			shrink = 0,
			gap = K.sp(6),
			list,
			composer(clock, COMPOSER_H),
			ui.overlay { shrink = 0, h = 14, w_full = true, goes, sending(clock) },
		},
		K.card {
			w = CARD_W,
			h = body_h,
			shrink = 0,
			p = K.sp(8),
			gap = K.sp(6),
			ui.row { shrink = 0, h = 14, items = "center", gap = K.raw(5), K.glyph("global", 11, "$text.secondary"), K.text(10.5, "$text.secondary", "Gaming PC") },
			ui.div { relative = true, grow = 1, min_h = 0, w_full = true, there },
		},
		packet(clock, {
			left = function(): number
				return K.lerp(LIST_W - 64, LIST_W + GAP + 10, sent())
			end,
			top = function(): number
				return K.lerp(LIST_H + 6 + COMPOSER_H / 2 - 9, 30, rise())
			end,
		}),
	}
end

local function hero(clock: K.Clock): Node
	local function sent(): number
		return K.ramp(clock.t(), SEND_AT, 700, K.EASE_IN_OUT)
	end
	local function landed(): number
		return K.ramp(clock.t(), LAND_AT, 220, K.EASE_OUT)
	end
	local function picked(): number
		return K.ramp(clock.t(), PICK_AT, 160, K.EASE_OUT)
	end
	local function has(): number
		return 1 - landed()
	end
	return ui.column {
		relative = true,
		w_full = true,
		h = 84,
		shrink = 0,
		px = K.sp(10),
		pt = K.sp(6),
		gap = K.sp(6),
		K.card {
			shrink = 0,
			mr = K.raw(24),
			p = K.sp(2),
			bg = "$zeron.whats_new.raised",
			device {
				icon = "global",
				name = "Gaming PC",
				h = 18,
				picked = picked,
				note = ui.overlay {
					shrink = 0,
					ui.div { opacity = has, state("$zeron.tone.success.ink", "has shop") },
					ui.row { opacity = landed, items = "center", gap = K.raw(4), K.spinner(clock, 10), K.text(9.5, "$text.secondary", "Working") },
				},
			},
			device { icon = "global", name = "devbox", h = 18, note = state("$zeron.tone.warning.ink", "clones shop first") },
		},
		ui.overlay { shrink = 0, h = 12, w_full = true, px = K.sp(4), sending(clock) },
		packet(clock, {
			bare = true,
			right = function(): number
				return K.lerp(4, 40, sent())
			end,
			top = function(): number
				return K.lerp(50, 7, sent())
			end,
		}),
	}
end

return {
	card = { period = 7.2, rest = 4.6, build = card },
	hero = { period = 7.2, rest = 4.6, build = hero },
}
