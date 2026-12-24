--!strict

local ds = require("@ds")
local api = require("@app/screens/panel/browser_api")
local state = require("@app/screens/panel/state")

local M = {}

local held: { [string]: any } = {}
local agent: { [string]: boolean } = {}
local presence = ui.shared("browser_presence", nil :: any)
local asking = ui.state("panel_agent_page_dialog", {} :: { [string]: any })
local seq = 0
local MAX_DOWNLOAD = 200 * 1024 * 1024
local frames: { [string]: { [string]: boolean } } = {}

local function agent_holds(tab: string): boolean
	local ok, yes = pcall(ui.call_sync, "browser_control.held", { tab = tab })
	return ok and yes == true
end

function M.dialog(tab: string, d: any)
	local was = held[tab]
	if was then
		pcall(function()
			was:cancel()
		end)
	end
	held[tab] = d
	agent[tab] = agent_holds(tab)
	local info = {
		tab = tab,
		kind = d.kind,
		message = if type(d.message) == "string" then d.message else "",
		default_text = d.default_text,
		origin = d.origin,
	}
	asking:set_key(tab, info)
	pcall(ui.invoke, "browser_control.dialog", info)
end

function M.answer(tab: string, accept: boolean, text: string?): boolean
	local d = held[tab]
	if not d then
		return false
	end
	held[tab] = nil
	agent[tab] = nil
	asking:set_key(tab, nil)
	pcall(ui.invoke, "browser_control.dialog_closed", { tab = tab })
	pcall(function()
		if accept then
			d:ok(text)
		else
			d:cancel()
		end
	end)
	return true
end

ui.effect(function()
	local all = presence:get()
	for tab in held do
		local r = if type(all) == "table" then all[tab] else nil
		if agent[tab] and not (r and r.held == true) then
			M.answer(tab, false)
		end
	end
end)

function M.choose(tab: string, f: any)
	if agent_holds(tab) then
		f:cancel()
		pcall(ui.invoke, "browser_control.chooser", { tab = tab })
		return
	end
	if f.folder then
		ui.open_folder():after(function(folder: any)
			if folder then
				f:choose(folder)
			else
				f:cancel()
			end
		end, function()
			f:cancel()
		end)
		return
	end
	ui.open_files({ multiple = f.multiple }):after(function(files: any)
		if type(files) == "table" and #files > 0 then
			f:choose(files)
		else
			f:cancel()
		end
	end, function()
		f:cancel()
	end)
end

local function shown_panel(key: string): boolean
	local ok, view = pcall(require :: any, "@app/screens/shell/view")
	local chat = string.match(key, "^chat:(.+)$")
	return ok and chat ~= nil and view.panels:peek()[chat] == true
end

-- A tab of the agent's in the panel. It takes the front only from `beside`, another tab of the agent's: what the person has in front there stays.
function M.open_tab(key: string, url: string, owner: string?, beside: string?): string
	local session = state.sessions:peek()[key]
	local front = if session then session.active else nil
	local id = ""
	ui.batch(function()
		id = state.open(key, "browser", { url = url, owner = owner })
		if (front ~= nil and front ~= beside) or (front == nil and shown_panel(key)) then
			state.activate(key, front, false)
		end
	end)
	return id
end

function M.popup(key: string, tab: string, url: string): boolean
	if not api.allowed(url) or not agent_holds(tab) then
		return false
	end
	local ok, room = pcall(ui.call_sync, "browser_control.room", { tab = tab })
	if not (ok and room == true) then
		pcall(ui.invoke, "browser_control.popup_blocked", { tab = tab, url = url })
		return true
	end
	local opener = state.find(key, tab)
	local id = M.open_tab(key, url, if opener then opener.owner else nil, tab)
	pcall(ui.invoke, "browser_control.popup", { tab = tab, new = id, url = url })
	return true
end

