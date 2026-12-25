local motion = require("@self/motion")
local Icon = require("@self/icon")
local prefers = require("@self/prefers")
local locale = require("@self/locale")

local M = {}

export type Kind = "working" | "connecting" | "waiting" | "input" | "approval" | "plan" | "done" | "failed" | "limited" | "woke"

type KindInfo = { glyph: Icon.Name?, label: string, long: string, pulse: boolean? }
local NAMES: { [Kind]: { string } } = {
	working = { "ds.status.working", "ds.status.working" },
	connecting = { "ds.status.connecting", "ds.status.connecting" },
	waiting = { "ds.status.waiting", "ds.status.waiting" },
	input = { "ds.status.input", "ds.status.input_long" },
	approval = { "ds.status.approval", "ds.status.approval_long" },
	plan = { "ds.status.plan", "ds.status.plan_long" },
	done = { "ds.status.done", "ds.status.done_long" },
	failed = { "ds.status.failed", "ds.status.failed" },
	limited = { "ds.status.limited", "ds.status.limited" },
	woke = { "ds.status.woke", "ds.status.woke_long" },
}
local function kind(name: Kind, glyph: Icon.Name?, pulse: boolean?): KindInfo
	local names = NAMES[name]
	return setmetatable({ glyph = glyph, pulse = pulse }, {
		__index = function(_, field: string): string?
			if field == "label" then
				return locale.s(names[1])
			elseif field == "long" then
				return locale.s(names[2])
			end
			return nil
		end,
	}) :: any
end
local KINDS: { [Kind]: KindInfo } = {
	working = kind("working", "status-working", true),
	connecting = kind("connecting", "status-working", true),
	waiting = kind("waiting", "status-working", true),
	input = kind("input", "status-input"),
	approval = kind("approval", "status-approval"),
	plan = kind("plan"),
	done = kind("done", "status-done"),
	failed = kind("failed", "status-failed"),
	limited = kind("limited", "status-failed"),
	woke = kind("woke", "status-woke"),
}
M.KINDS = KINDS

local function hue(kind: Kind): string
	return if kind == "waiting" then "working" else kind
end

local elapsed = locale.elapsed
M.elapsed = elapsed
local ago = locale.ago_short
M.ago = ago

local clock = ui.state("ds_status_clock", os.time())
local due = ui.state("ds_status_clock_due", math.huge)
ui.effect(function()
	local at = due:get()
	if at == math.huge then
		return
	end
	ui.after(math.max(1, at - os.time()) * 1000, function()
		ui.batch(function()
			due:set(math.huge)
			clock:set(os.time())
		end)
	end)
end)
local function next_step(age: number): number
	local span = if age < 3600 then 60 elseif age < 86400 then 3600 elseif age < 7 * 86400 then 86400 else 7 * 86400
	return span - age % span
end
local GRID = 30
function M.since(t: number): number
	local now = math.max(clock:get(), os.time())
	local age = math.max(0, now - t)
	local at = math.ceil((now + next_step(age)) / GRID) * GRID
	if at < due:peek() then
		ui.after(0, function()
			if at < due:peek() then
				due:set(at)
			end
		end)
	end
	return age
end

local RING = ui.shader([[
// Distance to a round-ended arc on the ring (radius R) centred at angle c
// (degrees, clockwise from the top), `ha` degrees either way, hw thick.
fn zr_arc(d:vec2<f32>,R:f32,c:f32,ha:f32,hw:f32)->f32 {
 var th=degrees(atan2(d.x,-d.y));
 var da=th-c; da=da-360.*round(da/360.);
 if abs(da)<=ha { return abs(length(d)-R)-hw; }
 let e=radians(c+sign(da)*ha);
 return length(d-vec2(sin(e),-cos(e))*R)-hw;
}
fn fill(input:FillInput)->vec4<f32> {
 let ink=input.params[0];
 let u=min(input.size.x,input.size.y)/24.;
 let d=input.p-input.size*.5;
 let R=10.*u; let hw=u*(1.+input.params[1].x);
 // One run: the lead sets off, runs two laps, comes home (its rest is the
 // animation's pause between runs, at the run's end: even dashes).
 let RUN=3.9;
 let ph=clamp(input.time,0.,RUN);
 let amp=smoothstep(0.,.55,ph)*(1.-smoothstep(RUN-.75,RUN,ph));
 let tau=clamp(ph/RUN,0.,1.);
 let lead=720.*(.5-.5*cos(3.14159265*tau));
 let speed=sin(3.14159265*tau);
 // Where it pulls from: behind the lead, the more so the faster.
 let pull=lead-14.*speed;
 // Each dash's coverage here, and how stretched the most stretched one
 // covering it is (it lightens as it stretches).
 var a=0.;
 var lit=0.;
 for (var i=0;i<8;i++) {
  let c=45.*f32(i);
  var dl=pull-c; dl=dl-360.*round(dl/360.);
  // Ahead of the pull it reaches a little; behind it, further.
  let sig=select(40.,26.,dl<0.);
  let g=amp*exp(-(dl*dl)/(sig*sig));
  let cov=clamp(.5-zr_arc(d,R,c+sign(dl)*9.*g,10.95*(1.+1.3*g),hw)*input.scale,0.,1.);
  a=max(a,cov);
  lit=max(lit,g*cov);
 }
 // Stretched, stronger: lighter if its ink is light, darker if dark, by as
 // much as 60% at the full stretch.
 let t=.6*lit/max(a,.001);
 let toward=select(vec3(0.),vec3(1.),dot(ink.rgb,vec3(.2126,.7152,.0722))>.5);
 return vec4(mix(ink.rgb,toward,t),ink.a*a);
}
]])

