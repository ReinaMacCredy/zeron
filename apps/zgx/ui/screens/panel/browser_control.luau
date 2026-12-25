--!strict
local state = require("@app/screens/panel/state")
local AUTOMATION = require("@app/screens/panel/automation_script")
local data = require("@app/screens/panel/browser_data")
local AgentPage = require("@app/screens/panel/agent_page")
local Pages = require("@app/screens/panel/page_view")
local presence = require("@app/screens/panel/browser_presence")
local Stage = require("@app/screens/panel/stage")

-- A page that gives no picture by then has none: its passwords are shown again.
local SHOT_MS, PICTURE_MS = 10000, 1500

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

local page = Pages.page

local function home(chat: string, tab: string): string
	local own = state.key(chat) :: string
	if state.find(own, tab) then
		return own
	end
	for key, s in state.sessions:peek() do
		for _, t in s.tabs do
			if t.id == tab and t.owner == chat then
				return key
			end
		end
	end
	return own
end

local function probe(seq: number, chat: string, hosts: { string })
	local own = state.key(chat) :: string
	local front = shown_chat()
	local front_key = if front then state.key(front) else nil
	local host = nil
	for i, h in hosts do
		if h == front then
			host = i
			break
		end
	end
	local tabs, all = {}, {}
	for key, session in state.sessions:peek() do
		for _, t in session.tabs do
			if (key == own and t.owner == nil) or t.owner == chat then
				table.insert(all, t.id)
				if t.kind == "browser" then
					local web = page(t.id)
					table.insert(tabs, {
						tab = t.id,
						hosted = key ~= own,
						url = if web and web.url ~= "" then web.url else t.url,
						title = if web then web.title else "",
						loading = if web then web.loading == true else true,
						selected = key == front_key and session.active == t.id,
					})
				end
			end
		end
	end
	answer(seq, { tabs = tabs, all = all, shown = front == chat, host = host })
end

-- The page with its passwords hidden, as `take` gives it (its picture, by `key` of the answer).
local function shoot(m: any, web: any, limit: number, settle: number, key: string, take: () -> any)
	local seq: number = m.seq
	local function run(request: string, done: (any?, string?) -> ())
		local script = string.gsub(AUTOMATION, "__REQUEST__", function(): string
			return request
		end)
		web:eval(script, function(value: any, err: string?)
			local ok, read = pcall(ui.json.decode, if type(value) == "string" then value else "")
			if err or not ok or type(read) ~= "table" then
				done(nil, err or "The page could not be read.")
			elseif read.error then
				done(nil, read.error)
			else
				done(read, nil)
			end
		end)
	end
	local function href(read: any): string?
		return if read.needs then read.needs.url else read.href
	end
	run(m.mask, function(masked: any?, err: string?)
		if not masked then
			answer(seq, { error = err })
			return
		end
		if masked.needs then
			answer(seq, { before = href(masked), after = href(masked) })
			return
		end
		if AgentPage.reached_frames(m.tab) > (tonumber(masked.frames) or 0) then
			run(m.unmask, function()
				answer(seq, { error = "This page has a frame the screenshot cannot read (another site's frame, or one inside a closed shadow root), so no screenshot was taken; use state instead." })
			end)
			return
		end
		local over = false
		local function finish(picture: any, failed: string?)
			if over then
				return
			end
			over = true
			run(m.unmask, function(after: any?, err2: string?)
				if failed or not after then
					answer(seq, { error = failed or err2 })
				elseif after.clean ~= true or AgentPage.reached_frames(m.tab) > (tonumber(after.frames) or 0) then
					answer(seq, { error = "A frame the screenshot cannot read appeared while it was taken; no image was sent. Use state instead." })
				else
					answer(seq, { [key] = picture, before = href(masked), after = href(after) })
				end
			end)
		end
		ui.after(limit, function()
			finish(nil, "The page gave no picture.")
		end)
		ui.after(settle, function()
			local ok, promise = pcall(take)
			if not ok or not promise then
				finish(nil, if ok then "The page gave no picture." else tostring(promise))
				return
			end
			promise:after(function(picture: any)
				finish(picture, nil)
			end, function(e: any)
				finish(nil, tostring(e))
			end)
		end)
	end)
end

