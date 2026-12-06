-- A terminal tab: a shell on the session's device, in its folder, through the engine's terminal calls (src/terminal.rs), drawn by zgx's terminal.

local ds = require("@ds")
local locale = require("@ds/locale")
local state = require("@app/screens/panel/state")
local api = require("@app/screens/panel/terminal_api")
local files_paths = require("@app/screens/files/paths")
local sessions = require("@account/sessions")

type Tab = state.Tab

local function run_text(text: string): string
	text = string.gsub(text, "\r\n?", "\n")
	text = string.gsub(text, "%c", function(c: string): string
		return if c == "\n" or c == "\t" then c else ""
	end)
	return (string.gsub(text, "\n+$", ""))
end

-- The chat page's composer, if it's there (a fixture mounts the panel alone): a terminal's selection rides its next message.
local chat_shared: any = (function(): any
	local ok, shared = pcall(function(): any
		return (require :: any)("@app/screens/chat/shared")
	end)
	return if ok and shared and type(shared.set_terminal_quote) == "function" then shared else nil
end)()

-- What's selected in it once a drag ends, nil when cleared: zgx's `term.selection` (nil on a zgx without it).
local function selection_of(term: any): string?
	local ok, text = pcall(function(): any
		return term.selection
	end)
	return if ok and type(text) == "string" then text else nil
end

local M = {}

local target_of = files_paths.target_of

local function session_of(tab_id: string): any?
	local ok, t = pcall(api.term, tab_id)
	return if ok then t else nil
end

function M.title(tab: Tab): string?
	local t = session_of(tab.id)
	if not t then
		return nil
	end
	local ok, title = pcall(function()
		return t.title
	end)
	return if ok and type(title) == "string" and title ~= "" then title else nil
end

function M.label(tab: Tab): string
	if tab.title and tab.title ~= "" then
		return tab.title
	end
	return M.title(tab) or ui.t("panel.tab.terminal", { n = tab.n or 1 }):get()
end

function M.where(chat: string?): string?
	if not chat then
		return nil
	end
	for _, c in sessions.now:get().chats do
		if c.id == chat then
			local folder = if c.work_path then string.match(c.work_path, "([^/\\]+)[/\\]*$") else nil
			if folder and folder ~= "" then
				return folder
			end
			local branch = c.live_branch or c.branch
			return if branch and branch ~= "" then branch else nil
		end
	end
	return nil
end

function M.closing(tab: Tab, done: (boolean) -> ())
	if not tab.terminal then
		done(false)
		return
	end
	api.status(tab.terminal, tab.device):after(function(s: any)
		done(s ~= nil and s.busy == true)
	end, function()
		done(true)
	end)
end

function M.close(tab: Tab)
	local t = session_of(tab.id)
	if t then
		pcall(function()
			t:close()
		end)
	end
	if tab.terminal then
		api.close(tab.terminal, tab.device):after(function() end, function() end)
	end
end

local watching: { [string]: boolean } = {}

-- Only the action's own report settles its row, and the latest wins, as gpui's `exit_codes`.
local function watch_run(id: string, terminal: string, device: string?, after: string?, tail: string?)
	if not after and watching[id] then
		return
	end
	watching[id] = true
	local function over(unknown: boolean)
		watching[id] = nil
		local run = state.runs:peek()[id]
		if unknown and run and run.code == nil then
			state.runs:set_key(id, { unknown = true })
		end
	end
	api.run_report(terminal, device, after, tail):after(function(r: any)
		if not state.runs:peek()[id] then
			watching[id] = nil
		elseif r.code ~= nil then
			state.runs:set_key(id, { code = r.code })
		end
		if r.gone or r.exited then
			over(r.gone)
		elseif watching[id] then
			watch_run(id, terminal, device, r.after, r.tail)
		end
	end, function()
		over(true)
	end)
end

function M.watch(tab: Tab)
	if tab.terminal and state.runs:peek()[tab.id] then
		watch_run(tab.id, tab.terminal, tab.device)
	end
end

export type Props = { key: string, tab: string, project: any?, session: any?, [any]: any }

