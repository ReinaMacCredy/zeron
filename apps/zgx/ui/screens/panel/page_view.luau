--!strict
-- A browser tab's page, whoever shows it: the right panel (screens/panel/browser) or the stage (screens/panel/stage: a chat's card, or out of sight while the agent works). The page itself, what it reports and the one view of it are here; at most one place mounts `Page` for a tab at a time.

local api = require("@app/screens/panel/browser_api")
local state = require("@app/screens/panel/state")
local data = require("@app/screens/panel/browser_data")
local AgentPage = require("@app/screens/panel/agent_page")
local Presence = require("@app/screens/panel/browser_presence")
local PERSON_SCRIPT = require("@app/screens/panel/person_script")
local FRAME_SCRIPT = require("@app/screens/panel/frame_script")
local DIAG_SCRIPT = require("@app/screens/panel/diag_script")

local M = {}

M.titles = ui.state("panel_browser_titles", {} :: { [string]: string })
M.icons = ui.state("panel_browser_icons", {} :: { [string]: string })
export type Download = { id: string, name: string, phase: string, received: number?, total: number?, path: string?, why: string? }
M.downloads = ui.state("panel_browser_downloads", {} :: { [string]: { Download } })
local download_seq = 0

export type Load = { arrived: boolean?, committed: boolean?, crashed: boolean?, dismissed: boolean?, url: string? }
local loads = ui.state("panel_browser_loads", {} :: { [string]: Load })
local made_for = ui.state("panel_browser_profile", {} :: { [string]: string })
local heard = ui.state("panel_browser_heard", nil :: any)
local webs: { [string]: any } = {}
local zooms: { [string]: number } = {}
local recorded: { [string]: string } = {}

-- What the panel adds to the page while it shows the tab.
export type Hooks = {
	annotation: (value: any) -> (),
	committed: () -> (),
	finished: () -> (),
	open_url: ((url: string) -> ())?,
}
local hooks: { [string]: Hooks } = {}
function M.use(id: string, h: Hooks): () -> ()
	hooks[id] = h
	return function()
		if hooks[id] == h then
			hooks[id] = nil :: any
		end
	end
end

function M.has_page(web: any): boolean
	local u = web.url
	return type(u) == "string" and u ~= "" and u ~= "about:blank"
end

function M.page(id: string): any?
	return webs[id]
end

local function forget(id: string)
	webs[id] = nil
	zooms[id] = nil :: any
	recorded[id] = nil :: any
	loads:set_key(id, nil :: any)
end

-- The agent works on in a page nobody sees, a covered window's too: awake for the turn that uses it, and no longer.
local function rouse(id: string, web: any, peek: boolean?)
	local r = Presence.all(peek)[id]
	pcall(function()
		web:keep_awake(r ~= nil and r.held)
	end)
end
ui.effect(function()
	Presence.all()
	for id, web in webs do
		rouse(id, web)
	end
end)

