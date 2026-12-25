local Icon = require("@self/icon")
local motion = require("@self/motion")
local status = require("@self/status")

-- Small loops that cost the window no redraw. Figure: one drawn by a shader, its clock `input.time` (ds/orb's, ds/scene's);
-- Beating: an icon dimming and back.
local M = {}

-- What the shader's clock runs through (its seconds), in how many frames, how many a second; still: the spans of it
-- where nothing moves; rest: where it stands when it can't play. A loop is drawn once into a sheet and played by the
-- system (zgx loops.rs), so frames are its cost: a figure that looks the same part way through its source's cycle loops there.
export type Loop = { cycle: number, frames: number, fps: number, still: { { number } }?, rest: number? }
-- What a scroll view provides its content as `figure_room`: itself, its fades' depths, whether it scrolls across.
export type Room = { view: Ref, bands: () -> { number }, across: boolean? }
export type Props = { shader: any, loop: Loop, which: number, ink: string, size: number, held: boolean?, class: string? }

local SLOW = 0.45
local LOOK_MS = 500

-- The clock's run through a loop, held where nothing moves: frames alike are drawn once.
local function times(loop: Loop, long: number): any
	if not loop.still then
		return { 0, loop.cycle }
	end
	local out: { any } = {}
	local at = 0
	local function go(to: number, value: number)
		if to > at then
			table.insert(out, { from = if #out == 0 then 0 else nil, to = value, duration = (to - at) / loop.cycle * long, ease = "linear" })
			at = to
		end
	end
	for _, span in loop.still :: { { number } } do
		go(span[1], span[1])
		go(span[2], span[1])
	end
	go(loop.cycle, loop.cycle)
	return out
end

local watched: { [() -> ()]: boolean } = {}
local due = ui.state("figures_due", false)

-- For a scroll view that gives a `figure_room`, whenever what it holds moves in it: its figures are looked at again, once, in a moment.
function M.moved()
	if next(watched) and not due:peek() then
		due:set(true)
	end
end

local function clear(el: Element, room: Room): boolean
	local view = room.view:peek()
	if not view or not el.x or not view.x then
		return false
	end
	local left, right = el.x - view.x, view.x + view.width - el.x - el.width
	local top, bottom = el.y - view.y, view.y + view.height - el.y - el.height
	-- (Outside it altogether: in a card or a menu one of its rows opened.)
	if math.min(left, right) <= -el.width or math.min(top, bottom) <= -el.height then
		return true
	end
	local bands = room.bands()
	if room.across then
		return left >= bands[1] and right >= bands[2]
	end
	return top >= bands[1] and bottom >= bands[2]
end

-- Cut or faded by its scroll view's edge, a loop can't be a sheet: it would be drawn tick by tick, and the whole window with it.
-- There it stands still. (A clock looking for it ran the script twice a second for as long as any chat was at work.)
ui.effect(function()
	if due:get() then
		ui.after(LOOK_MS, function()
			due:set(false)
			for look in watched do
				look()
			end
		end)
	end
end)
ui.effect(function()
	motion.reduced()
	M.moved()
end)

-- An `on_visible` that starts an element's loop where it can be a sheet and motion isn't reduced, and otherwise has it
-- stand. Read in a component's function.
local function plays(start: (el: Element) -> (), stand: (el: Element) -> ()): (visible: boolean, el: Element) -> ()
	local room: Room? = ui.use_context("figure_room")
	local shown: Element? = nil
	local playing: boolean? = nil
	local function look()
		local el = shown
		if not el then
			return
		end
		local on = not motion.reduced_now() and (not room or clear(el, room))
		if on == playing then
			return
		end
		playing = on
		anime.utils.remove(el)
		if on then
			start(el)
		else
			stand(el)
		end
	end
	-- (The watched are looked at all together, and what they look at isn't to be tracked: a scroll moves it every frame.)
	if not room then
		ui.effect(function()
			motion.reduced()
			look()
		end)
	end
	-- (The element let go too: held here, it holds this function back, a cycle no collector sees.)
	ui.on_cleanup(function()
		watched[look] = nil
		shown = nil
	end)
	return function(visible: boolean, el: Element)
		if visible then
			shown = el
			look()
			if room then
				watched[look] = true
				M.moved()
			end
		else
			shown, playing = nil, nil
			watched[look] = nil
			anime.utils.remove(el)
		end
	end
end

M.Figure = ui.component(function(props: Props): Node
	local loop = props.loop
	local fps = loop.fps * (if props.held then SLOW else 1)
	local long = loop.frames / fps * 1000
	return ui.div {
		w = props.size,
		h = props.size,
		shrink = 0,
		aria_hidden = true,
		class = props.class,
		bg_shader = props.shader,
		shader_params = { props.ink, { props.which, 0, 0, 0 }, { 0, 0, 0, 0 }, { 0, 0, 0, 0 } },
		on_visible = plays(function(el: Element)
			status.in_phase(anime.animate(el, { shaderTime = times(loop, long), duration = long, loop = true, ease = "linear", frameRate = fps }), long)
		end, function(el: Element)
			anime.utils.set(el, { shaderTime = loop.rest or 0 })
		end),
	}
end)

-- An icon while what it stands for is under way: dimming and back.
local BEAT_MS = 700
M.Beating = ui.component(function(props: { name: Icon.Name, size: number }): Node
	return Icon {
		name = props.name,
		size = props.size,
		on_visible = plays(function(el: Element)
			status.in_phase(anime.animate(el, { opacity = { 1, 0.35 }, duration = BEAT_MS, alternate = true, loop = true, ease = "inOut(2)", frameRate = 20 }), 2 * BEAT_MS)
		end, function(el: Element)
			anime.utils.set(el, { opacity = 1 })
		end),
	}
end)

return M
