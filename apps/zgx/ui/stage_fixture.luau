-- A chat's agent page on the stage, with a page of its own: the card, the panel beside it, and out of sight.
--
--   zgx run --inspect ui/stage_fixture.luau
--   zgx inspect --app <pid> command stage.probe      then, after 40 s:  zgx inspect --app <pid> state stage_probe full
--
-- The probe moves the page from the card to the panel to out of sight and back, and says at each place how many of
-- the page's 50 ms timers and its frames ran in a second, and whether a picture shows a change made just before it.
ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local motion = require("@ds/motion")
local route = require("@app/screens/shell/route")
local view = require("@app/screens/shell/view")
local state = require("@app/screens/panel/state")
local AgentPage = require("@app/screens/panel/agent_page")
local Browser = require("@app/screens/panel/browser")
local Pages = require("@app/screens/panel/page_view")
local Presence = require("@app/screens/panel/browser_presence")
local Stage = require("@app/screens/panel/stage")

local CHAT = "stage-chat"
local PANEL = 560
local PAGE = [[<!doctype html><title>Stage</title><meta name=viewport content="width=device-width"><style>
body{margin:0;font:18px Helvetica;background:#fff}header{padding:24px 40px;background:#eef;display:flex;justify-content:space-between}
main{padding:40px;display:grid;grid-template-columns:repeat(3,1fr);gap:24px}section{height:200px;border-radius:16px;background:#dde}button{font:20px Helvetica;padding:14px 28px}</style>
<header><b>Stage</b><span id=n></span></header><main><section></section><section></section><section></section><button id=add>Add to cart</button></main>
<script>const d=document.body.dataset;d.t=0;d.f=0;setInterval(()=>{d.t++;n.textContent=innerWidth+'x'+innerHeight+'  '+d.t},50);(function a(){d.f++;requestAnimationFrame(a)})()</script>]]

local URL = "data:text/html," .. string.gsub(PAGE, "[^%w%-%._~]", function(c: string): string
	return string.format("%%%02X", string.byte(c))
end)

route.open_session(CHAT)
local key = state.key(CHAT) :: string
local presence = ui.shared("browser_presence", nil :: any)
local tab = if state.of(key).tabs[1] then state.of(key).tabs[1].id else state.open(key, "browser", { url = URL })
local function say(change: { [string]: any })
	local r = { chat = CHAT, held = true, paused = false, stopped = false, current = true, opened = true, label = "Clicking “Add to cart”" } :: any
	for k, v in change do
		r[k] = v
	end
	presence:set({ [tab] = r })
end
if presence:peek() == nil then
	say({})
end
ui.actions {
	["browser_control.person"] = function()
		say({ held = false, paused = true })
	end,
	["browser_control.resume"] = function()
		say({})
	end,
	["browser_control.stop"] = function()
		say({ held = false, stopped = true })
	end,
	["chat.open"] = function() end,
}

-- The chat's question to sign in, asked of the person while another chat is in the window.
local SignIn = require("@app/screens/chat/sign_in")
local signing_in = ui.state("stage_signing_in", false)
local store = require("@app/screens/chat/store") :: any
store.answer_sign_in = function(): any
	signing_in:set(false)
	return { after = function() end }
end
ui.command {
	id = "stage.sign_in",
	title = "Stage: the agent asks to sign in, from another chat",
	run = function()
		route.open_session("other-chat")
		signing_in:set(true)
	end,
}

local function web(): any
	return Pages.page(tab)
end

for _, to in { "card", "panel", "hidden" } do
	ui.command {
		id = `stage.{to}`,
		title = `Stage: {to}`,
		run = function()
			Stage.move(CHAT, to :: any)
		end,
	}
end
ui.command {
	id = "stage.close_panel",
	title = "Stage: close the panel",
	run = function()
		view.set_files(false)
	end,
}
ui.command {
	id = "stage.parent",
	title = "Stage: the chat it works for is in front",
	run = function()
		route.open_session("parent-chat")
	end,
}
local target = ui.state("stage_target", 0)
ui.command {
	id = "stage.click",
	title = "Stage: the agent's click",
	run = function()
		target:add(1)
		Presence.aim(tab, { x = 40 + (target:peek() % 3) * 330, y = 330, w = 300, h = 50 }, "click")
		ui.after(450, function()
			Presence.clicked(tab)
		end)
	end,
}

ui.command {
	id = "stage.new_tab",
	title = "Stage: the agent opens another tab",
	run = function()
		tab = AgentPage.open_tab(key, URL, nil, tab)
		say({ label = "Opening another page" })
	end,
}

local probe = ui.state("stage_probe", "")
local function line(text: string)
	print(`[stage.probe] {text}`)
	probe:set(if probe:peek() == "" then text else `{probe:peek()}\n{text}`)
end
local function count(): (number, number, string)
	local got: any = nil
	web():eval("[+document.body.dataset.t, +document.body.dataset.f, innerWidth + 'x' + innerHeight]", function(value: any)
		got = value or { 0, 0, "?" }
	end)
	while got == nil do
		ui.sleep(5):await()
	end
	return got[1], got[2], got[3]
end
local function fresh(times: number): (string, number)
	local good, slowest, unread = 0, 0, 0
	for i = 1, times do
		local red = i % 2 == 1
		local set = false
		web():eval(`document.body.style.background = '{if red then "#f00" else "#00f"}'; 1`, function()
			set = true
		end)
		while not set do
			ui.sleep(1):await()
		end
		local began = ui.now()
		local picture = web():snapshot():await()
		slowest = math.max(slowest, ui.now() - began)
		-- (A zgx CLI older than the app's zgx can't read a picture's pixels.)
		local ok, px = pcall(function(): any
			return picture:pixels()
		end)
		local at = (picture.w * (picture.h - 8) + picture.w - 8) * 4
		if not ok then
			unread += 1
		elseif (buffer.readu8(px, at) > buffer.readu8(px, at + 2)) == red then
			good += 1
		end
	end
	return if unread > 0 then `{times} pictures of {times}, not checked` else `{good} of {times} pictures fresh`, slowest
end
ui.command {
	id = "stage.probe",
	title = "Stage: measure the page in every place",
	run = function()
		probe:set("")
		ui.task(function()
			for _, step in { { "card", 0 }, { "panel", 0 }, { "hidden", 0 }, { "hidden", 20 }, { "card", 0 } } :: { any } do
				Stage.move(CHAT, step[1] :: any)
				ui.sleep(1000 + step[2] * 1000):await()
				local t0, f0 = count()
				local at = ui.now()
				ui.sleep(3000):await()
				local t1, f1, box = count()
				local s = (ui.now() - at) / 1000
				local good, slowest = fresh(20)
				line(string.format("%s (%s) after %d s: %.1f of 20 timers/s, %.0f frames/s, page %s, %s, slowest %.0f ms", step[1], Stage.holder(tab), 1 + step[2], (t1 - t0) / s, (f1 - f0) / s, box, good, slowest))
			end
			web():eval("document.body.style.background = '#fff'")
			line("done")
		end)
	end,
}

local wide = ui.state("stage_panel_w", if view.files:peek() then PANEL else 0)
ui.effect(function()
	local to = if view.files:get() then PANEL else 0
	anime.animate(wide, { value = to, duration = motion.ms(260), ease = "cubicBezier(.2,.8,.2,1)" })
end)

return ui.row {
	w_full = true,
	h_full = true,
	bg = "$background",
	ui.column {
		id = "chat",
		grow = 1,
		min_w = 0,
		h_full = true,
		p = "$space.7",
		gap = "$space.3",
		ui.show(function(): boolean
			return signing_in:get()
		end, SignIn.card(CHAT, { request = "r1", sign_in = { origin = "https://shop.example", fields = { "password" } } }, function()
			route.open_session(CHAT)
		end)),
		ui.presence(function(): string
			return Stage.where(CHAT)
		end, function(where: string): Node
			if where ~= "card" then
				return ui.text { `where: {where}`, id = "where" }
			end
			return ui.div {
				id = "card",
				w = 470,
				shrink = 0,
				overflow = "hidden",
				rounded = "$radius.xl",
				border = 1,
				border_color = "$border.subtle",
				Stage.view(CHAT, {
					w = function(): number
						return 468
					end,
					h = function(): number
						return 290
					end,
				}),
			}
		end),
	},
	ui.div {
		h_full = true,
		w = function(): number
			return wide:get()
		end,
		shrink = 0,
		overflow = "hidden",
		ui.column {
			w = PANEL,
			h_full = true,
			pt = "$space.6",
			border_sides = { 0, 0, 0, 1 },
			border_color = "$border.subtle",
			ui.presence(function(): string?
				return state.of(key).active
			end, function(active: string): Node
				return Browser.Browser { key = key, tab = active, session = CHAT }
			end, { w_full = true, grow = 1, min_h = 0 }),
		},
	},
	Stage.Root(),
}