function M.web(id: string, profile: string): any
	local was = made_for:peek()[id]
	local web = webs[id]
	if was and was ~= profile then
		local old = web or api.web(`panel-browser-{id}`)
		pcall(function()
			old:close()
		end)
		web = nil
		forget(id)
	end
	if not web then
		web = api.web(`panel-browser-{id}`, {
			profile = profile,
			messages = true,
			new_windows = true,
			inspectable = data.inspectable:peek(),
			isolated = { PERSON_SCRIPT, DIAG_SCRIPT, { source = FRAME_SCRIPT, all_frames = true } },
		})
		webs[id] = web
		-- (A view with none, as a stand-in's: Back into a kept page is then read as a new one.)
		pcall(function()
			web:decide_navigation(function(r: any): boolean
				if r.main_frame then
					pcall(ui.invoke, "browser_control.leaving", { tab = id, kind = r.kind })
				end
				return true
			end)
		end)
	end
	if was ~= profile then
		made_for:set_key(id, profile)
	end
	rouse(id, web, true)
	return web
end

local function kept(id: string, web: any, url: string): string
	return api.address(id, url, web.loading == true)
end

-- A tab's first page, asked for once; it loads as soon as something mounts the page.
function M.start(id: string, profile: string, url: string)
	local web = M.web(id, profile)
	if not M.has_page(web) then
		web:load(url)
	end
end

function M.close(id: string)
	local web = webs[id] or api.web(`panel-browser-{id}`)
	forget(id)
	pcall(function()
		web:close()
	end)
	M.titles:set_key(id, nil :: any)
	M.icons:set_key(id, nil :: any)
	pcall(ui.invoke, "browser_control.closed", { tab = id })
end

local function note(id: string, change: (Load) -> ())
	local now = table.clone(loads:peek()[id] or {})
	change(now)
	loads:set_key(id, now)
end
-- Whether the tab has had a page: a new one on its way does not take it from the screen.
function M.arrived(id: string): boolean
	local load = loads:get()[id]
	return load ~= nil and load.arrived == true
end
function M.failed(id: string): boolean
	local web = webs[id]
	local load = (loads:get()[id] or {}) :: Load
	if not web or not M.has_page(web) or web.error == nil or load.dismissed then
		return false
	end
	return load.crashed == true or not load.committed
end
function M.failed_url(id: string): string?
	local load = loads:peek()[id]
	return if load then load.url else nil
end
function M.dismiss(id: string): boolean
	if not M.failed(id) then
		return false
	end
	note(id, function(load)
		load.dismissed = true
	end)
	return true
end

function M.change_download(id: string, did: string, edit: ((Download) -> Download)?)
	local now = M.downloads:peek()[id] or {}
	local next: { Download } = {}
	for _, one in now do
		if one.id ~= did then
			table.insert(next, one)
		elseif edit then
			table.insert(next, edit(table.clone(one)))
		end
	end
	M.downloads:set_key(id, if #next > 0 then next else nil :: any)
end
local function take_download(id: string, d: any)
	download_seq += 1
	local did = `{os.time()}-{download_seq}`
	local name = if type(d.name) == "string" and d.name ~= "" then d.name else ui.t("panel.browser.download.untitled"):get()
	local now = table.clone(M.downloads:peek()[id] or {})
	table.insert(now, { id = did, name = name, phase = "asking" })
	M.downloads:set_key(id, now)
	local ok, promise = pcall(function(): any
		return d:ask({
			on_progress = function(received: number, total: number?)
				M.change_download(id, did, function(one: Download): Download
					one.phase = "saving"
					one.received, one.total = received, total
					return one
				end)
			end,
			on_finish = function(done: boolean, err: string?)
				M.change_download(id, did, function(one: Download): Download
					one.phase = if done then "saved" else "failed"
					one.why = if done then nil else err
					return one
				end)
			end,
		})
	end)
	if not ok or not promise then
		M.change_download(id, did, nil)
		return
	end
	promise:after(function(file: any)
		if type(file) ~= "table" then
			M.change_download(id, did, nil)
			return
		end
		M.change_download(id, did, function(one: Download): Download
			if one.phase == "asking" then
				one.phase = "saving"
			end
			one.path = file.path
			if type(file.name) == "string" and file.name ~= "" then
				one.name = file.name
			end
			return one
		end)
	end, function()
		M.change_download(id, did, nil)
	end)
end

local ICON_JS = "(() => { const link = document.querySelector('link[rel~=\"icon\"]'); return link ? link.href : new URL('/favicon.ico', location.href).href; })()"
local function find_icon(id: string, web: any, profile: string)
	web:eval(ICON_JS, function(value: any, err: string?)
		if err or type(value) ~= "string" or not api.allowed(value) then
			if M.icons:peek()[id] then
				M.icons:set_key(id, nil :: any)
			end
			return
		end
		ui.call("favicon.fetch", { url = value }):after(function(path: any)
			local now = if type(path) == "string" and path ~= "" then path else nil
			if M.icons:peek()[id] ~= now then
				M.icons:set_key(id, now :: any)
			end
			local u = web.url
			if now and type(u) == "string" then
				data.set_icon(profile, kept(id, web, u), now)
			end
		end, function() end)
	end)
end

-- The key of the panel that has the tab.
function M.home(id: string): string?
	for key, s in state.sessions:peek() do
		for _, t in s.tabs do
			if t.id == id then
				return key
			end
		end
	end
	return nil
end

local function site(web: any): string?
	local u = web.url
	return if type(u) == "string" then api.host_of(u) else nil
end

export type PageProps = {
	tab: string,
	profile: string,
	-- How much smaller the page is drawn, to keep one width wherever it shows; nil: as wide as its room.
	fit: (() -> number?)?,
}
-- How many points one of the page's pixels takes.
function M.scale(id: string, fit: (() -> number?)?): number
	local web = webs[id]
	return ((if fit then fit() else nil) or 1) * (if web then data.zoom_of(site(web)) else 1)
end

M.Page = ui.component(function(props: PageProps): Node
	local id, profile, fit = props.tab, props.profile, props.fit
	local web = M.web(id, profile)
	local home = M.home(id)
	local tab = if home then state.find(home, id) else nil
	if tab and tab.url and not M.has_page(web) then
		local url = tab.url
		ui.after(0, function()
			if webs[id] == web then
				M.start(id, profile, url)
			end
		end)
	end

	ui.effect(function()
		local z = data.zoom_of(site(web))
		if z ~= (zooms[id] or 1) then
			zooms[id] = z
			pcall(function()
				web:zoom(z)
			end)
		end
	end)
	ui.effect(function()
		local t = web.title
		local u = web.url
		if type(t) == "string" and t ~= "" and type(u) == "string" then
			data.retitle(profile, kept(id, web, u), t)
		end
	end)
	ui.effect(function()
		local u = web.url
		if type(u) ~= "string" or u == "" or u == "about:blank" then
			return
		end
		local keep = kept(id, web, u)
		local key = M.home(id)
		if key then
			state.set_url(key, id, keep)
		end
		if recorded[id] == u then
			return
		end
		recorded[id] = u
		ui.after(0, function()
			if M.has_page(web) and not web.error then
				local t = web.title
				data.visit(profile, keep, if type(t) == "string" then t else nil)
			end
		end)
	end)
	ui.effect(function()
		local t = web.title
		local next_title = if type(t) == "string" and t ~= "" then t else nil
		if M.titles:peek()[id] ~= next_title then
			M.titles:set_key(id, next_title :: any)
		end
	end)

	return api.view {
		id = `panel-browser-page-{id}`,
		label = ui.t("panel.browser.web_page"),
		web = web,
		w_full = true,
		grow = 1,
		min_h = 0,
		zoom = function(): number
			return (if fit then fit() else nil) or 1
		end,
		on_message = function(value: any, _origin: string, main_frame: boolean)
			heard:set({ value = value, main_frame = main_frame })
			if type(value) ~= "table" then
				return
			end
			if not main_frame then
				if value.kind == "zeron.frame" or value.kind == "zeron.frame_gone" then
					AgentPage.frame(id, value)
				end
			elseif value.kind == "zeron.person" then
				Presence.take(id)
			elseif value.kind == "zeron.annotation" and hooks[id] then
				hooks[id].annotation(value)
			end
		end,
		on_error = function(url: string, _why: string)
			if url == "" then
				note(id, function(load)
					load.crashed = true
				end)
			end
		end,
		on_navigate = function(e: any)
			if type(e) ~= "table" then
				return
			end
			if e.kind == "started" then
				note(id, function(load)
					load.committed, load.crashed, load.dismissed = false, false, false
				end)
			elseif e.kind == "committed" then
				note(id, function(load)
					load.arrived, load.committed = true, true
				end)
				AgentPage.frames_reset(id)
				Presence.navigated(id)
				pcall(ui.invoke, "browser_control.moved", { tab = id, url = if type(e.url) == "string" then e.url else web.url })
				if hooks[id] then
					hooks[id].committed()
				end
			elseif e.kind == "failed" and type(e.url) == "string" and e.url ~= "" then
				note(id, function(load)
					load.url = e.url
				end)
				AgentPage.failed(id, e.url, web.error)
			elseif e.kind == "finished" then
				if hooks[id] then
					hooks[id].finished()
				end
				find_icon(id, web, profile)
			end
		end,
		on_download = function(d: any)
			if not AgentPage.download(id, d, web.url) then
				take_download(id, d)
			end
		end,
		on_dialog = function(d: any)
			AgentPage.dialog(id, d)
		end,
		on_choose_files = function(f: any)
			AgentPage.choose(id, f)
		end,
		on_new_window = function(url: string)
			local key = M.home(id)
			if not key or AgentPage.popup(key, id, url) or not api.allowed(url) then
				return
			end
			local open = if hooks[id] then hooks[id].open_url else nil
			if open then
				open(url)
			elseif not hooks[id] then
				-- (The chat's card has no tabs to open it beside.)
				web:load(url)
			end
		end,
	}
end)

return M
