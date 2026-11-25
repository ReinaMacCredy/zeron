local ds = require("@ds")
local motion = require("@ds/motion")
local SessionRow = require("@ds/session_row")

local M = {}

local EASE_OUT = motion.EASE_OUT
local ENTER_MS, GROW_MS = 120, 160

local function lerp(a: number, b: number, t: number): number
	return a + (b - a) * t
end

local function follow(on: () -> boolean, ms: number, from: number): any
	local t = ui.use_state(from)
	local running: any = nil
	ui.effect(function()
		local to = if on() then 1 else 0
		if running then
			running:cancel()
		end
		running = anime.animate(t, motion.params({ value = to, duration = ms, ease = EASE_OUT }))
	end)
	return t
end

local function dark(): boolean
	return string.find(ui.theme.kind(), "dark", 1, true) ~= nil
end

local function card(pane: string, side: string, layer: any, grow: any, lit: any, enter: any): Node
	local function width(): number
		return lerp(120, lerp(160, 200, lit:get()), grow:get())
	end
	local inset = function(): number
		return ui.raw(lerp(-width() - 30, 12, enter:get()), "gpui's split card sliding in from its edge")
	end
	return ui.column {
		id = `split-card-{pane}-{side}`,
		absolute = true,
		left = if side == "left" then inset else nil,
		right = if side == "right" then inset else nil,
		top = function(): number
			return ui.raw(lerp(22, 18, grow:get()), "gpui's split card")
		end,
		w = function(): number
			return ui.raw(width(), "gpui's split card")
		end,
		h = function(): number
			local h = layer.height or 0
			return ui.raw(lerp(math.clamp(h * 0.42, 160, 320), math.max(h - 36, 160), grow:get()), "gpui's split card")
		end,
		rounded = ui.raw(16, "gpui's split card"),
		bg = function(): string
			return ui.raw(if dark() then "#050505" else "#ffffff", "gpui's split card: Helium's black on dark, white on light")
		end,
		border = 1,
		border_color = function(): string
			return ui.raw(if dark() then "#ffffff12" else "#0000000d", "gpui's split card ring")
		end,
		shadow = "$shadow.lg",
		items = "center",
		justify = "center",
		gap = ui.raw(6, "gpui's split card"),
		pointer_events = "none",
		color = motion.tween(ui.computed(function(): boolean
			return lit:get() > 0.5
		end), { from = "$text.secondary", to = "$text.primary", duration = GROW_MS, ease = EASE_OUT }),
		ui.div {
			absolute = true,
			left = 5,
			right = 5,
			top = 5,
			bottom = 5,
			rounded = ui.raw(12, "gpui's split card's rule"),
			border = 1,
			border_dash = { 2, 1 },
			border_color = function(): string
				return ui.raw(if dark() then "#ffffff29" else "#00000024", "gpui's split card rule")
			end,
		},
		ds.Icon { name = "split-columns", size = 16 },
		ui.text {
			ui.t(if side == "left" then "shell.split.add_left" else "shell.split.add_right"),
			text_size = ui.raw(11, "gpui's split card label"),
			weight = "$font.weight.medium",
			wrap = false,
		},
	}
end

export type Props = {
	pane: string,
	shown: () -> boolean,
	tall: () -> boolean,
	hot: () -> string?,
	inert: () -> boolean,
	bottom: () -> any,
}

function M.Cards(props: Props): Node
	local layer = ui.ref()
	local enter = follow(props.shown, ENTER_MS, 0)
	local grow = follow(props.tall, GROW_MS, if props.tall() then 1 else 0)
	local left = follow(function(): boolean
		return props.hot() == "left"
	end, GROW_MS, 0)
	local right = follow(function(): boolean
		return props.hot() == "right"
	end, GROW_MS, 0)
	return ui.div {
		ref = layer,
		id = `split-cards-{props.pane}`,
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = props.bottom,
		overflow = "hidden",
		rounded = "$zeron.inset.radius",
		opacity = function(): number
			return if props.inert() then 0.3 else 1
		end,
		pointer_events = "none",
		card(props.pane, "left", layer, grow, left, enter),
		card(props.pane, "right", layer, grow, right, enter),
	}
end

export type HalvesProps = {
	pane: string,
	shown: () -> boolean,
	hot: () -> string,
	chat: any,
}

local FACE_MS = 200

local function face(on: () -> boolean, props: { [any]: any }): Node
	props.items = "center"
	props.gap = "$space.2"
	props.px = "$space.3"
	props.py = "$space.2"
	props.rounded = "$radius.md"
	props.text_size = "$font.size.sm"
	props.weight = "$font.weight.medium"
	return ui.row {
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		items = "center",
		justify = "center",
		opacity = motion.tween(ui.computed(function(): number
			return if on() then 1 else 0
		end), { duration = FACE_MS, ease = EASE_OUT }),
		ui.row(props),
	}
end

local function half(props: HalvesProps, side: string): Node
	local function mine(): boolean
		return props.hot() == side
	end
	local function other(): boolean
		local hot = props.hot()
		return hot ~= "" and hot ~= side
	end
	local function idle(): boolean
		return props.hot() == ""
	end
	return ui.column {
		id = `split-half-{props.pane}-{side}`,
		absolute = true,
		left = if side == "left" then 8 else "50%",
		right = if side == "right" then 8 else "50%",
		ml = if side == "right" then "$space.1" else nil,
		mr = if side == "left" then "$space.1" else nil,
		top = 8,
		bottom = 8,
		items = "center",
		justify = "center",
		rounded = "$zeron.inset.radius",
		pointer_events = "none",
		border = function(): number
			return if mine() then 2 else 1
		end,
		border_dash = function(): any
			return if idle() then { 4, 3 } else nil
		end,
		border_color = function(): string
			return if mine() then "$zeron.inset.drop_edge" elseif other() then "$border.strong" else "$border"
		end,
		bg = function(): string
			return if mine() then "$zeron.inset.drop" elseif other() then "$hover" else "#00000000"
		end,
		face(idle, {
			color = "$text.secondary",
			ds.Icon { name = "split-columns", size = 14 },
			ui.text { ui.t(if side == "left" then "shell.split.left" else "shell.split.right"), wrap = false },
		}),
		face(mine, {
			color = "$text.primary",
			SessionRow.mark(function(): any
				return { agent = props.chat:get().agent }
			end, function(): boolean
				return true
			end),
			ds.FadeText {
				function(): string
					return props.chat:get().title
				end,
				min_w = 0,
				max_w = 280,
			},
		}),
		face(other, {
			color = "$text.primary",
			bg = "$surface.raised",
			border = 1,
			border_color = "$border",
			ds.Icon { name = "plus", size = 14 },
			ui.text { ui.t("shell.palette.new_chat"), wrap = false },
		}),
	}
end

function M.Halves(props: HalvesProps): Node
	local enter = follow(props.shown, ENTER_MS, 0)
	return ui.div {
		id = `split-halves-{props.pane}`,
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		pointer_events = "none",
		bg = "$zeron.inset.dim",
		opacity = enter,
		hidden = function(): boolean
			return enter:get() <= 0 and not props.shown()
		end,
		half(props, "left"),
		half(props, "right"),
	}
end

return M
