local K = require("@app/screens/shell/whats_new_visuals/kit")

local OPEN_AT, HOVER_AT, PRESS_AT, FOLD_AT = 0.6, 2.5, 3.0, 3.3
local WIDTH, ROW_H, TICK = 280, 29, 0.9
local DEV_LINES = { "GET /cart 200 in 14ms", "GET /checkout 200 in 9ms", "POST /api/order 201 in 31ms" }

local function frame(props: { [any]: any }): Node
	props.shrink = 0
	props.h = 22
	props.px = K.raw(9)
	props.items = "center"
	props.gap = K.raw(5)
	props.rounded = "$radius.full"
	props.border = 1
	props.bg = "$zeron.whats_new.block"
	return ui.row(props)
end

local function wash(ink: string, shown: () -> number): Node
	return ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, rounded = K.r(6), bg = ink, opacity = shown }
end

local function idle_ring(): Node
	return ui.div { w = 7, h = 7, rounded = "$radius.full", border = 1.25, border_color = "$text.tertiary" }
end

local function none(): number
	return 0
end

local function row(props: { mark: Node, label: string, chat: string, meta: string | () -> string, meta_ink: string, line: string | () -> string, hover: () -> number, press: () -> number }): Node
	return ui.column {
		relative = true,
		h = ROW_H,
		px = K.sp(6),
		justify = "center",
		wash("$zeron.whats_new.wash_08", props.hover),
		wash("$zeron.whats_new.selection", props.press),
		ui.row {
			gap = K.sp(6),
			items = "center",
			ui.row { shrink = 0, w = 12, h = 12, items = "center", justify = "center", props.mark },
			K.text(10.5, "$text.primary", props.label),
			K.clip(9, "$text.tertiary", props.chat),
			K.mono(9, props.meta_ink, props.meta),
		},
		ui.text {
			props.line,
			pl = K.raw(18),
			text_size = K.raw(9),
			font = "$font.mono",
			color = "$text.secondary",
			truncate = true,
			min_w = 0,
		},
	}
end

local function build(clock: K.Clock): Node
	local function shown(): number
		local t = clock.t()
		return K.ramp(t, OPEN_AT, 220, K.EASE_OUT) * (1 - K.ramp(t, FOLD_AT, 200, K.EASE_IN))
	end
	local function hover(): number
		return K.ramp(clock.t(), HOVER_AT, 120, K.EASE_OUT)
	end
	local function press(): number
		return K.ramp(clock.t(), PRESS_AT, 80, K.EASE_OUT)
	end
	local function elapsed(): string
		local s = 74 + math.floor(clock.t())
		return string.format("%dm %02ds", math.floor(s / 60), s % 60)
	end
	local function dev_line(): string
		return DEV_LINES[math.floor(clock.t() / TICK) % #DEV_LINES + 1]
	end
	local card = K.card {
		w = WIDTH,
		shrink = 0,
		p = K.sp(2),
		bg = "$zeron.whats_new.raised",
		shadow = "$shadow.md",
		opacity = shown,
		y = function(): number
			return (1 - shown()) * 8
		end,
		ui.row {
			h = 18,
			px = K.sp(6),
			items = "center",
			ui.text { "Terminals", text_size = K.raw(10.5), weight = "$font.weight.semibold", color = "$text.primary", wrap = false, grow = 1 },
			K.text(9.5, "$text.secondary", "1 running \u{b7} 3 chats"),
		},
		row {
			mark = K.spinner(clock, 12),
			label = "npm run dev",
			chat = "Ship the shop",
			meta = elapsed,
			meta_ink = "$text.secondary",
			line = dev_line,
			hover = none,
			press = none,
		},
		row {
			mark = K.glyph("close", 11, "$danger"),
			label = "cargo test",
			chat = "Login",
			meta = "exit 101",
			meta_ink = "$danger",
			line = "test result: FAILED. 41 passed; 1 failed",
			hover = hover,
			press = press,
		},
		row {
			mark = idle_ring(),
			label = "Terminal 1",
			chat = "Checkout",
			meta = "idle",
			meta_ink = "$text.secondary",
			line = "Already up to date.",
			hover = none,
			press = none,
		},
	}
	local pill = frame {
		border_color = function(): string
			return if shown() > 0 then "$text.secondary" else "$border.strong"
		end,
		K.glyph("terminal", 12, "$text.secondary"),
		K.spinner(clock, 12),
		K.text(11, "$text.secondary", "1 running"),
		ui.div { shrink = 0, w = 6, h = 6, rounded = "$radius.full", bg = "$danger" },
	}
	return ui.column {
		w = WIDTH,
		shrink = 0,
		gap = K.sp(4),
		card,
		ui.row { pill },
		K.card {
			h = 24,
			px = K.sp(8),
			justify = "center",
			K.text(11, "$text.tertiary", "Message"),
		},
	}
end

return { period = 5.4, rest = 2.0, build = build }
