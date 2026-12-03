--!strict
local state = require("@app/screens/panel/state")
local AUTOMATION = require("@app/screens/panel/automation_script")
local AgentPage = require("@app/screens/panel/agent_page")
local presence = require("@app/screens/panel/browser_presence")

local requests = ui.shared("browser_control", nil :: any)

local function optional(path: string): any?
	local ok, found = pcall(function(): any
		return (require :: any)(path)
	end)
	return if ok then found else nil
end

local function answer(seq: number, fields: { [string]: any })
	fields.seq = seq
	pcall(ui.invoke, "browser_control.answer", fields)
end

local function shown_chat(): string?
	local route = optional("@app/screens/shell/route")
	local session = if route and route.session then route.session:peek() else nil
	if type(session) == "table" then
		return session.id
	end
	return if type(session) == "string" then session else nil
end

local function page(tab: string): any?
	local browser = optional("@app/screens/panel/browser")
	return if browser and browser.page then browser.page(tab) else nil
end

local function probe(seq: number, chat: string)
	local key = state.key(chat) :: string
	local session = state.sessions:peek()[key]
	local shown = shown_chat() == chat
	local tabs, all = {}, {}
	for _, t in (if session then session.tabs else {}) :: { any } do
		table.insert(all, t.id)
		if t.kind == "browser" then
			local web = page(t.id)
			table.insert(tabs, {
				tab = t.id,
				url = if web and web.url ~= "" then web.url else t.url,
				title = if web then web.title else "",
				loading = if web then web.loading == true else true,
				selected = shown and session ~= nil and session.active == t.id,
			})
		end
	end
	answer(seq, { tabs = tabs, all = all, shown = shown })
end

local function handle(m: any)
	local seq: number = m.seq
	local key = state.key(m.chat) :: string
	if m.op == "probe" then
		probe(seq, m.chat)
	elseif m.op == "open" then
		local id = state.open(key, "browser", { url = m.url })
		local view = optional("@app/screens/shell/view")
		if view and view.set_files then
			view.set_files(true)
		end
		answer(seq, { tab = { tab = id, url = m.url, title = "", loading = true, selected = true } })
	else
		local web = page(m.tab)
		if not web then
			answer(seq, { error = "The tab's page is not ready; show the tab in the panel and try again." })
		elseif m.op == "navigate" then
			web:load(m.url)
			state.set_url(key, m.tab, m.url)
			answer(seq, { value = "{}" })
		elseif m.op == "history" then
			if m.how == "back" then
				web:back()
			elseif m.how == "forward" then
				web:forward()
			else
				web:reload()
			end
			answer(seq, { value = "{}" })
		elseif m.op == "close" then
			local browser = optional("@app/screens/panel/browser")
			local tab = state.find(key, m.tab)
			if browser and browser.close and tab then
				browser.close(tab)
			end
			state.close(key, m.tab)
			answer(seq, { value = "{}" })
		elseif m.op == "dialog" then
			if AgentPage.answer(m.tab, m.accept == true, if type(m.text) == "string" then m.text else nil) then
				answer(seq, { value = "{}" })
			else
				answer(seq, { error = "No dialog is open on this page." })
			end
		elseif m.op == "screenshot" then
			local ok, promise = pcall(function(): any
				return web:snapshot_png()
			end)
			if not ok or not promise then
				answer(seq, { error = if ok then "The page gave no picture." else tostring(promise) })
			else
				promise:after(function(png: any)
					answer(seq, { png = if type(png) == "string" then png else "" })
				end, function(err: any)
					answer(seq, { error = tostring(err) })
				end)
			end
		elseif m.op == "page" then
			local script = string.gsub(AUTOMATION, "__REQUEST__", function(): string
				return m.request
			end)
			presence.act(m, web, function()
				web:eval(script, function(value: any, err: string?)
					if err then
						answer(seq, { error = err })
					else
						answer(seq, { value = value })
					end
				end)
			end)
		else
			answer(seq, { error = "Unknown browser operation." })
		end
	end
end

pcall(ui.invoke, "browser_control.ready", nil)

ui.effect(function()
	local m = requests:get()
	if type(m) ~= "table" or type(m.seq) ~= "number" or type(m.chat) ~= "string" then
		return
	end
	ui.after(0, function()
		if ui.call_sync("browser_control.take", m.seq) == true then
			handle(m)
		end
	end)
end)

return {}
