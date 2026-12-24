local K = require("@app/screens/shell/whats_new_visuals/kit")

-- The Workspace card's Threads / Activity switch: the card widens and the
-- log already there shows at rest; then the tests run and pass, the thread
-- finishes, and it rejoins its lead's lane as "got back from".
local SWITCH_AT, TESTS_AT, PASS_AT, DONE_AT, BACK_AT = 0.8, 2.0, 2.9, 3.6, 4.3
local NARROW, WIDE, SEG = 206, 316, 46
local HEAD, ROW, GROUP, BODY = 22, 18, 16, 106
local X0, LANE, TEXT_L, R = 6, 12, 28, 3
local LEAD, THREAD = "Claude", "Usage page"
-- The marks' 3x3 patterns and inks, a lane each, as the Workspace card's Activity drew them.
local PATTERNS = { { 1, 1, 1, 0, 1, 0, 1, 0, 1 }, { 1, 0, 1, 1, 1, 1, 0, 0, 0 } }
local INKS = { "#3b82f6", "#8b5cf6" }

local function cy(y: number): number
	return y + ROW / 2
end
local function lx(lane: number): number
	return X0 + LANE * lane
end

local R1, R2, R3, R4, R5 = GROUP, GROUP + ROW, GROUP + 2 * ROW, GROUP + 3 * ROW, GROUP + 4 * ROW

local function mark(lane: number): Node
	local out = { '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">' }
	for i, on in PATTERNS[lane + 1] do
		if on == 1 then
			local c, r = (i - 1) % 3, (i - 1) // 3
			table.insert(out, string.format('<rect x="%g" y="%g" width="3" height="3" rx=".5" fill="%s"/>', 2 + c * 4.5, 2 + r * 4.5, INKS[lane + 1]))
		end
	end
	table.insert(out, "</svg>")
	return ui.svg { shrink = 0, w = 10, h = 10, src = "code:" .. table.concat(out) }
end

-- Scales the colour's own alpha: a theme ink arrives as #rrggbbaa.
local function hex_alpha(color: string, a: number): string
	local rgb = string.sub(color, 1, 7)
	local own = if #color == 9 then (tonumber(string.sub(color, 8, 9), 16) or 255) / 255 else 1
	return rgb .. string.format("%02x", math.clamp(math.floor(own * a * 255 + 0.5), 0, 255))
end

local function chip(icon: string, label: string): Node
	return ui.row {
		shrink = 0,
		h = 14,
		px = K.raw(4),
		gap = K.raw(3),
		items = "center",
		rounded = K.r(4),
		bg = "$zeron.whats_new.wash_10",
		K.glyph(icon :: any, 9, "$text.secondary"),
		K.text(9, "$text.primary", label),
	}
end

local function badge(text: string, shown: () -> number): Node
	return ui.row {
		shrink = 0,
		h = 13,
		px = K.raw(5),
		items = "center",
		rounded = K.r(4),
		bg = "$zeron.tone.success.wash",
		opacity = shown,
		K.text(8.5, "$zeron.tone.success.ink", text),
	}
end

local function who(name: string, lane: number): Node
	return ui.row {
		shrink = 0,
		gap = K.raw(3),
		items = "center",
		mark(lane),
		ui.text { name, text_size = K.raw(9.5), weight = "$font.weight.medium", color = "$text.primary", wrap = false, shrink = 0 },
	}
end

local function row(y: number, time: string, shown: () -> number, ...: Node): Node
	-- A vararg in the middle of a table constructor keeps only its first value.
	local props: { [any]: any } = {
		absolute = true,
		left = TEXT_L,
		right = 0,
		top = y,
		h = ROW,
		gap = K.raw(4),
		items = "center",
		opacity = shown,
		y = function(): number
			return 4 * (1 - shown())
		end,
		...,
	}
	table.insert(props, ui.div { grow = 1 })
	table.insert(props, K.mono(8.5, "$text.tertiary", time))
	return ui.row(props)
end

