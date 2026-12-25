local K = require("@app/screens/shell/whats_new_visuals/kit")

-- The agent's page on a card in its reply: the person hides it, the row goes on
-- saying each step, then they open the page in the panel.
local WIDTH, HEIGHT, PAGE_W, PAGE_H, BAR = 416, 158, 188, 74, 22
local PANEL_W = PAGE_W + 1
local FOLD_MS, FADE_MS, GLIDE_MS = 260, 140, 450
local HIDE_AT, OPEN_AT, END_AT = 2.9, 5.1, 7.9

-- What the agent does, and the page each step leaves behind.
type Step = { at: number, label: string, x: number?, y: number? }
local STEPS: { Step } = {
	{ at = 0, label = "Reading the page" },
	{ at = 0.55, label = "Clicking \u{201c}Ceramic mug\u{201d}", x = 156, y = 42 },
	{ at = 3.4, label = "Clicking \u{201c}Add to cart\u{201d}", x = 126, y = 57 },
	{ at = 5.9, label = "Clicking \u{201c}Cart\u{201d}", x = 157, y = 13 },
}
local PRESS, TURN = 0.55, 0.85
local PRODUCT_AT, ADDED_AT, CART_AT = STEPS[2].at + TURN, STEPS[3].at + TURN, STEPS[4].at + TURN

local WHY = "the shop's own page, light in either theme as a site is"
local PAPER, INK, SOFT, LINE = ui.raw("#faf9f5", WHY), ui.raw("#222226", WHY), ui.raw("#6c6b66", WHY), ui.raw("#e6e4dc", WHY)
local WHITE, MUG, TOTE, SHIRT = ui.raw("#ffffff", WHY), ui.raw("#d8d1e6", WHY), ui.raw("#e6d9c4", WHY), ui.raw("#cbd6cd", WHY)