function M.download(tab: string, d: any, page: string?): boolean
	if not agent_holds(tab) then
		return false
	end
	seq += 1
	local id = `{os.time()}-{seq}`
	local name = if type(d.name) == "string" and d.name ~= "" then d.name else "download"
	local function tell(phase: string, path: string?, why: string?)
		pcall(ui.invoke, "browser_control.download", { tab = tab, id = id, name = name, phase = phase, path = path, why = why })
	end
	local roomy, full = pcall(ui.call_sync, "browser_control.download_room", { tab = tab, size = d.size, url = d.url, final = d.final_url, page = page })
	if roomy and type(full) == "string" then
		pcall(function()
			d:cancel()
		end)
		tell("failed", nil, full)
		return true
	end
	if type(d.size) == "number" and d.size > MAX_DOWNLOAD then
		pcall(function()
			d:cancel()
		end)
		tell("failed", nil, "over 200 MB, so it was not saved")
		return true
	end
	tell("saving")
	local over, ended = false, false
	local ok, promise = pcall(function(): any
		return d:save_temp({
			on_progress = function(received: number, total: number?): boolean?
				if received > MAX_DOWNLOAD or (total ~= nil and total > MAX_DOWNLOAD) then
					over = true
					return false
				end
				if not agent_holds(tab) then
					ended = true
					return false
				end
				return nil
			end,
		})
	end)
	if not ok or not promise then
		tell("failed", nil, if ok then "not saved" else tostring(promise))
		return true
	end
	promise:after(function(file: any)
		if type(file) == "table" and type(file.path) == "string" then
			tell("saved", file.path)
		else
			tell(
				"failed",
				nil,
				if over
					then "over 200 MB, so it was stopped and removed"
					elseif ended then "the agent's hold on the tab ended, so it was stopped"
					else "the download stopped"
			)
		end
	end, function(err: any)
		tell("failed", nil, tostring(err))
	end)
	return true
end

function M.frame(tab: string, value: any)
	if type(value.id) ~= "string" then
		return
	end
	local live = frames[tab] or {}
	frames[tab] = live
	live[value.id] = if value.kind == "zeron.frame" then value.reached == true else nil
end

function M.frames_reset(tab: string)
	frames[tab] = nil
end

function M.reached_frames(tab: string): number
	local count = 0
	for _, reached in frames[tab] or {} do
		if reached then
			count += 1
		end
	end
	return count
end

function M.failed(tab: string, url: string?, why: string?)
	pcall(ui.invoke, "browser_control.nav_failed", { tab = tab, url = url or "", error = why or "navigation failed" })
end

function M.Bar(tab: string): Node
	local typed = ui.use_state("")
	local function now(): any
		return asking:get()[tab]
	end
	return ui.show(function(): boolean
		return now() ~= nil
	end, ui.column {
		w_full = true,
		p = "$space.3",
		gap = "$space.2",
		bg = "$background",
		border_sides = { 0, 0, 1, 0 },
		border_color = "$zeron.divider.subtle",
		ui.text {
			function(): string
				local d = now()
				return if d then ui.t("panel.browser.page_dialog.says", { origin = d.origin or "" }):get() else ""
			end,
			literal = true,
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		},
		ui.text {
			function(): string
				local d = now()
				return if d then d.message else ""
			end,
			literal = true,
			text_size = "$font.size.sm",
			color = "$text.primary",
		},
		ui.show(function(): boolean
			local d = now()
			return d ~= nil and d.kind == "prompt"
		end, ds.TextField { value = typed, size = "sm" }),
		ui.row {
			gap = "$space.2",
			justify = "end",
			ui.show(function(): boolean
				local d = now()
				return d ~= nil and d.kind ~= "alert"
			end, ds.Button {
				tone = "ghost",
				size = "sm",
				on_click = function()
					M.answer(tab, false)
				end,
				ui.text { ui.t("common.cancel") },
			}),
			ds.Button {
				size = "sm",
				on_click = function()
					local d = now()
					M.answer(tab, true, if d and d.kind == "prompt" then typed:peek() else nil)
					typed:set("")
				end,
				ui.text { ui.t("panel.browser.page_dialog.ok") },
			},
		},
	})
end

return M
