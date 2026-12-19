local ds = require("@ds")
local material = require("@ds/material")
local auth = require("@account/auth")
local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local boundary = require("@app/screens/shell/boundary")
local view = require("@app/screens/shell/view")
local Links = require("@ds/links")
local plugin_links = require("@app/screens/shell/plugin_links")
local MenuAt = require("@ds/menu_at")
local CommandPalette = require("@ds/command_palette")
local prefs = require("@app/screens/settings/prefs")
local fit = require("@app/screens/shell/fit")
local rail = require("@app/screens/shell/rail")
local keys = require("@app/screens/shell/keys")
local host = require("@app/screens/settings/host")
local appearance = require("@app/screens/shell/appearance")
local motion = require("@ds/motion")
local arrival = require("@app/screens/shell/arrival")
local Instructions = require("@app/screens/instructions/dialog")
local Memory = require("@app/screens/memory/dialog")
local CommandPalette = require("@ds/command_palette")

local TITLE_H = 38

for _, module in {
	"@app/screens/shell/sidebar",
	"@app/screens/shell/page",
	"@app/screens/shell/title_bar",
	"@app/screens/shell/palette",
	"@app/screens/shell/add_project",
	"@app/screens/shell/settings",
	"@app/screens/settings",
	"@app/screens/chat",
	"@app/screens/panel",
	"@app/screens/files",
} do
	boundary.load(module)
end

local seen_told: string? = nil