local RUN, REST, FPS = 3.9, 900, 30

-- Its loop put where one clock has it: a loop of `period` ms that started
-- when that clock read 0. Every ring (and every dot) stands at the same
-- point of its cycle whenever it shows, so one coming back into sight picks
-- up in step with the rest, not from its start. (Set as the loop is made,
-- before the renderer ever takes it over, which it still may.)
function M.in_phase(anim: any, period: number, shift: number?)
	anim.currentTime = (ui.now() + (shift or 0)) % period
end

-- A node whose loop (`start(el)`'s animation, `period` ms a cycle) plays
-- only while it can be seen: out of sight (in a collapsed sidebar, a
-- closed panel, scrolled away) it stops, and starts again as it shows, in
-- step with the clock (`in_phase`).
-- Left looping there, it would be all the animation engine had to play,
-- and the engine, seeing only unseen loops, looks just four times a second:
-- an animation starting then would wait for that look, and leap. Still
-- when motion is reduced.
local function looping(props: ContainerProps, start: (el: Element) -> Animation, period: number, shift: number?, target: string?): Node
	-- Whether it plays, and not the loop itself: a handle held here strongly
	-- would hold its element, the element this node, and this node this
	-- function, a cycle through Rust that no collector sees; held weakly, the
	-- collector takes it while the loop plays, and nothing could stop it.
	local playing = false
	props.on_visible = function(visible: boolean, el: Element)
		if visible then
			if not playing and not motion.reduced_now() then
				playing = true
				M.in_phase(start(el), period, shift)
			end
		elseif playing then
			playing = false
			anime.utils.remove(target or el)
		end
	end
	return ui.div(props)
end
M.looping = looping

local function ring(ink: string, size: number, heavy: number?): Node
	return looping({
		w = size,
		h = size,
		shrink = 0,
		bg_shader = RING,
		shader_params = { ink, { heavy or 0, 0, 0, 0 }, { 0, 0, 0, 0 }, { 0, 0, 0, 0 } },
	}, function(el)
		return anime.animate(el, {
			shaderTime = { 0, RUN },
			duration = RUN * 1000,
			loop = true,
			loopDelay = REST,
			ease = "linear",
			frameRate = FPS,
		})
	end, RUN * 1000 + REST)
end

function M.Spinner(props: { size: number?, ink: string? }): Node
	return ring(props.ink or "$zeron.status.working", props.size or 14)
end

local function glyph(kind: Kind, size: number): Node?
	local k = KINDS[kind]
	if kind == "working" or kind == "connecting" or kind == "waiting" then
		return ring(`$zeron.status.{hue(kind)}`, size)
	end
	return if k.glyph then Icon { name = k.glyph, size = size } else nil
end

function M.StatusIcon(props: { kind: Kind | () -> Kind, size: number? }): Node
	local size = props.size or 16
	local given = props.kind
	if type(given) ~= "function" then
		local kind = given :: Kind
		return ui.div { shrink = 0, color = `$zeron.status.{hue(kind)}`, glyph(kind, size) }
	end
	local kind = given :: () -> Kind
	local function drawn(): string
		local k = hue(kind())
		return if k == "working" or k == "connecting" then k else "glyph"
	end
	return ui.div {
		shrink = 0,
		color = function(): string
			return `$zeron.status.{hue(kind())}`
		end,
		ui.switch(drawn, {
			working = ring("$zeron.status.working", size),
			connecting = ring("$zeron.status.connecting", size),
			glyph = ui.show(function(): boolean
				return KINDS[kind()].glyph ~= nil
			end, Icon {
				name = function(): Icon.Name
					return KINDS[kind()].glyph or "status-done"
				end,
				size = size,
			}),
		}),
	}
end

M.Status = ui.component(function(props: { kind: Kind, label: string?, since: number? }): Node
	local k = KINDS[props.kind]
	local now = ui.use_state(os.time())
	if props.since and props.kind == "working" then
		ui.every(1000, function()
			now:set(os.time())
		end)
	end
	return ui.row {
		gap = "$space.1",
		items = "center",
		color = `$zeron.status.{hue(props.kind)}`,
		text_size = "$font.size.sm",
		weight = "$font.weight.medium",
		glyph(props.kind, 16),
		ui.text { props.label or locale.t(NAMES[props.kind][1]), literal = true },
		if props.since and props.kind == "working"
			then ui.text {
				function(): string
					return elapsed(now:get() - (props.since :: number))
				end,
			}
			else nil,
	}
end)

export type Mark = "tick" | "ask" | "cross"
local function stroked(body: string): string
	return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round">{body}</svg>`
end
local MARKS: { [Mark]: string } = {
	tick = stroked('<path d="M3.5 8.5l3 3 6-7"/>'),
	ask = stroked('<path d="M5.7 6.1a2.3 2.3 0 0 1 4.5.7c0 1.5-2.2 1.9-2.2 3.2"/><path d="M8 12.7h.01"/>'),
	cross = stroked('<path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6"/>'),
}
M.MARKS = MARKS
local KIND_MARK: { [Kind]: Mark } = { done = "tick", input = "ask", approval = "ask", failed = "cross", limited = "cross" }
M.KIND_MARK = KIND_MARK

local PEN: { [Mark]: (k: number) -> { any } } = {
	tick = function(k: number): { any }
		return { ui.path():move(3.5 * k, 8.5 * k):line(6.5 * k, 11.5 * k):line(12.5 * k, 4.5 * k) }
	end,
	ask = function(k: number): { any }
		return {
			ui.path():move(5.7 * k, 6.1 * k):arc(7.9 * k, 6.77 * k, 2.3 * k, 197, 163.8):cubic(10.2 * k, 8.3 * k, 8 * k, 8.7 * k, 8 * k, 10 * k),
			ui.path():move(8 * k, 12.7 * k):line(8.01 * k, 12.7 * k),
		}
	end,
	cross = function(k: number): { any }
		return { ui.path():move(4.2 * k, 4.2 * k):line(11.8 * k, 11.8 * k), ui.path():move(11.8 * k, 4.2 * k):line(4.2 * k, 11.8 * k) }
	end,
}
local PEN_MS, PEN_AFTER = 280, 140

-- (As it comes, its strokes one after the other: what a chat's figure turns into.)
local DrawnMark = ui.component(function(props: { mark: Mark, ink: string, size: number }): Node
	local pen = ui.use_state(0)
	local k = props.size / 16
	local strokes = PEN[props.mark](k)
	return ui.canvas {
		w = props.size,
		h = props.size,
		shrink = 0,
		on_mount = function()
			anime.animate(pen, { value = #strokes, duration = PEN_MS, delay = PEN_AFTER, ease = "inOut(3)" })
		end,
		draw = function(c)
			for i, stroke in strokes do
				local drawn = math.clamp(pen:get() - (i - 1), 0, 1)
				if drawn > 0 then
					c:stroke(stroke, props.ink, 2.1 * k, { cap = "round", join = "round", draw = drawn })
				end
			end
		end,
	}
end)

function M.Mark(props: { mark: Mark, ink: string, size: number, draws: boolean? }): Node
	if props.draws and not motion.reduced_now() then
		return DrawnMark { mark = props.mark, ink = props.ink, size = props.size }
	end
	return ui.div {
		shrink = 0,
		color = props.ink,
		ui.svg { src = `code:{MARKS[props.mark]}`, w = props.size, h = props.size, shrink = 0, aria_hidden = true, tint = "currentColor" },
	}
end

function M.Loading(props: { ink: string, size: number }): Node
	return ring(props.ink, props.size, 0.5)
end

function M.StatusDot(props: { kind: Kind, size: number?, badge: boolean? }): Node
	local k = KINDS[props.kind]
	local size = props.size or 9
	local ink = `$zeron.status.dot.{hue(props.kind)}`
	local mark = KIND_MARK[props.kind]
	local badge = props.badge == true
	local plain = not mark and not k.pulse
	if plain or badge then
		local disc = if plain then size else size + 4
		local on = "$zeron.window"
		return ui.div {
			w = disc,
			h = disc,
			shrink = 0,
			items = "center",
			justify = "center",
			rounded = "$radius.full",
			bg = ink,
			tooltip = k.long,
			label = k.long,
			if plain then nil elseif mark then M.Mark { mark = mark, ink = on, size = size + 1 } else ring(on, size, 0.5),
		}
	end
	local side = size + 4
	return ui.div {
		shrink = 0,
		tooltip = k.long,
		label = k.long,
		if mark then M.Mark { mark = mark, ink = ink, size = side } else ring(ink, side, 0.5),
	}
end

function M.StatusTag(props: { kind: Kind }): Node
	local k = KINDS[props.kind]
	return ui.row {
		gap = "$space.1",
		items = "center",
		color = `$zeron.status.{hue(props.kind)}`,
		M.StatusDot { kind = props.kind, size = 6 },
		ui.text { locale.t(NAMES[props.kind][2]), text_size = "$font.size.xs" },
	}
end

return M