-- (ds/control_card's own two glyphs.)
local PANEL = [==[<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75"><rect x="3" y="4" width="18" height="16" rx="3.5"/><path d="M15 4v16"/></svg>]==]
local TO_CHAT = [==[<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12v3a3 3 0 0 1-3 3H9l-4 3v-3.4A3 3 0 0 1 4 15V8a3 3 0 0 1 3-3h4"/><path d="M20 4l-5 5m0-4v4h4"/></svg>]==]
local POINTER = [==[<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18"><path d="M3 1.5v13l3.4-3.1 2.2 4.9 2.3-1-2.2-4.8h4.6z" fill="#111" stroke="#fff" stroke-width="1.2" stroke-linejoin="round"/></svg>]==]

local function agent_cursor(): string
	return `code:<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M5.06 3.64l13.6 6.53c.83.4.76 1.6-.11 1.9l-5.32 1.78a1 1 0 0 0-.63.62l-1.8 5.34c-.29.87-1.49.94-1.89.11L2.4 6.3c-.62-1.3.72-2.63 2.02-2.01z" fill="{ui.theme.get("accent")}" stroke="#fff" stroke-width="1.4" stroke-linejoin="round"/></svg>`
end

local function code(svg: string): Node
	return ui.svg { code = svg, w = 11, h = 11, shrink = 0, tint = "currentColor", aria_hidden = true }
end

local function build(clock: K.Clock): Node
	local t = clock.t
	local function step(): number
		local n = 1
		for i, s in STEPS do
			if t() >= s.at then
				n = i
			end
		end
		return n
	end
	local function doing(): string
		return STEPS[step()].label
	end
	local function count(): string
		local n = step() - 1
		return if n == 0 then "" elseif n == 1 then "1 step" else `{n} steps`
	end
	local function hidden(): boolean
		return t() >= HIDE_AT
	end
	local function opened(): boolean
		return t() >= OPEN_AT
	end
	local function folded(): number
		return K.ramp(t(), HIDE_AT, FOLD_MS, K.EASE_CONTROL)
	end
	local function panel(): number
		return K.ramp(t(), OPEN_AT, FOLD_MS, K.EASE_CONTROL)
	end
	local function after(at: number): () -> number
		return function(): number
			return if t() >= at then 1 else 0
		end
	end
	local function until_(from: number, to: number): () -> number
		return function(): number
			return if t() >= from and t() < to then 1 else 0
		end
	end

	-- The page

	local function plate(opacity: () -> number, ...: Node): Node
		return ui.div { absolute = true, left = 0, right = 0, top = 18, bottom = 0, opacity = opacity, ... }
	end
	local function at(x: number, y: number, node: Node): Node
		return ui.div { absolute = true, left = x, top = y, node }
	end
	local function tile(x: number, color: any, name: string, price: string): Node
		return at(x, 6, ui.column {
			w = 52,
			rounded = K.r(4),
			border = 1,
			border_color = LINE,
			bg = WHITE,
			overflow = "hidden",
			ui.div { w_full = true, h = 26, bg = color },
			ui.column { px = K.sp(4), py = K.raw(3), K.text(6.5, INK, name), K.text(6, SOFT, price) },
		})
	end
	local function dark(words: string, w: number): Node
		return ui.row { w = w, h = 15, items = "center", justify = "center", rounded = K.r(4), bg = INK, K.text(7.5, WHITE, words) }
	end
	local function shop(): Node
		local cart = ui.row {
			h = 12,
			px = K.raw(5),
			gap = K.raw(3),
			items = "center",
			rounded = "$radius.full",
			border = 1,
			border_color = LINE,
			K.text(7, INK, "Cart"),
			ui.show(function(): boolean
				return t() >= ADDED_AT
			end, ui.row { h = 8, px = K.raw(3), items = "center", rounded = "$radius.full", bg = INK, K.text(6, WHITE, "3") }),
		}
		return ui.div {
			absolute = true,
			left = 0,
			top = 0,
			w = PAGE_W,
			bottom = 0,
			bg = PAPER,
			ui.row {
				h = 18,
				px = K.sp(8),
				items = "center",
				border_sides = { 0, 0, 1, 0 },
				border_color = LINE,
				ui.text { "Shop", text_size = K.raw(9), weight = "$font.weight.bold", color = INK, grow = 1 },
				cart,
			},
			plate(until_(0, PRODUCT_AT), tile(8, TOTE, "Canvas tote", "$24.00"), tile(68, SHIRT, "Linen shirt", "$58.00"), tile(128, MUG, "Ceramic mug", "$18.00")),
			plate(
				until_(PRODUCT_AT, CART_AT),
				at(8, 6, ui.div { w = 74, h = 44, rounded = K.r(6), bg = MUG }),
				at(92, 6, ui.text { "Ceramic mug", text_size = K.raw(9.5), weight = "$font.weight.bold", color = INK, wrap = false }),
				at(92, 19, K.text(7, SOFT, "3 \u{d7} $18.00")),
				at(92, 32, dark("Add to cart", 76))
			),
			plate(
				after(CART_AT),
				at(8, 5, ui.text { "Your cart", text_size = K.raw(9.5), weight = "$font.weight.bold", color = INK, wrap = false }),
				at(8, 21, ui.div { w = 22, h = 22, rounded = K.r(4), bg = MUG }),
				at(36, 22, K.text(7.5, INK, "Ceramic mug")),
				at(36, 32, K.text(7, SOFT, "3 \u{d7} $18.00")),
				ui.div { absolute = true, right = 8, top = 26, K.text(8, INK, "$54.00") },
				ui.div { absolute = true, left = 8, right = 8, top = 49, h = 1, bg = LINE },
				at(8, 54, ui.text { "Total", text_size = K.raw(8.5), weight = "$font.weight.bold", color = INK, wrap = false }),
				ui.div { absolute = true, right = 8, top = 54, ui.text { "$54.00", text_size = K.raw(8.5), weight = "$font.weight.bold", color = INK, wrap = false } }
			),
		}
	end

	local function cursor_at(axis: "x" | "y"): number
		local v = if axis == "x" then 96 else 60
		for _, s in STEPS do
			local to = (s :: any)[axis]
			if to then
				v = K.lerp(v, to, K.ramp(t(), s.at, GLIDE_MS, K.EASE_CONTROL))
			end
		end
		return v
	end
	-- A click's ring where the cursor's tip is.
	local function press(): number
		for _, s in STEPS do
			if s.x and t() >= s.at + PRESS and t() < s.at + PRESS + 0.6 then
				return K.ramp(t(), s.at + PRESS, 600, K.EASE_CONTROL)
			end
		end
		return 0
	end
	local function screen(props: { [any]: any }): Node
		props.relative = true
		props.w = PAGE_W
		props.shrink = 0
		props.overflow = "hidden"
		table.insert(props, shop())
		table.insert(props, ui.div {
			absolute = true,
			w = 20,
			h = 20,
			rounded = "$radius.full",
			border = 1.5,
			border_color = "$accent",
			left = function(): number
				return cursor_at("x") - 10
			end,
			top = function(): number
				return cursor_at("y") - 10
			end,
			scale = function(): number
				return 0.3 + 1.2 * press()
			end,
			opacity = function(): number
				local p = press()
				return if p > 0 then 1 - p else 0
			end,
		})
		table.insert(props, ui.svg {
			absolute = true,
			w = 16,
			h = 16,
			src = agent_cursor,
			left = function(): number
				return cursor_at("x") - 3.5
			end,
			top = function(): number
				return cursor_at("y") - 2.5
			end,
		})
		table.insert(props, ui.div { absolute = true, left = 0, right = 0, top = 0, bottom = 0, border = 1.5, border_color = "$accent", opacity = 0.75 })
		return ui.div(props)
	end

	-- The step the agent is at, a mark for each so far, and the person's ways in.
	local function bar(): Node
		local marks: { [any]: any } = { absolute = true, left = 0, top = -1, h = 2, gap = K.raw(2) }
		for i, s in STEPS do
			table.insert(marks, ui.div {
				w = 12,
				h = 2,
				shrink = 0,
				rounded = "$radius.full",
				bg = "$accent",
				opacity = function(): number
					if t() < s.at then
						return 0
					elseif step() > i or clock.reduced() then
						return 1
					end
					return 0.625 + 0.375 * math.cos(clock.ms() / 1100 * math.pi)
				end,
			})
		end
		return ui.row {
			relative = true,
			w_full = true,
			h = BAR,
			shrink = 0,
			px = K.sp(6),
			gap = K.raw(5),
			items = "center",
			ui.row(marks),
			K.glyph("computer-cursor", 9, "$accent"),
			K.clip(8.5, "$text.primary", doing),
			ui.row { h = 14, px = K.raw(5), shrink = 0, items = "center", rounded = K.r(4), border = 1, border_color = "$border", K.text(7.5, "$text.primary", "Take over") },
			K.glyph("stop", 8, "$text.secondary"),
		}
	end

	-- The person's own pointer comes for one button, presses it and goes.
	local function pointer(from: { number }, to: { number }, press_at: number): Node
		local function along(): number
			return K.ramp(t(), press_at - 0.85, 600, K.EASE_IN_OUT)
		end
		return ui.svg {
			absolute = true,
			w = 13,
			h = 13,
			src = `code:{POINTER}`,
			left = function(): number
				return K.lerp(from[1], to[1], along())
			end,
			top = function(): number
				return K.lerp(from[2], to[2], along())
			end,
			scale = function(): number
				return 1 - 0.18 * K.ramp(t(), press_at - 0.1, 90, K.EASE_OUT) * (1 - K.ramp(t(), press_at + 0.02, 120, K.EASE_OUT))
			end,
			opacity = function(): number
				return K.ramp(t(), press_at - 0.95, 140, K.EASE_OUT) * (1 - K.ramp(t(), press_at + 0.12, 140, K.EASE_OUT))
			end,
		}
	end

	local row = ui.row {
		w_full = true,
		h = 20,
		shrink = 0,
		gap = K.raw(5),
		items = "center",
		color = "$text.secondary",
		K.glyph("computer-cursor", 11, "$accent"),
		ui.text { "Browser", text_size = K.raw(10), weight = "$font.weight.medium", color = "$text.primary", wrap = false, shrink = 0 },
		K.clip(10, "$text.secondary", function(): string
			return if hidden() then doing() else "shop.example"
		end),
		K.text(9, "$text.tertiary", count),
		ui.show(opened, code(TO_CHAT), ui.row {
			shrink = 0,
			gap = K.sp(8),
			items = "center",
			ui.show(hidden, K.glyph("stop", 9, "$text.secondary")),
			code(PANEL),
			ui.div {
				shrink = 0,
				rotate = function(): number
					return 180 * (1 - folded())
				end,
				K.glyph("lucide-chevron-down", 11, "$text.secondary"),
			},
		}),
	}
	local card = ui.div {
		w = PAGE_W + 2,
		h = function(): number
			return (PAGE_H + BAR + 2) * (1 - folded())
		end,
		shrink = 0,
		overflow = "hidden",
		opacity = function(): number
			return 1 - K.ramp(t(), HIDE_AT, FADE_MS, K.EASE_OUT)
		end,
		ui.column {
			w = PAGE_W + 2,
			h = PAGE_H + BAR + 2,
			overflow = "hidden",
			rounded = K.raw(9),
			border = 1,
			border_color = "$border",
			bg = "$zeron.whats_new.panel",
			screen { h = PAGE_H },
			bar(),
		},
	}
	local chat = ui.column {
		absolute = true,
		left = 0,
		top = 0,
		bottom = 0,
		w = function(): number
			return WIDTH - 2 - PANEL_W * panel()
		end,
		px = K.sp(10),
		pt = K.sp(8),
		gap = K.sp(4),
		ui.row {
			w_full = true,
			shrink = 0,
			justify = "end",
			ui.row { h = 18, px = K.sp(8), items = "center", rounded = K.raw(8), bg = "$zeron.whats_new.wash_08", K.text(9.5, "$text.primary", "Put 3 ceramic mugs in the cart") },
		},
		row,
		ui.show(function(): boolean
			return folded() < 1
		end, card),
	}
	local beside = ui.div {
		absolute = true,
		top = 0,
		bottom = 0,
		right = 0,
		w = function(): number
			return PANEL_W * panel()
		end,
		overflow = "hidden",
		ui.show(opened, ui.column {
			absolute = true,
			left = 0,
			top = 0,
			bottom = 0,
			w = PANEL_W,
			border_sides = { 0, 0, 0, 1 },
			border_color = "$border",
			bg = "$zeron.whats_new.panel",
			ui.row {
				h = 22,
				shrink = 0,
				px = K.sp(6),
				gap = K.sp(6),
				items = "center",
				color = "$text.secondary",
				ui.row { h = 15, px = K.sp(6), gap = K.sp(4), shrink = 0, items = "center", rounded = K.r(4), bg = "$zeron.whats_new.accent_wash", K.glyph("computer-cursor", 8, "$accent"), K.text(8.5, "$text.primary", "Shop") },
				ui.row {
					h = 15,
					px = K.sp(6),
					grow = 1,
					min_w = 0,
					items = "center",
					rounded = K.r(4),
					bg = "$zeron.whats_new.wash_06",
					K.clip(8, "$text.secondary", function(): string
						return if t() >= CART_AT then "shop.example/cart" else "shop.example/mug"
					end),
				},
				code(TO_CHAT),
			},
			screen { grow = 1, min_h = 0 },
			bar(),
		}),
	}
	return ui.div(K.surface {
		relative = true,
		w = WIDTH,
		h = HEIGHT,
		shrink = 0,
		overflow = "hidden",
		chat,
		beside,
		pointer({ 330, 112 }, { WIDTH - 20, 40 }, HIDE_AT),
		pointer({ 330, 118 }, { WIDTH - 39, 40 }, OPEN_AT),
	})
end

return { period = END_AT, rest = 1.0, build = build }
