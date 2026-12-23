-- A pinned tab's face, an icon alone: its agent's mark, on a panel ringed in that agent's colour while its chat shows, and its state a dot at the mark's corner.

local look = require("@self/look")
local mark = require("@self/mark")
local motion = require("@self/motion")
local palettes = require("@self/palettes")
local status = require("@self/status")

local M = {}

M.W, M.H, M.RADIUS = 31, 30, "$zeron.corner.10"
M.MARK = 16
local RIM = 3
local MARK_X, MARK_Y = 7.5, 7
-- (The dot's middle on the mark, and how much of the mark goes round it: what's under the tile shows through.)
local DOT, DOT_X, DOT_Y, DOT_CUT = 6, 14, 2, 4.6
local PULSE = 1500

ui.theme.tokens {
	zeron = {
		pin_tile = {
			hover_light = "#ffffffa8",
			hover_dark = "#ffffff26",
			lifted_light = "#ffffff",
			lifted_dark = "mix({zeron.pin_tile.base_dark}, {text.primary}, 0.2)",
			base_light = "#ffffff",
			base_dark = "mix({zeron.window}, {accent}, 0.16)",
			rim_light = "#3b3b3e",
			rim_dark = "#74737c",
			on_ink = "#ffffff",
			panel_light = "#000000",
			panel_dark = "#08080a",
		},
	},
}

local HUES: { [string]: string } = { claude = "#e07a53", pi = "#4d9abf", muse = "#0081fb", nvidia = "#74b71b", cohere = "#ff7759" }
local WHEEL = { "#f0593f", "#ef6a55", "#4d8df6", "#4d8df6", "#4fb48b", "#e2b93f", "#f0593f" }
local WHEEL_AT = { 0, 60 / 360, 125 / 360, 235 / 360, 275 / 360, 325 / 360, 1 }
-- (Drawn for a dark ground, though not in one ink.)
local ON_DARK: { [string]: boolean } = { opencode = true, moondream = true }

local CUT = ui.layer_shader([[
fn layer(input: LayerInput) -> vec4<f32> {
	let cut = input.params[0];
	let kept = select(clamp((length(input.p - cut.xy) - cut.z) * input.scale + 0.5, 0.0, 1.0), 1.0, cut.z < 0.5);
	return vec4<f32>(input.color.rgb, input.color.a * kept);
}]])

local function light(): boolean
	local kind = ui.theme.kind()
	return kind == "light" or kind == "high-contrast-light"
end
local function token(name: string): string
	return `zeron.pin_tile.{name}_{if light() then "light" else "dark"}`
end
function M.hover(): string
	return `${token("hover")}`
end
function M.base(): string
	return `${token("base")}`
end

function M.lifted(): string
	return `${token("lifted")}`
end

-- An agent's own colour, "wheel" for one of many, "ink" for a mark drawn in one ink.
local function tint(agent: string?): string
	if not agent then
		return ui.theme.get("accent") :: string
	elseif agent == "antigravity" then
		return "wheel"
	elseif HUES[agent] then
		return HUES[agent]
	end
	local _, one_ink = mark.glyph(agent)
	return if one_ink or ON_DARK[agent] then "ink" else ui.theme.get("accent") :: string
end

export type Props = {
	id: string,
	mark: Node,
	agent: () -> string?,
	state: () -> status.Kind?,
	lit: () -> boolean,
	hovered: () -> boolean,
}

local function box(props: { [any]: any }, inset: number): Node
	props.absolute = true
	props.left, props.right, props.top, props.bottom = inset, inset, inset, inset
	return ui.div(props)
end

function M.Tile(props: Props): Node
	local hue = ui.computed(function(): string
		return tint(props.agent())
	end)
	local function mixed(name: string, share_light: number, share_dark: number): () -> any
		return function(): any
			local own = hue:get()
			if own == "ink" then
				return `${token(name)}`
			end
			local base = ui.theme.get(token("base")) :: string
			return ui.raw(if own == "wheel" then base else palettes.mix(base, own, if light() then share_light else share_dark), "in its agent's own colour")
		end
	end
	local function wheel(inset: number, over: number): Node
		return ui.show(function(): boolean
			return hue:get() == "wheel"
		end, box({
			ui.canvas {
				absolute = true,
				left = -inset,
				top = -inset,
				w = M.W,
				h = M.H,
				draw = function(c: any, w: number, h: number)
					c:rect(0, 0, w, h, ui.conic(w / 2, h / 2, WHEEL, { angle = -90, offsets = WHEEL_AT }))
				end,
			},
			box({ bg = M.base, opacity = over }, 0),
		}, 0))
	end
	return box({
		ui.show(function(): boolean
			return props.hovered() and not props.lit()
		end, box({ rounded = M.RADIUS, bg = M.hover }, 0)),
		ui.show(props.lit, box({
			id = `{props.id}-lit`,
			rounded = M.RADIUS,
			overflow = "hidden",
			bg = mixed("rim", 0.56, 0.78),
			wheel(0, 0.22),
			box({
				rounded = look.corner(function(): any
					return ui.raw(7.5, "the panel's corner, inside its rim")
				end),
				overflow = "hidden",
				bg = mixed("panel", 0.15, 0.14),
				wheel(RIM, 0.82),
			}, RIM),
		}, 0)),
		ui.div {
			absolute = true,
			left = ui.raw(MARK_X, "the mark in its tile's middle"),
			top = MARK_Y,
			w = M.MARK,
			h = M.MARK,
			items = "center",
			justify = "center",
			color = function(): string
				return if props.lit() and hue:get() == "ink" then "$zeron.pin_tile.on_ink" else "$text.primary"
			end,
			layer_shader = CUT,
			layer_params = function(): any
				return { { DOT_X, DOT_Y, if props.state() then DOT_CUT else 0, 0 } }
			end,
			props.mark,
		},
		ui.presence(function(): string
			return props.state() or ""
		end, function(key: string): Node
			if key == "" then
				return ui.div {}
			end
			local kind = key :: status.Kind
			local dot: { [any]: any } = {
				id = `{props.id}-state`,
				label = status.KINDS[kind].long,
				w = DOT,
				h = DOT,
				rounded = "$radius.full",
				bg = `$zeron.status.dot.{kind}`,
			}
			if not status.KINDS[kind].pulse then
				return ui.div(dot)
			end
			return status.looping(dot, function(el)
				return anime.animate(el, { opacity = { 1, 0.3 }, duration = PULSE / 2, alternate = true, loop = true, ease = "inOutSine" })
			end, PULSE)
		end, {
			absolute = true,
			left = ui.raw(MARK_X + DOT_X - DOT / 2, "the dot at the mark's corner"),
			top = MARK_Y + DOT_Y - DOT / 2,
			w = DOT,
			h = DOT,
			enter = motion.transition { opacity = { 0, 1 }, scale = { 0.4, 1 }, duration = 200, ease = motion.EASE },
			exit = motion.transition { opacity = 0, scale = 0.4, duration = 160 },
		}),
	}, 0)
end

return M