local function build(clock: K.Clock): Node
	local function t(): number
		return clock.t()
	end
	local function one(): number
		return 1
	end
	local function knob(): number
		return K.ramp(t(), SWITCH_AT, 180, K.EASE_OUT)
	end
	local function wide(): number
		return K.ramp(t(), SWITCH_AT, 260, K.EASE_OUT_QUINT)
	end
	local function threads(): number
		return 1 - K.ramp(t(), SWITCH_AT, 90, K.EASE_IN)
	end
	local function log(): number
		return K.ramp(t(), SWITCH_AT + 0.1, 140, K.EASE_OUT)
	end
	local function arrives(at: number): () -> number
		return function(): number
			return K.ramp(t(), at, 240, K.EASE_OUT)
		end
	end
	local function working(): boolean
		local now = t()
		return now < DONE_AT or (now >= TESTS_AT and now < PASS_AT)
	end

	local segmented = ui.div {
		relative = true,
		shrink = 0,
		w = 2 * SEG,
		h = 18,
		rounded = K.r(6),
		bg = "$zeron.whats_new.wash_06",
		ui.div {
			absolute = true,
			top = 2,
			w = SEG - 4,
			h = 14,
			rounded = K.r(4),
			bg = "$zeron.whats_new.raised",
			left = function(): number
				return K.lerp(2, SEG + 2, knob())
			end,
		},
		ui.row {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			ui.row { w = SEG, items = "center", justify = "center", K.text(9, "$text.primary", "Threads") },
			ui.row { w = SEG, items = "center", justify = "center", K.text(9, "$text.primary", "Activity") },
		},
	}

	local head = ui.row {
		shrink = 0,
		w_full = true,
		h = HEAD,
		gap = K.sp(8),
		items = "center",
		segmented,
		ui.div { min_w = 0, overflow = "hidden", opacity = wide, K.text(9.5, "$text.tertiary", "Ship the shop") },
		ui.div { grow = 1 },
		K.text(9, function(): string
			return if working() and log() > 0 then "$text.secondary" else "$text.tertiary"
		end, function(): string
			local now = t()
			if now < SWITCH_AT then
				return "1 running"
			elseif working() then
				return "Working"
			end
			return if now >= BACK_AT then "5 events" else "4 events"
		end),
	}

	local threads_body = ui.column {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		opacity = threads,
		ui.row { h = ROW, gap = K.raw(6), items = "center", K.spinner(clock, 11), K.clip(9.5, "$text.primary", THREAD) },
		ui.row { h = ROW, gap = K.raw(6), items = "center", K.glyph("lucide-check", 11, "$zeron.whats_new.done"), K.clip(9.5, "$text.primary", "Search results") },
	}

	local rail = ui.canvas {
		absolute = true,
		left = 0,
		top = 0,
		w = TEXT_L - 4,
		h = BODY,
		draw = function(c)
			local now = t()
			local head_ink = (ui.theme.get("info") :: any) :: string
			local link = hex_alpha(head_ink, 0.8)
			local function wire(path: any, at: number?)
				local p = if at then K.ramp(now, at, 360, K.EASE_OUT) else 1
				if p > 0 then
					c:stroke(path, link, 1.2, { cap = "round", draw = p })
				end
			end
			local function straight(y0: number, y1: number): any
				return ui.path():move(lx(0), cy(y0) + R + 1):line(lx(0), cy(y1) - R - 1)
			end
			local a, b = cy(R2), cy(R3)
			wire(straight(R1, R2))
			wire(ui.path():move(lx(0), a + R + 1):cubic(lx(0), a + 9, lx(1), b - 9, lx(1), b - R - 1))
			wire(straight(R2, R4), TESTS_AT)
			wire(straight(R4, R5), BACK_AT)
			local m0, m1 = cy(R3), cy(R5)
			wire(ui.path():move(lx(1), m0 + R + 1):line(lx(1), m1 - 14):cubic(lx(1), m1 - 6, lx(0), m1 - 10, lx(0), m1 - R - 1), BACK_AT)
			local function dot(lane: number, y: number, at: number?, last: boolean)
				local grown = if at then K.ramp(now, at + 0.2, 160, K.EASE_OUT) else 1
				if grown > 0 then
					c:circle(lx(lane), cy(y), (R - 0.5) * (0.3 + 0.7 * grown), hex_alpha(if last then head_ink else link, grown))
				end
			end
			dot(0, R1, nil, false)
			dot(0, R2, nil, false)
			dot(1, R3, nil, now < TESTS_AT)
			dot(0, R4, TESTS_AT, now < BACK_AT)
			dot(0, R5, BACK_AT, true)
		end,
	}

	local function pulse(lane: number, y: number, live: () -> boolean): Node
		local function frac(): number
			return (clock.ms() / 1400) % 1
		end
		return ui.div {
			absolute = true,
			left = lx(lane) - R,
			top = cy(y) - R,
			w = R * 2,
			h = R * 2,
			rounded = "$radius.full",
			bg = "$info",
			scale = function(): number
				return 1 + 1.6 * frac()
			end,
			opacity = function(): number
				return if live() and not clock.reduced() then 0.35 * (1 - frac()) else 0
			end,
		}
	end

	local log_body = ui.div {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		opacity = log,
		rail,
		pulse(1, R3, function(): boolean
			return t() < TESTS_AT
		end),
		pulse(0, R4, function(): boolean
			return t() >= TESTS_AT and t() < PASS_AT
		end),
		ui.row { absolute = true, left = TEXT_L, top = 0, h = GROUP, items = "center", K.text(9, "$text.tertiary", "Fix the login form") },
		row(R1, "10:41", one, who(LEAD, 0), K.text(9.5, "$text.secondary", "edited"), chip("document", "login.tsx"), K.text(9, "$text.secondary", "+12 \u{2212}3")),
		row(R2, "10:42", one, who(LEAD, 0), K.text(9.5, "$text.secondary", "started a thread"), chip("chat-round-line", THREAD)),
		row(R3, "10:42", one, who(THREAD, 1), K.text(9.5, "$text.secondary", function(): string
			return if t() >= DONE_AT then "finished" else "is working"
		end)),
		row(R4, "10:44", arrives(TESTS_AT), who(LEAD, 0), K.text(9.5, "$text.secondary", "ran the tests"), badge("passed", function(): number
			return K.ramp(t(), PASS_AT, 160, K.EASE_OUT)
		end)),
		row(R5, "10:47", arrives(BACK_AT), who(LEAD, 0), K.text(9.5, "$text.secondary", `got back from {THREAD}`)),
	}

	return K.card {
		shrink = 0,
		p = K.sp(8),
		gap = K.sp(6),
		overflow = "hidden",
		w = function(): number
			return K.lerp(NARROW, WIDE, wide())
		end,
		head,
		ui.div { shrink = 0, w_full = true, h = 1, bg = "$zeron.divider.line" },
		ui.div {
			relative = true,
			shrink = 0,
			w_full = true,
			h = BODY,
			threads_body,
			log_body,
		},
	}
end

return { period = 6.8, rest = 5.2, build = build }
