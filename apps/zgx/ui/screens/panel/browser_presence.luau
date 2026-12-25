--!strict
-- The agent's hold on this window's browser tabs (src/browser_control.rs: whose each is, who has it now, the step it is at) and how that looks: its cursor on the page, and the bar under a page in the panel.

local ds = require("@ds")
local ControlCard = require("@ds/control_card")
local Icon = require("@ds/icon")
local IconButton = require("@ds/icon_button").IconButton
local motion = require("@ds/motion")

local M = {}

local GLIDE, FADE, RIPPLE_MS = 450, 140, 600
local EASE = "cubicBezier(.2,.8,.2,1)"
local CURSOR, RIPPLE = 26, 34
-- The glyph's tip, from its top left.
local TIP_X, TIP_Y = 6, 4

export type Held = {
	chat: string,
	held: boolean,
	paused: boolean,
	stopped: boolean,
	-- The tab the agent used last, and whether it opened it.
	current: boolean,
	opened: boolean,
	label: string?,
}
local presence = ui.shared("browser_presence", nil :: any)
local sessions = ui.shared("control_sessions", {} :: { [string]: any })
local targets = ui.state("panel_browser_agent_target", {} :: { [string]: any })

function M.all(peek: boolean?): { [string]: Held }
	local all = if peek then presence:peek() else presence:get()
	return if type(all) == "table" then all else {}
end

-- The agent's turn has this tab: it drives it, or the person took it from there.
function M.live(tab: string, peek: boolean?): boolean
	local r = M.all(peek)[tab]
	return r ~= nil and (r.held or r.paused)
end

function M.tab_of(chat: string, peek: boolean?): string?
	for tab, r in M.all(peek) do
		if r.chat == chat and r.current then
			return tab
		end
	end
	return nil
end

function M.held(tab: string): boolean
	local r = M.all()[tab]
	return r ~= nil and r.held == true
end
local held = M.held

function M.take(tab: string)
	pcall(ui.invoke, "browser_control.person", { tab = tab })
end

function M.give_back(tab: string)
	pcall(ui.invoke, "browser_control.resume", { tab = tab })
end

function M.stop(tab: string)
	pcall(ui.invoke, "browser_control.stop", { tab = tab })
end

ui.effect(function()
	presence:get()
	for tab in targets:peek() do
		if not held(tab) then
			targets:set_key(tab, nil :: any)
		end
	end
end)

local LOCATE = [==[
(() => {
  const a = globalThis.__zeronAutomation;
  const el = a && a.url === location.href ? a.elements.get(__REF__) : null;
  if (!el || !el.isConnected) return null;
  const r = el.getBoundingClientRect();
  const field = el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement;
  // A label may repeat what the person typed; the agent's own words name it then.
  const name = globalThis.__zeronFilled ? '' : el.getAttribute('aria-label') || el.labels?.[0]?.innerText || (field ? el.getAttribute('placeholder') || el.getAttribute('name') : el.innerText) || '';
  return {x: r.left, y: r.top, w: r.width, h: r.height, name: name.trim().slice(0, 200)};
})()
]==]

-- The agent is about to act on the page's box `r`, then clicks there.
function M.aim(tab: string, r: any, action: string)
	local was = targets:peek()[tab]
	targets:set_key(tab, {
		x = if action == "type" then r.x + math.min(r.w * 0.35, 90) else r.x + r.w / 2,
		y = r.y + r.h * 0.55,
		clicks = if was then was.clicks else 0,
	})
end

function M.navigated(tab: string)
	if targets:peek()[tab] then
		targets:set_key(tab, nil :: any)
	end
end

function M.clicked(tab: string)
	local was = targets:peek()[tab]
	if was then
		local now = table.clone(was)
		now.clicks += 1
		targets:set_key(tab, now)
	end
end

-- Runs the agent's action on the page, its cursor there first where the person sees the page (`seen`).
function M.act(m: any, web: any, seen: boolean, run: () -> ())
	local p = m.presence
	if type(p) ~= "table" or type(p.ref) ~= "string" or not string.match(p.ref, "^[%w:_%-]+$")
		or (p.action ~= "click" and p.action ~= "type") then
		run()
		return
	end
	local script = string.gsub(LOCATE, "__REF__", function(): string
		return `"{p.ref}"`
	end)
	web:eval(script, function(r: any, _err: string?)
		local found = type(r) == "table" and type(r.x) == "number" and type(r.w) == "number"
		if found then
			M.aim(m.tab, r, p.action)
			if type(r.name) == "string" and r.name ~= "" then
				pcall(ui.invoke, "browser_control.named", { seq = m.seq, tab = m.tab, name = r.name })
			end
		else
			targets:set_key(m.tab, nil :: any)
		end
		ui.after(if found and seen then motion.ms(GLIDE) else 0, function()
			if ui.call_sync("browser_control.still", m.seq) ~= true then
				return
			end
			if found and p.action == "click" then
				M.clicked(m.tab)
			end
			run()
		end)
	end)
end

local function cursor_svg(): string
	return `code:<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M5.06 3.64l13.6 6.53c.83.4.76 1.6-.11 1.9l-5.32 1.78a1 1 0 0 0-.63.62l-1.8 5.34c-.29.87-1.49.94-1.89.11L2.4 6.3c-.62-1.3.72-2.63 2.02-2.01z" fill="{ui.theme.get("accent")}" stroke="#fff" stroke-width=".9" stroke-linejoin="round"/></svg>`
end