local function handle(m: any)
	local seq: number = m.seq
	local key = state.key(m.chat) :: string
	if m.op == "probe" then
		probe(seq, m.chat, if type(m.hosts) == "table" then m.hosts else {})
	elseif m.op == "drop" then
		local browser = optional("@app/screens/panel/browser")
		local close = if type(m.close) == "table" then m.close else {}
		local hand = if type(m.hand) == "table" then m.hand else {}
		local gone, kept = {}, {}
		for at, s in state.sessions:peek() do
			for _, t in s.tabs do
				if t.owner == m.chat or (at == key and t.owner == nil) then
					if table.find(close, t.id) then
						table.insert(gone, { key = at, tab = t })
					elseif t.owner == m.chat and table.find(hand, t.id) then
						table.insert(kept, { key = at, id = t.id })
					end
				end
			end
		end
		for _, g in gone do
			if browser and browser.close then
				browser.close(g.tab)
			end
			state.close(g.key, g.tab.id, true)
		end
		for _, k in kept do
			state.disown(k.key, k.id)
		end
		answer(seq, { value = "{}" })
	elseif m.op == "open" then
		local into = if type(m.host) == "string" then state.key(m.host) :: string else key
		local id = AgentPage.open_tab(into, m.url, if into ~= key then m.chat else nil, presence.tab_of(m.chat, true))
		local profile = data.profile()
		if profile then
			Pages.start(id, profile, m.url)
		end
		answer(seq, { tab = { tab = id, url = m.url, title = "", loading = true, selected = state.of(into).active == id, hosted = into ~= key } })
	else
		key = home(m.chat, m.tab)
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
			state.close(key, m.tab, key ~= state.key(m.chat))
			answer(seq, { value = "{}" })
		elseif m.op == "dialog" then
			if AgentPage.answer(m.tab, m.accept == true, if type(m.text) == "string" then m.text else nil) then
				answer(seq, { value = "{}" })
			else
				answer(seq, { error = "No dialog is open on this page." })
			end
		elseif m.op == "screenshot" then
			shoot(m, web, SHOT_MS, 50, "png", function(): any
				return web:snapshot_png()
			end)
		elseif m.op == "picture" then
			shoot(m, web, PICTURE_MS, 0, "picture", function(): any
				return web:snapshot()
			end)
		elseif m.op == "fill" then
			local function run(request: string, values: string?, done: (string) -> ())
				local script = string.gsub(AUTOMATION, "__REQUEST__", function(): string
					return request
				end)
				if values then
					script = string.gsub(script, "__VALUES__", function(): string
						return values
					end)
				end
				web:eval(script, function(value: any, _err: string?)
					local ok, read = pcall(ui.json.decode, if type(value) == "string" then value else "")
					done(if ok and type(read) == "table" and type(read.outcome) == "string" then read.outcome else "unknown")
				end)
			end
			if web.isolated ~= true then
				answer(seq, { outcome = "gone" })
				return
			end
			run(m.check, nil, function(now: string)
				local open = now == "ready" or now == "rejected" or now == "filled"
				if not open or ui.call_sync("browser_control.still", seq) ~= true then
					answer(seq, { outcome = if open then "gone" else now })
					return
				end
				local values = ui.call_sync("browser_control.typed", { card = m.card, tab = m.tab, url = web.url })
				if type(values) ~= "string" then
					answer(seq, { outcome = "elsewhere" })
					return
				end
				run(m.fill, values, function(sent: string)
					if sent ~= "sent" then
						answer(seq, { outcome = sent })
						return
					end
					-- (A page's own script may put a field back as it was, a moment later.)
					ui.after(80, function()
						run(m.check, nil, function(left: string)
							answer(seq, { outcome = if left == "rejected" then "rejected" else "filled" })
						end)
					end)
				end)
			end)
		elseif m.op == "page" then
			local script = string.gsub(AUTOMATION, "__REQUEST__", function(): string
				return m.request
			end)
			presence.act(m, web, Stage.holder(m.tab) ~= "park", function()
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

-- (A new message stops the timers of those before it: what is not taken yet comes again with it.)
ui.effect(function()
	local due = requests:get()
	for _, m in if type(due) == "table" then due else {} do
		if type(m) == "table" and type(m.seq) == "number" and type(m.chat) == "string" then
			ui.after(0, function()
				if ui.call_sync("browser_control.take", m.seq) == true then
					handle(m)
				end
			end)
		end
	end
end)

return {}