return function(): Node
	route.make()
	local files = view.files
	local collapsed = ui.computed(function(): boolean
		return view.collapsed:get() or not fit.current:get().sidebar
	end)
	local function sidebar_limit(): number
		return fit.sidebar_room:get()
	end
	local sidebar_seen_vw = fit.viewport:peek()
	local function sidebar_direct(): boolean
		local vw = fit.viewport:get()
		local moved = vw ~= sidebar_seen_vw
		sidebar_seen_vw = vw
		return moved
	end

	local runs: { [string]: () -> ...unknown } = {}
	runs["shell.find"] = function()
		local panel: any = boundary.load("@app/screens/panel")
		if panel and panel.find_in_browser and (panel.find_in_browser :: any)() == true then
			return true
		end
		local search: any = boundary.load("@app/screens/settings/search")
		if search ~= nil and search.focus ~= nil and (search.focus :: any)() == true then
			return true
		end
		local find: any = boundary.load("@app/screens/chat/find")
		return find ~= nil and find.open ~= nil and (find.open :: any)() == true
	end
	runs["shell.new_chat"] = function()
		route.new_chat()
		local shared: any = boundary.load("@app/screens/chat/shared")
		if shared and shared.focus then
			shared.focus:add(1)
		end
	end
	runs["shell.focus_composer"] = function()
		if CommandPalette.type_path() or view.palette:peek() or view.add_project:peek() then
			return
		end
		local panel: any = boundary.load("@app/screens/panel")
		if panel and panel.address_in_browser and (panel.address_in_browser :: any)() == true then
			return
		end
		if panel and panel.focus_in_lane and (panel.focus_in_lane :: any)() == true then
			return
		end
		local name = route.current:peek().name
		if name == "session" or name == "home" then
			local shared: any = boundary.load("@app/screens/chat/shared")
			if shared and shared.focus then
				shared.focus:add(1)
			end
		end
	end
	runs["shell.palette"] = function()
		view.palette:set(not view.palette:peek())
	end
	-- (A second ⌘, leaves, as Zeron's `toggle_settings`.)
	runs["shell.settings"] = function()
		if route.current:peek().name == "settings" then
			route.leave_settings()
		else
			route.settings()
		end
	end
	runs["shell.quick_capture"] = function()
		require("@app/screens/tasks/capture").toggle()
	end
	-- About Zeron: Settings → About & updates, which says which Zeron this is.
	runs["shell.about"] = function()
		route.settings("about")
	end
	-- Check for Updates…: Zeron's update prompt (crates/ui shell.rs `render_update_prompt`), its dialog loaded the first time it's asked for, from a timer.
	runs["shell.whats_new"] = function()
		require("@app/screens/shell/whats_new").open()
	end
	runs["shell.check_updates"] = function()
		ui.after(0, function()
			local prompt: any = boundary.load("@app/screens/shell/update_prompt")
			local watch: any = boundary.load("@app/screens/engine/update")
			if prompt and watch then
				prompt.open()
				watch.show_prompt(prompt)
			end
		end)
	end
	-- (Pinned on Settings: it would only change what the chats show after Back, shell.rs `toggle_sidebar`.)
	runs["shell.toggle_sidebar"] = function()
		if route.current:peek().name ~= "settings" then
			fit.toggle_sidebar()
		end
	end
	runs["shell.toggle_files"] = function()
		local name = route.current:peek().name
		if name == "session" or name == "plugin" then
			fit.toggle_panel()
		end
	end
	runs["shell.close"] = function()
		local panel: any = boundary.load("@app/screens/panel")
		if panel and panel.close_active_tab and (panel.close_active_tab :: any)() then
			return
		end
		ui.invoke("close")
	end
	local function step(by: number)
		local panel: any = boundary.load("@app/screens/panel")
		if panel and panel.step_tab and (panel.step_tab :: any)(by) then
			return
		end
		local sidebar: any = boundary.load("@app/screens/shell/sidebar")
		local ids: { string } = if sidebar then sidebar.order:peek() else {}
		if #ids == 0 then
			return
		end
		local at = table.find(ids, route.current:peek().session or "")
		local i = if at then (at - 1 + by) % #ids + 1 elseif by > 0 then 1 else #ids
		route.open_session(ids[i])
	end
	runs["shell.next_session"] = function()
		step(1)
	end
	runs["shell.previous_session"] = function()
		step(-1)
	end
	local needing: { string }? = nil
	local needed_at: string? = nil
	runs["shell.next_needs_you"] = function()
		local live: any = boundary.load("@app/screens/shell/live_pill")
		if not live then
			return
		end
		if live.open:peek() then
			live.open:set(false)
		end
		local by: { [string]: any } = {}
		local now: { string } = {}
		for _, r in live.board:peek().needs do
			by[r.id] = r
			table.insert(now, r.id)
		end
		local here = route.current:peek().session
		if not (needing and needed_at == here) then
			needing = now
		end
		local walk = needing :: { string }
		for _, id in now do
			if not table.find(walk, id) then
				table.insert(walk, id)
			end
		end
		local at = table.find(walk, here or "") or 0
		local to: string? = nil
		for i = 1, #walk do
			local id = walk[(at + i - 1) % #walk + 1]
			if id ~= here and by[id] then
				to = id
				break
			end
		end
		local r = by[to or here or ""]
		if not r then
			ds.toast.show { title = ui.t("shell.live.nothing_needs_you"), tone = "neutral", duration = 2400, key = "shell.nothing_needs_you" }
			return
		end
		needed_at = r.id
		route.open_session(r.id)
		-- The Waiting card leaves out the showing chat's own asks (its composer shows them): opening at a key it does not list would leave the want waiting for another chat.
		local waiting: any = boundary.load("@app/screens/chat/waiting")
		if waiting and r.item then
			for _, it in waiting.visible(r.id) do
				if it.key == r.item.key then
					waiting.open_at(it.key)
					break
				end
			end
		end
		if r.kind == "goal" then
			local goal: any = boundary.load("@app/screens/chat/goal")
			if goal then
				goal.land(r.id)
			end
		end
	end
	do
		local live: any = boundary.load("@app/screens/shell/live_pill")
		if live then
			live.jump = runs["shell.next_needs_you"]
		end
	end
	-- A web link in a chat (ds/markdown's): the panel's browser tab beside
	-- the session showing (or the plugin page showing: its own panel), with
	-- Settings → Links "Open links in" Zeron (the shipping app's
	-- `open_web_links_in_zeron`); else, or with neither open, the default
	-- browser.
	-- (`panel`: that tab whatever the setting, a link's menu's "Open in
	-- browser panel"; `in_app`: where its Open goes.)
	Links.panel = function(url: string): boolean
		local panel: any = boundary.load("@app/screens/panel")
		local session = route.session:peek()
		local page = if session then nil else route.page:peek()
		if not panel or not panel.open_url or not (session or page) then
			return false
		end
		return (panel.open_url :: any)(session, url, route.project:peek(), page) == true
	end
	Links.in_app = function(): boolean
		return prefs.open_links:peek() == "zeron"
	end
	Links.panel_ready = function(): boolean
		return route.session:peek() ~= nil or route.page:peek() ~= nil
	end
	Links.opener = function(url: string): boolean
		if plugin_links.take(route.session:peek(), url) then
			return true
		end
		if prefs.open_links:peek() ~= "zeron" then
			return false
		end
		return (Links.panel :: (string) -> boolean)(url)
	end
	local function panel_call(name: string): () -> ()
		return function()
			local panel: any = boundary.load("@app/screens/panel")
			local call = panel and panel[name]
			if call then
				call()
			end
		end
	end
	runs["shell.toggle_files_tab"] = panel_call("toggle_files")
	runs["shell.toggle_terminal"] = panel_call("toggle_terminal")
	runs["shell.model_picker"] = function()
		local chat: any = boundary.load("@app/screens/chat")
		if chat and chat.open_model_picker then
			(chat.open_model_picker :: any)()
		end
	end
	runs["shell.archive"] = function()
		local id = route.current:peek().session
		if not id then
			return
		end
		for _, c in sessions.now:peek().chats do
			if c.id == id and c.status ~= "working" then
				local sidebar: any = boundary.load("@app/screens/shell/sidebar")
				if sidebar then
					sidebar.archive(id)
				end
			end
		end
	end
	for i = 1, 9 do
		runs[`shell.session_{i}`] = function()
			-- (The palette open: its scopes, as Zeron's ⌘1–4 outrank the jumps.)
			if CommandPalette.scope_key(i) then
				return
			end
			local sidebar: any = boundary.load("@app/screens/shell/sidebar")
			local id = sidebar and sidebar.order:peek()[i]
			if id then
				route.open_session(id)
			end
		end
	end
	runs["shell.new_project"] = function()
		if route.current:peek().name == "settings" then
			return
		end
		local add: any = boundary.load("@app/screens/shell/add_project")
		if add then
			if add.shown:peek() then
				add.shown:set(false)
			else
				add.open()
			end
		end
	end
	-- Reload Zeron: the app quits and starts again, the same launch, its
	-- engine left running (src/relaunch.rs). Reload interface: every script
	-- evaluated again in place, as a save does (src/main.rs `serve`).
	-- (Through settings' host calls, which a fixture answers.)
	runs["shell.random_wallpaper"] = function()
		local wallpaper: any = boundary.load("@app/screens/settings/wallpaper")
		if wallpaper and wallpaper.shuffle then
			wallpaper.shuffle()
		end
	end
	runs["shell.reload"] = function()
		host.invoke("app.relaunch")
	end
	runs["shell.reload_interface"] = function()
		host.invoke("app.reload_interface")
	end
	runs["shell.pin"] = function()
		local s = route.current:peek().session
		local sidebar = boundary.load("@app/screens/shell/sidebar")
		if s and sidebar then
			sidebar.pin(s)
		end
	end
	for _, k in keys.LIST do
		local run = runs[k.id]
		if run then
			local jump = string.match(k.id, "^shell%.session_%d$") ~= nil
			ui.command {
				id = k.id,
				title = keys.title(k),
				menu = k.menu,
				key = keys.key(k.id),
				reserved = k.reserved,
				run = function()
					local sidebar: any = boundary.load("@app/screens/shell/sidebar")
					if sidebar and sidebar.key_pressed then
						sidebar.key_pressed(jump)
					end
					run()
				end,
			}
			if k.rule then
				ui.command { separator = true, menu = k.menu }
			end
		end
	end

	local finished = ui.computed(function(): string?
		local s = route.session:get()
		if not s then
			return nil
		end
		for _, c in sessions.now:get().chats do
			if c.id == s.id and (c.status == "done" or c.status == "failed") then
				return c.id
			end
		end
		return nil
	end)
	ui.effect(function()
		local id = finished:get()
		if id == seen_told then
			return
		end
		seen_told = id
		if id then
			sessions.seen(id)
		end
	end)
	local was_signed_in = auth.signed_in:peek()
	ui.effect(function()
		local state = auth.state:get()
		if state == "signed_in" then
			was_signed_in = true
		elseif state == "signed_out" and was_signed_in then
			was_signed_in = false
			ui.invoke("app.onboard")
		end
	end)

	local root = ui.ref()
	local function window_w(): number
		return root.width or 1240
	end
	-- Whether the title bar stands over a wallpaper: a new chat's.
	local function art(): boolean
		return route.chat:get().name == "home" and appearance.showing:get() ~= "none"
	end
	local frosted = ui.computed(function(): number
		return if material.see_through() then 1 else 0
	end)
	return ui.column {
		ref = root,
		on_resize = function(size)
			fit.set_viewport(size.w - rail.W)
		end,
		id = "shell",
		on_aux_click = route.aux_click,
		theme = function()
			return ds.look.window_theme()
		end,
		provide = {
			appearance = ui.computed(function(): string
				local kind = ui.theme.kind()
				return if kind == "light" or kind == "high-contrast-light" then "light" else "dark"
			end),
			route = ui.computed(function(): { [string]: string }
				local c = route.current:get()
				return { name = c.name, session = c.session, page = c.page } :: any
			end),
		},
		w_full = true,
		h_full = true,
		relative = true,
		on_key = function(e): boolean
			local sidebar: any = boundary.load("@app/screens/shell/sidebar")
			if sidebar and sidebar.key_pressed then
				sidebar.key_pressed(string.match(e.key, "^[1-9]$") ~= nil and not (e.shift or e.alt or (e.ctrl and e.meta)))
			end
			local typing: any = boundary.load("@app/screens/chat/typing")
			if typing and typing.pill_key(e) then
				return true
			end
			if e.key == "Escape" and not (e.shift or e.cmd or e.alt or e.ctrl) then
				-- (A press on the bar's muted controls leaves the keyboard nowhere.)
				if route.current:peek().name == "settings" then
					route.leave_settings()
					return true
				end
				local store: any = boundary.load("@app/screens/chat/store")
				return store ~= nil and store.escape ~= nil and (store.escape :: any)() == true
			end
			-- A bare letter nothing took, with no text field holding the
			-- keyboard: the panel home's (B, F, T…), while it shows.
			local panel: any = boundary.load("@app/screens/panel")
			if panel and panel.home_key and (panel.home_key :: any)(e) == true then
				return true
			end
			if typing and typing.prediction_key and typing.prediction_key(e) then
				return true
			end
			if typing and typing.context_key and typing.context_key(e) then
				return true
			end
			if typing then
				typing.key(e)
			end
			return false
		end,
		on_focus = function()
			local panel: any = boundary.load("@app/screens/panel")
			if panel and panel.focus_moved then
				(panel.focus_moved :: any)()
			end
		end,
		bg = ui.tween(frosted, { from = "$zeron.window", to = "$background", duration = 320, ease = "outQuad" }),
		-- The chats: the sidebar, the page (its composer, a session's files),
		-- the rail and the title bar, still there under settings' panel.
		ui.column(arrival.frame_props({
			id = "shell-chats",
			w_full = true,
			h_full = true,
			relative = true,
			ui.row {
				grow = 1,
				min_h = 0,
				w_full = true,
				boundary.screen(boundary.named("shell.boundary.screen.app_rail"), "@app/screens/shell/rail", function(r): Node
					return r.Rail()
				end, { pass = true }),
				boundary.screen(boundary.named("shell.boundary.screen.sidebar"), "@app/screens/shell/sidebar", function(Sidebar): Node
					return Sidebar { collapsed = collapsed :: any, limit = sidebar_limit, direct = sidebar_direct, top = TITLE_H, card = false }
				end),
				boundary.screen(boundary.named("shell.boundary.screen.page"), "@app/screens/shell/page", function(Page): Node
					return Page { files = files, width = window_w }
				end),
			},
			if view.rail
				then ui.div {
					id = "shell-rail",
					absolute = true,
					left = ds.island.metrics().inset,
					bottom = ds.island.metrics().inset,
					boundary.screen(boundary.named("shell.boundary.screen.rail"), "@app/screens/shell/sidebar", function(Sidebar): Node
						return Sidebar { collapsed = collapsed :: any, island = true }
					end, { pass = true }),
				}
				else nil,
			boundary.screen(boundary.named("shell.boundary.screen.title_bar"), "@app/screens/shell/title_bar", function(TitleBar): Node
				return TitleBar { collapsed = collapsed :: any, files = files, art = art, caption_over_art = true }
			end, { pass = true }),
		})),
		-- A session's card, its row rested on (Zeron's hover card): over the
		-- window beside the row, one surface of the menus' glass blurring
		-- what's under it. (Not zgx's tooltip, whose popup frames it again
		-- and blurs nothing.)
		-- (An anchor at the window's corner, no box of its own: a layer the
		-- window's size, even one passing the pointer through, stands in
		-- front of everything for the pointer's cursor, and no resize edge
		-- or button showed its own.)
		ui.div {
			absolute = true,
			left = 0,
			top = 0,
			w = 0,
			h = 0,
			overflow = "visible",
			pointer_events = "none",
			ui.presence(function(): string
				local sidebar: any = boundary.load("@app/screens/shell/sidebar")
				local c = sidebar and sidebar.card:get()
				return if c then c.id else ""
			end, function(id: string): Node
				local sidebar: any = boundary.load("@app/screens/shell/sidebar")
				local at = sidebar and sidebar.card:peek()
				if id == "" or not at then
					return ui.div {}
				end
				local function chat(): any
					local now = sessions.now:get()
					for _, list in { now.chats, now.archived or {} } do
						for _, c in list do
							if c.id == id then
								return c
							end
						end
					end
					return nil
				end
				local function device(): (string?, boolean)
					local c = chat()
					for _, d in sessions.devices:get() do
						if c and d.id == c.device then
							return d.name, d.here or d.id == sessions.here:get()
						end
					end
					return nil, false
				end
				local card = ui.ref()
				-- (Its place on the card, not the region's root: what leaves is laid
				-- over what enters, and would take this one's offset on top of its own.)
				-- (A point, not the window's size, which stood in front of every resize edge's cursor; not 0, which a presence drops at once.)
				return ui.div {
					pointer_events = "none",
					w = 1,
					h = 1,
					overflow = "visible",
					ui.div {
						ref = card,
						absolute = true,
						left = at.x + at.w + 10,
						top = function(): number
							local h = card.height or 0
							return math.max(8, math.min(at.y, (root.height or 0) - h - 8))
						end,
						ds.SessionCard {
							session = id,
							title = function(): string
								local c = chat()
								return if c then c.title else ""
							end,
							time = function(): number?
								local c = chat()
								return if c then c.updated else nil
							end,
							look = function(): any
								local screen: any = boundary.load("@app/screens/shell/sidebar")
								local name = (device())
								return if screen and name then screen.device_look(name) else nil
							end,
							device = function(): string?
								return (device())
							end,
							here = function(): boolean
								local _, here = device()
								return here
							end,
							project = function(): string?
								local c = chat()
								if not c or not c.project then
									return nil
								end
								for _, p in sessions.projects:get() do
									if p.id == c.project then
										return p.name
									end
								end
								return nil
							end,
							branch = function(): string?
								local c = chat()
								return if c then c.branch else nil
							end,
						},
					},
				}
			end, {
				w_full = true,
				h_full = true,
				enter = motion.transition({ opacity = { 0, 1 }, duration = 140 }),
				exit = motion.transition({ opacity = 0, duration = 100 }),
			}),
		},
		boundary.screen(boundary.named("shell.boundary.screen.settings"), "@app/screens/shell/settings", function(settings): Node
			return settings.Panel()
		end, { pass = true }),
		-- What's said for a moment (a plugin's toast, a notice): over
		-- everything, once for the window.
		ds.toast.Host {},
		Instructions.Dialog(),
		Memory.Dialog(),
		-- A link's context menu (ds/menu_at: a span has no box to hang
		-- one from), once for the window.
		MenuAt.Host {},
		boundary.screen(boundary.named("shell.boundary.screen.update_watch"), "@app/screens/engine/update", function(update): Node
			return update.Watch()
		end, { pass = true }),
		ui.div {
			absolute = true,
			left = 0,
			top = 0,
			boundary.screen(boundary.named("shell.boundary.screen.search"), "@app/screens/shell/palette", function(Palette): Node
				return Palette()
			end),
			boundary.screen(boundary.named("shell.boundary.screen.new_project"), "@app/screens/shell/add_project", function(AddProject): Node
				return AddProject()
			end),
			require("@ds/pasted_text").Host(),
			boundary.screen(boundary.named("shell.boundary.screen.whats_new"), "@app/screens/shell/whats_new", function(whats_new): Node
				return whats_new.Dialog()
			end),
			boundary.screen(boundary.named("shell.boundary.screen.quick_capture"), "@app/screens/tasks/capture", function(capture): Node
				return capture.Overlay()
			end),
		},
	}
end
