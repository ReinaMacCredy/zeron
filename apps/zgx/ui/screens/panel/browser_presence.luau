--!strict
local ds = require("@ds")

local M = {}

local GLIDE = 450

local presence = ui.shared("browser_presence", nil :: any)
local targets = ui.state("panel_browser_agent_target", {} :: { [string]: any })

local function record(tab: string): any?
	local all = presence:get()
	return if type(all) == "table" then all[tab] else nil
end

local function held(tab: string): boolean
	local r = record(tab)
	return r ~= nil and r.held == true
end

local function paused(tab: string): boolean
	local r = record(tab)
	return r ~= nil and r.paused == true
end

ui.effect(function()
	presence:get()
	for tab in targets:peek() do
		if not held(tab) then
			targets:set_key(tab, nil)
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
  const name = el.getAttribute('aria-label') || el.labels?.[0]?.innerText || (field ? el.getAttribute('placeholder') || el.getAttribute('name') : el.innerText) || '';
  return {x: r.left, y: r.top, w: r.width, h: r.height, name: name.trim().slice(0, 200)};
})()
]==]

local function place(tab: string, r: any, action: string)
	local was = targets:peek()[tab]
	local x = if action == "type" then r.x + math.min(r.w * 0.35, 90) else r.x + r.w / 2
	targets:set_key(tab, {
		x = r.x,
		y = r.y,
		w = r.w,
		h = r.h,
		cx = x,
		cy = r.y + r.h * 0.55,
		ring = true,
		clicks = if was then was.clicks else 0,
	})
end

function M.navigated(tab: string)
	local was = targets:peek()[tab]
	if was and was.ring then
		local now = table.clone(was)
		now.ring = false
		targets:set_key(tab, now)
	end
end

local function clicked(tab: string)
	local was = targets:peek()[tab]
	if was then
		local now = table.clone(was)
		now.clicks += 1
		targets:set_key(tab, now)
	end
end

function M.act(m: any, web: any, run: () -> ())
	local p = m.presence
	if type(p) ~= "table" or type(p.ref) ~= "string" or not string.match(p.ref, "^[%w:_%-]+$")
		or (p.action ~= "click" and p.action ~= "type") then
		M.navigated(m.tab)
		run()
		return
	end
	local script = string.gsub(LOCATE, "__REF__", function(): string
		return `"{p.ref}"`
	end)
	web:eval(script, function(r: any, _err: string?)
		local found = type(r) == "table" and type(r.x) == "number" and type(r.w) == "number"
		if found then
			place(m.tab, r, p.action)
			if type(r.name) == "string" and r.name ~= "" then
				pcall(ui.invoke, "browser_control.named", { seq = m.seq, tab = m.tab, name = r.name })
			end
		else
			targets:set_key(m.tab, nil)
		end
		ui.after(if found then GLIDE else 0, function()
			if ui.call_sync("browser_control.still", m.seq) ~= true then
				return
			end
			if found and p.action == "click" then
				clicked(m.tab)
			end
			run()
		end)
	end)
end

local function cursor_svg(): string
	local fill = ui.theme.get("accent")
	local edge = ui.theme.get("accent.text")
	return `code:<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18"><path d="M2 1.5 15.5 8 9.3 9.4 6.6 15.6Z" fill="{fill}" stroke="{edge}" stroke-width="1.3" stroke-linejoin="round"/></svg>`
end

function M.overlay(tab: string): Node
	local function target(): any?
		return targets:get()[tab]
	end
	local function at(field: string, offset: number, default: number): any
		return ui.tween(ui.computed(function(): number
			local t = target()
			return if t then t[field] + offset else default
		end), { duration = GLIDE, ease = "out(3)" })
	end
	local function label(): string
		local r = record(tab)
		return if r and type(r.label) == "string" then r.label else ""
	end
	local function stop()
		local r = record(tab)
		pcall(ui.invoke, "browser_control.person", { tab = tab })
		if r and type(r.chat) == "string" then
			pcall(ui.call, "chat.interrupt", r.chat)
		end
	end
	return ui.show(function(): boolean
		return held(tab)
	end, ui.div {
		id = `panel-browser-agent-{tab}`,
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		bottom = 0,
		overflow = "hidden",
		pointer_events = "none",
		ui.show(function(): boolean
			local t = target()
			return t ~= nil and t.ring == true
		end, ui.div {
			absolute = true,
			left = at("x", -4, 0),
			top = at("y", -4, 0),
			w = at("w", 8, 0),
			h = at("h", 8, 0),
			rounded = "$radius.md",
			border = 1.5,
			border_color = "$accent",
			bg = "$zeron.slider.accent_wash",
		}),
		ui.presence(function(): string
			local t = target()
			return if t and t.clicks > 0 then tostring(t.clicks) else ""
		end, function(n: string): Node
			if n == "" then
				return ui.div {}
			end
			local t = targets:peek()[tab]
			return ui.div {
				absolute = true,
				left = t.cx - 14,
				top = t.cy - 14,
				w = 28,
				h = 28,
				rounded = "$radius.full",
				border = 2,
				border_color = "$accent",
				opacity = 0,
				on_mount = function(el)
					anime.animate(el, { opacity = { 1, 0 }, scale = { 0.4, 1.8 }, duration = 700, ease = "out(1)" })
				end,
			}
		end),
		ui.svg {
			absolute = true,
			left = at("cx", 0, 24),
			top = at("cy", 0, 24),
			w = 18,
			h = 18,
			src = cursor_svg,
		},
		ui.div {
			id = `panel-browser-agent-label-{tab}`,
			absolute = true,
			left = at("cx", 16, 40),
			top = at("cy", 18, 42),
			max_w = 320,
			px = "$space.2",
			py = "$space.1",
			rounded = "$radius.md",
			bg = "$accent",
			color = "$accent.text",
			shadow = "$shadow.md",
			ui.text {
				label,
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				truncate = true,
			},
		},
		ui.row {
			absolute = true,
			left = 0,
			right = 0,
			bottom = 16,
			justify = "center",
			pointer_events = "none",
			ds.Button {
				id = `panel-browser-agent-stop-{tab}`,
				tone = "danger",
				size = "sm",
				shape = "pill",
				pointer_events = "auto",
				shadow = "$shadow.md",
				label = ui.t("panel.browser.agent_stop_label"),
				on_click = stop,
				ui.t("panel.browser.agent_stop"),
			},
		},
	})
end

function M.resume(tab: string): Node
	return ui.show(function(): boolean
		return paused(tab)
	end, ds.Button {
		id = `panel-browser-agent-resume-{tab}`,
		tone = "accent",
		size = "xs",
		shape = "pill",
		label = ui.t("panel.browser.agent_resume_label"),
		on_click = function()
			pcall(ui.invoke, "browser_control.resume", { tab = tab })
		end,
		ui.t("panel.browser.agent_resume"),
	})
end

function M.line(tab: string): Node
	return ui.show(function(): boolean
		return held(tab)
	end, ui.div {
		id = `panel-browser-agent-line-{tab}`,
		absolute = true,
		left = 0,
		bottom = 0,
		w_full = true,
		h = 2,
		rounded = "$radius.full",
		overflow = "hidden",
		pointer_events = "none",
		ui.div {
			w = "40%",
			h_full = true,
			rounded = "$radius.full",
			bg = "$accent",
			x = ui.loop { from = -60, to = 160, yoyo = false, duration = 1300, ease = "linear" },
		},
	})
end

return M