M.Terminal = ui.component(function(props: Props): Node
	local key, id = props.key, props.tab
	local function tab(): Tab?
		state.of(key)
		return state.find(key, id)
	end
	local failed = ui.use_state(nil :: { key: string?, text: string? }?)
	local t0 = tab()
	ui.after(0, function()
	if t0 and t0.terminal and state.runs:peek()[id] then
		watch_run(id, t0.terminal, t0.device)
	end
	if t0 and not t0.command then
		local target = target_of(props.project, props.session)
		if not target and (string.sub(key, 1, 5) == "page:" or key == state.NO_PROJECT) then
			target = { chat = key }
		end
		if not target then
			failed:set({ key = "panel.terminal.no_session" })
		else
			local function fail(err: any)
				local m = if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
				if m == "offline" then
					failed:set({ key = "panel.terminal.offline" })
				elseif string.find(string.lower(m), "unknown method", 1, true) then
					failed:set({ key = "panel.terminal.update" })
				else
					failed:set({ text = m })
				end
			end
			local known = t0.terminal
			local run = t0.run
			if not known and run then
				local home_api = require("@app/screens/panel/home_api")
				state.runs:set_key(id, {})
				local function never_ran(err: any)
					state.runs:set_key(id, { code = -1 })
					fail(err)
				end
				home_api.run_action(run.space, run.chat, run.device, run.action):after(function(terminal: string)
					if not state.find(key, id) then
						api.close(terminal, run.device):after(function() end, function() end)
						return
					end
					state.set_terminal(key, id, terminal, run.device, nil)
					watch_run(id, terminal, run.device)
					api.command(terminal, run.device):after(function(command: string)
						if state.find(key, id) then
							state.set_terminal(key, id, terminal, run.device, command)
						end
					end, never_ran)
				end, never_ran)
			elseif known then
				api.command(known, target.device):after(function(command: string)
					state.set_terminal(key, id, known, target.device, command)
				end, fail)
			else
				api.start(target):after(function(r: any)
					state.set_terminal(key, id, nil, target.device, r.command, r.claim)
					api.claimed(r.claim):after(function(terminal: string)
						local now = state.find(key, id)
						if now then
							state.set_terminal(key, id, terminal, now.device, now.command)
							api.command(terminal, target.device):after(function(command: string)
								local still = state.find(key, id)
								if still then
									state.set_terminal(key, id, terminal, still.device, command)
								end
							end, function() end)
						else
							api.close(terminal, target.device):after(function() end, function() end)
						end
					end, function() end)
				end, fail)
			end
		end
	end
	end)
	local function kind(): string
		if failed:get() then
			return "failed"
		end
		local t = tab()
		return if t and t.command then "ready" else "opening"
	end
	return ui.column {
		id = `panel-terminal-{id}`,
		w_full = true,
		grow = 1,
		min_h = 0,
		ui.presence(kind, function(which: string): Node
			if which == "failed" then
				local why = failed:peek()
				return ds.EmptyState {
					icon = "terminal",
					size = "sm",
					fill = true,
					title = ui.t("panel.terminal.failed") :: any,
					body = (if why and why.key then ui.t(why.key) else (if why then why.text else nil) or "") :: any,
				}
			elseif which == "opening" then
				return ui.column { w_full = true, grow = 1 }
			end
			local t = tab() :: Tab
			local term = api.term(id, {
				command = t.command,
				cwd = "~",
			})
			-- A reply's shell block (Run): pasted as a paste, then Enter. Once
			-- only. One line goes once the shell is up (it says where it is or
			-- what it's called, else after 2 s). Several wait for the shell to
			-- bracket pastes, as it does at its prompt: unbracketed, each line
			-- runs as it arrives. Not within 6 s, it isn't sent.
			if t.input then
				local text = run_text(t.input :: string)
				local done = false
				local function run(send: boolean)
					if done then
						return
					end
					done = true
					state.patch(key, id, { input = false })
					if not send then
						ds.toast.show { title = locale.s("panel.terminal.run_lines"), tone = "warning" }
						return
					end
					pcall(function()
						term:paste(text)
						term:input("\r")
					end)
				end
				if string.find(text, "\n", 1, true) then
					local waited = 0
					local function check()
						local ok, on = pcall(function(): any
							return term:bracketed_paste()
						end)
						if ok and on == true then
							run(true)
						elseif waited >= 6000 then
							run(false)
						elseif not done then
							waited += 200
							ui.after(200, check)
						end
					end
					check()
				else
					ui.effect(function()
						local ok, up = pcall(function(): boolean
							return term.pwd ~= nil or term.title ~= nil
						end)
						if ok and up then
							ui.after(0, function()
								run(true)
							end)
						end
					end)
					ui.after(2000, function()
						run(true)
					end)
				end
			end
			-- (Staged on the chat shown, as gpui's `share_selection` stages it on the chat focused.)
			local shared = chat_shared
			if shared then
				local was: string? = nil
				ui.effect(function()
					local text = selection_of(term)
					if text ~= was then
						was = text
						shared.set_terminal_quote(text)
					end
				end)
			end
			-- The keyboard, when a person opened or turned to this tab.
			ui.on_cleanup(state.focuser(props.key, id, function()
				if term and term.focus then
					term:focus()
				end
			end))
			return ui.column {
				w_full = true,
				grow = 1,
				min_h = 0,
				px = "$space.2",
				pt = "$space.2",
				api.view {
					term = term,
					label = ui.t("panel.terminal.label"),
					relative = true,
					w_full = true,
					grow = 1,
					min_h = 0,
				},
			}
		end, { w_full = true, grow = 1, min_h = 0 }),
	}
end)

return M