export type CursorProps = {
	tab: string,
	-- How many points one of the page's pixels takes: the cursor is the same size however small the page is.
	scale: () -> number,
}
local rests: { [string]: { x: number, y: number } } = {}
M.Cursor = ui.component(function(props: CursorProps): Node
	local tab, scale = props.tab, props.scale
	local rest = rests[tab] or { x = 0, y = 0 }
	local x, y = ui.use_state(rest.x), ui.use_state(rest.y)
	local function target(): any?
		return targets:get()[tab]
	end
	ui.effect(function()
		local t = target()
		if t and (t.x ~= rest.x or t.y ~= rest.y) then
			rest = { x = t.x, y = t.y }
			rests[tab] = rest
			anime.animate(x, motion.params({ value = t.x, duration = GLIDE, ease = EASE } :: any))
			anime.animate(y, motion.params({ value = t.y, duration = GLIDE, ease = EASE } :: any))
		end
	end)
	return ui.div {
		class = "browser-agent-cursor",
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		overflow = "hidden",
		pointer_events = "none",
		aria_hidden = true,
		ui.presence(function(): number
			local t = target()
			return if t then t.clicks else 0
		end, function(n: number): Node
			if n == 0 then
				return ui.div {}
			end
			return ui.div {
				absolute = true,
				left = rest.x * scale() - RIPPLE / 2,
				top = rest.y * scale() - RIPPLE / 2,
				w = RIPPLE,
				h = RIPPLE,
				rounded = "$radius.full",
				border = 2,
				border_color = "$accent",
				opacity = 0,
				on_mount = function(el)
					anime.animate(el, motion.params({ opacity = { 1, 0 }, scale = { 0.3, 1.5 }, duration = RIPPLE_MS, ease = EASE } :: any))
				end,
			}
		end),
		ui.svg {
			absolute = true,
			left = function(): number
				return x:get() * scale() - TIP_X
			end,
			top = function(): number
				return y:get() * scale() - TIP_Y
			end,
			w = CURSOR,
			h = CURSOR,
			src = cursor_svg,
			opacity = motion.tween(ui.computed(function(): boolean
				return target() ~= nil and held(tab)
			end), { from = 0, to = 1, duration = FADE, ease = "linear" }),
		},
	}
end)

local function steps_of(chat: string): { any }
	local of = sessions:get()[chat]
	local run = if of and of.live then of.turns[of.live] else nil
	return if type(run) == "table" and run.state ~= "stopped" then run.steps or {} else {}
end

-- The steps of the turn that has the tab. The chat's own card may be scrolled away, so the bar watches the run itself.
local Marks = ui.component(function(props: { tab: string }): Node
	local r = M.all(true)[props.tab]
	if not r then
		return ui.div {}
	end
	local chat = r.chat
	ControlCard.host.follow(chat, {}, "browser")
	ui.on_cleanup(function()
		ControlCard.host.unfollow(chat)
	end)
	return ControlCard.Marks(function(): { any }
		return steps_of(chat)
	end, function(): boolean
		return held(props.tab)
	end)
end)

-- Under a page in the panel, as under one in the chat's card: the step, and who has the page.
function M.Bar(tab: string): Node
	local mode = ui.computed(function(): string
		local r = M.all()[tab]
		if not r then
			return ""
		end
		return if r.paused then "yours" elseif r.held then "running" elseif r.stopped then "stopped" else ""
	end)
	local function label(): string
		local r = M.all()[tab]
		if not r then
			return ""
		end
		-- (The words the chat's card shows.)
		local steps = steps_of(r.chat)
		return if #steps > 0 then steps[#steps].label elseif type(r.label) == "string" then r.label else ""
	end
	local function bar(icon: Icon.Name, ink: string, said: any, ...: Node): Node
		return ui.row {
			id = `panel-browser-agent-{tab}`,
			role = "group",
			relative = true,
			w_full = true,
			h = 44,
			shrink = 0,
			pl = "$space.3",
			pr = "$space.2",
			gap = "$space.2",
			items = "center",
			border_sides = { 1, 0, 0, 0 },
			border_color = "$border.subtle",
			Marks { tab = tab },
			ui.div { shrink = 0, color = ink, Icon { name = icon, size = 15 } },
			ui.text { said, live = "polite", grow = 1, min_w = 0, wrap = false, truncate = true, text_size = "$font.size.md", line_height = "$font.line.md", color = "$text.primary" },
			...,
		}
	end
	return ui.presence(mode, function(now: string): Node
		if now == "running" then
			return bar(
				"computer-cursor",
				"$accent",
				label,
				ds.Button {
					id = `panel-browser-agent-take-{tab}`,
					tone = "secondary",
					size = "sm",
					on_click = function()
						M.take(tab)
					end,
					ui.text { ui.t("panel.browser.agent_take_over") },
				},
				IconButton {
					id = `panel-browser-agent-stop-{tab}`,
					icon = "stop",
					size = "sm",
					label = ui.t("panel.browser.agent_stop_label"),
					on_click = function()
						M.stop(tab)
					end,
				}
			)
		elseif now == "yours" then
			return bar(
				"user-rounded",
				"$text.primary",
				ui.t("panel.browser.agent_yours"),
				ds.Button {
					id = `panel-browser-agent-resume-{tab}`,
					tone = "primary",
					size = "sm",
					on_click = function()
						M.give_back(tab)
					end,
					ui.text { ui.t("panel.browser.agent_give_back") },
				}
			)
		elseif now == "stopped" then
			return bar("stop", "$text.primary", ui.t("panel.browser.agent_stopped"))
		end
		return ui.div {}
	end, { w_full = true, shrink = 0 })
end

return M
