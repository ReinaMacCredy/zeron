-- How the window's columns move: the sidebar folding away and back, a
-- session's panel opening and closing, and what rides with them (the
-- page's title in the strip, the title bar's island): 260 ms on
-- cubic-bezier(.2,.8,.2,1), as the shell's locked mockup moves (not crates/ui's
-- 180 ms). Each column keeps its content at full width while it moves (its
-- edge clips it), so nothing in it lays out again on the way; what comes or
-- goes with it stands where it is and only fades a little (`content`).
--
--   local motion = require("@ds/motion")
--   anime.animate(width, motion.column(from, to))     { value, duration, ease }
--   ui.tween(x, motion.sidebar)                        the sidebar's own move

local prefers = require("@self/prefers")

local M = {}

-- Reduce motion: the one place every animation asks. Zeron's setting, System,
-- On or Off (`M.reduce` on; `M.follow_system`, System, while it's off), and
-- then nothing travels: a move lands at once, a fade is a short crossfade,
-- and what a state change shows is right on the next frame. Tracked: read in
-- a binding or computed, it follows a change of either.
M.reduce = ui.persist("motion_reduce", false)
M.follow_system = ui.persist("motion_follow_system", true)
-- (gpui's "Pause animations in background": held still while the window hasn't the keys.)
M.pause_in_background = ui.persist("motion_pause_background", false)
-- Smooth scrolling (gpui's): a mouse wheel's notches glide in, or step at once
-- while it's off or motion is reduced. zgx's window does it
-- (`ui.window.smooth_scrolling`, nil on a zgx without it).
M.smooth_scrolling = ui.persist("smooth_scrolling", true)
function M.wheel_glides(): boolean
	return M.smooth_scrolling:get() and not (M.reduce:get() or (M.follow_system:get() and prefers.reduced_motion:get()))
end
local glides: any = (ui :: any).window.smooth_scrolling
if glides then
	ui.effect(function()
		local on = M.wheel_glides()
		if glides:peek() ~= on then
			glides:set(on)
		end
	end)
end
function M.reduced(): boolean
	return M.reduce:get() or (M.follow_system:get() and prefers.reduced_motion:get()) or (M.pause_in_background:get() and ui.window.active:get() == false)
end
function M.reduced_now(): boolean
	return M.reduce:peek() or (M.follow_system:peek() and prefers.reduced_motion:peek()) or (M.pause_in_background:peek() and ui.window.active:peek() == false)
end
function M.choice(): string
	return if M.reduce:get() then "on" elseif M.follow_system:get() then "system" else "off"
end
function M.choose(value: string)
	ui.batch(function()
		M.reduce:set(value == "on")
		M.follow_system:set(value == "system")
	end)
end
M.FADE = 120

function M.ms(ms: number): number
	return if M.reduced_now() then 0 else ms
end

local function landed(target: any, opts: { from: any?, to: any? }): any
	if opts.from == nil or opts.to == nil then
		return target
	end
	local function now(): any
		if type(target) == "function" then
			return target()
		elseif type(target) == "userdata" or type(target) == "table" then
			local ok, getter = pcall(function()
				return (target :: any).get
			end)
			if ok and type(getter) == "function" then
				return (target :: any):get()
			end
		end
		return target
	end
	if type(target) == "boolean" then
		return if target then opts.to else opts.from
	end
	return ui.computed(function(): any
		local v = now()
		if type(v) == "boolean" then
			return if v then opts.to else opts.from
		end
		return v
	end)
end

function M.tween(target: any, opts: TweenOptions): any
	return if M.reduced_now() then landed(target, opts :: any) else ui.tween(target, opts)
end

function M.spring(target: any, opts: SpringOptions): any
	return if M.reduced_now() then landed(target, opts :: any) else ui.spring(target, opts)
end

local MOVES = {
	x = true, y = true, translateX = true, translateY = true, translate_x = true, translate_y = true,
	scale = true, scaleX = true, scaleY = true, rotate = true, w = true, h = true, width = true,
	height = true, value = true, left = true, top = true, right = true, bottom = true,
}

function M.params<P>(params: P): P
	if not M.reduced_now() then
		return params
	end
	local out = table.clone(params :: any)
	local moves = false
	for k in params :: any do
		if MOVES[k] then
			moves = true
		end
	end
	out.duration = if moves then 0 else math.min((params :: any).duration or M.FADE, M.FADE)
	out.delay = 0
	return out :: P
end

function M.transition(spec: { [string]: any }?): { [string]: any }?
	if not spec or not M.reduced_now() then
		return spec
	end
	local out: { [string]: any } = {}
	for k, v in spec do
		if not MOVES[k] then
			out[k] = v
		end
	end
	out.duration = math.min(spec.duration or M.FADE, M.FADE)
	out.delay = nil
	return out
end

function M.layout(spec: { [string]: any }?): { [string]: any }?
	return if M.reduced_now() then nil else spec
end

M.EASE = "cubicBezier(.25,.1,.25,1)"
-- Zeron's EASE_OUT, and what a drag slides on (its TAB_SLIDE).
M.EASE_OUT = "cubicBezier(0,0,.58,1)"
M.DRAG_SLIDE = { duration = 150, ease = M.EASE_OUT } :: TweenOptions
-- cubic-bezier(x1, y1, x2, y2) at progress `x`, for what eases on a clock of its own.
function M.bezier(x: number, x1: number, y1: number, x2: number, y2: number): number
	local function bez(t: number, a: number, b: number): number
		local u = 1 - t
		return 3 * u * u * t * a + 3 * u * t * t * b + t * t * t
	end
	local t = x
	for _ = 1, 8 do
		local err = bez(t, x1, x2) - x
		if math.abs(err) < 1e-4 then
			break
		end
		local u = 1 - t
		local slope = 3 * u * u * x1 + 6 * u * t * (x2 - x1) + 3 * t * t * (1 - x2)
		if math.abs(slope) < 1e-6 then
			break
		end
		t = math.clamp(t - err / slope, 0, 1)
	end
	return bez(t, y1, y2)
end
-- A list's rows: what opens, shuts or takes a new place, all of it starting together.
M.LIST = { duration = 200, ease = "cubicBezier(.2,.8,.2,1)" } :: TweenOptions
-- The base, and the longest, in milliseconds; the sidebar's default width,
-- the distance the base covers.
M.BASE, M.LONGEST, M.SIDEBAR = 180, 240, 256

function M.duration(distance: number): number
	local scale = math.clamp(math.sqrt(math.abs(distance) / M.SIDEBAR), 1, M.LONGEST / M.BASE)
	return M.BASE * scale
end

M.PANEL_MS = 280
M.PANEL_EASE = "cubicBezier(.22, 1, .36, 1)"
function M.panel(to: number): TableParams
	return { value = to, duration = M.ms(M.PANEL_MS), ease = M.PANEL_EASE }
end

function M.settling(rate: number, ms: number): string
	local span = rate * ms / 1000
	local full = 1 - (1 + span) * math.exp(-span)
	local count = math.ceil(ms / 8)
	local points = table.create(count + 1)
	for i = 0, count do
		local t = span * i / count
		points[i + 1] = string.format("%.4f", (1 - (1 + t) * math.exp(-t)) / full)
	end
	return `linear({table.concat(points, ", ")})`
end
-- What moves with the sidebar: for `ui.tween`.
M.sidebar = { duration = 260, ease = M.settling(35, 260) } :: TweenOptions

-- A column's width from `from` to `to`, for `anime.animate` (its `value`
-- the width it goes to): at once, with motion reduced.
function M.column(_from: number, to: number): TableParams
	return { value = to, duration = M.ms(M.sidebar.duration), ease = M.sidebar.ease }
end

-- What a column holds as its edge sweeps over it (the panel's tabs, the
-- page under an expanded panel, a split's new pane): laid out once, at the
-- width it's going to (or, going, the width it rested at), it never
-- squeezes and never moves: the edge alone uncovers it and covers it
-- again. It only fades a little as it comes or goes, from `FADE_FLOOR` to
-- full in `FADE_MS` (Zeron's quick fade, `FADE_QUICK`, CSS `ease`; the
-- floor is its menus' entrance's, 0.3 + 0.7t), so it softens under the
-- edge instead of being cut by it alone.
M.FADE_FLOOR = 0.3
M.FADE_MS = 150
function M.content(on: boolean, at_once: boolean?, from_floor: boolean?): ElementParams
	local opacity = if on then 1 else M.FADE_FLOOR
	if at_once or M.reduced_now() then
		return { opacity = opacity, duration = 0 } :: any
	end
	local fade: { [string]: any } = { to = opacity, duration = M.FADE_MS, ease = M.EASE }
	if from_floor then
		fade.from = M.FADE_FLOOR
	end
	local params: { [string]: any } = { opacity = fade }
	if on then
		params.x = { from = M.SWEEP, to = 0, duration = M.PANEL_MS, ease = "linear" }
	end
	return params :: any
end
M.SWEEP = 0.01

M.NUDGE, M.BOUNCE_MS, M.BOUNCE_OUT = 5, 220, 0.32
M.SMOOTHSTEP = "cubicBezier(.3333,0,.6667,1)"
function M.bounce(toward: number): TableParams?
	if M.reduced_now() then
		return nil
	end
	return {
		value = {
			{ to = toward * M.NUDGE, duration = M.BOUNCE_MS * M.BOUNCE_OUT, ease = M.SMOOTHSTEP },
			{ to = 0, duration = M.BOUNCE_MS * (1 - M.BOUNCE_OUT), ease = M.SMOOTHSTEP },
		},
	} :: any
end

M.SNAPPY = { open = 250, close = 200, zoom = 200, ease = "out(4)" }

-- A hover's fade (Zeron's `HOVER_FADE`: 150 ms on Tailwind's ease,
-- cubic-bezier(0.4, 0, 0.2, 1)): what the pointer lights fades in at once
-- and out as it leaves, from wherever it stood. `hover()` is it for
-- `ui.tween`, at once with motion reduced.
local BOUNCE_MS, BOUNCE_OUT, BOUNCE_BY = 220, 0.32, 5
function M.edge_bounce(state: any, sign: number)
	if M.reduced_now() then
		return
	end
	anime.animate(state, {
		value = sign * BOUNCE_BY,
		duration = BOUNCE_MS * BOUNCE_OUT,
		ease = "inOut(2)",
		onComplete = function()
			anime.animate(state, { value = 0, duration = BOUNCE_MS * (1 - BOUNCE_OUT), ease = "inOut(2)" })
		end,
	})
end

M.HOVER_MS, M.HOVER_EASE = 150, "cubicBezier(.4,0,.2,1)"
function M.hover(): TweenOptions
	return { duration = M.ms(M.HOVER_MS), ease = M.HOVER_EASE }
end


M.TAB_SPRING = { stiffness = 420, damping = 34 } :: SpringOptions
function M.tab_ease(): AnimeEase
	return anime.createSpring { stiffness = M.TAB_SPRING.stiffness, damping = M.TAB_SPRING.damping }
end
M.TAB_LIFT = 1.03
M.TAB_LIFT_TWEEN = { duration = 120, ease = "out(3)" } :: TweenOptions
-- A tab carried near an end of its strip scrolls the strip under it, this
-- far from the edge, at this many points a second, till the end.
M.TAB_EDGE, M.TAB_EDGE_SPEED = 32, 700

return M
