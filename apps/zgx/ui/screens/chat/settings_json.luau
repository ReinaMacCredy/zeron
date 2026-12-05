--!strict
local sessions = require("@account/sessions")
local banner = require("@ds/banner")
local Button = require("@ds/button")
local CodeEditor = require("@ds/code_editor")
local locale = require("@ds/locale")

local M = {}

export type File = {
	path: string,
	loaded: string,
	text: string,
	hash: string?,
	unreadable: string?,
	saving: boolean?,
	saved: boolean?,
	conflict: { hash: string?, text: string? }?,
	keep: { hash: string? }?,
	error: string?,
}
export type Target = { id: string, device: string, remote: boolean, claude: boolean }

M.host = nil :: any
M.view = nil :: any
M.files = ui.state("chat_settings_json_files", {} :: { [string]: File })
M.where = ui.state("chat_settings_json_where", {} :: { [string]: string })
M.target = ui.state("chat_settings_json_target", nil :: Target?)
M.key = ui.state("chat_settings_json_key", nil :: string?)
M.text = ui.state("chat_settings_json_text", "")
M.read_error = ui.state("chat_settings_json_read_error", nil :: string?)
M.fresh = ui.state("chat_settings_json_fresh", false)

do
	local now: { [string]: File } = {}
	for k, f in M.files:peek() do
		local copy = table.clone(f)
		copy.saving = nil
		now[k] = copy
	end
	M.files:set(now)
end

local current = {}
local forcing: string? = nil
local seq = 0
local sent: { [string]: number } = {}
local heard: { [string]: number } = {}

local function g(n: number): any
	return ui.raw(n, "gpui's /config panel")
end

local function message(err: any): string
	return tostring(if type(err) == "table" then err.message or err.error or "" else err)
end

function M.text_of(k: string?): string
	if not k then
		return ""
	end
	if M.key:peek() == k then
		return M.text:peek()
	end
	local f = M.files:peek()[k]
	return if f then f.text else ""
end

function M.dirty(k: string?): boolean
	local f = if k then M.files:peek()[k] else nil
	return f ~= nil and M.text_of(k) ~= f.loaded
end

function M.check(text: string): string?
	if not pcall(ui.json.decode, text) then
		return "invalid"
	end
	return if string.match(text, "^%s*(.)") == "{" then nil else "not_object"
end

local function update(k: string, fn: (File) -> ())
	local blank: File = { path = "", loaded = "", text = "" }
	local f: File = table.clone(M.files:peek()[k] or blank)
	fn(f)
	M.files:set_key({ k }, f)
end

function M.set_target(args: { chat: string?, device: string?, space: string?, claude: boolean? })
	local here = (sessions.now:peek() :: any).here
	local remote = args.device ~= nil and args.device ~= here
	local device = if remote then args.device :: string else "here"
	local whom = if args.chat then `chat:{args.chat}` elseif args.space then `space:{args.space}` else "home"
	local id = `{device}|{whom}`
	local claude = args.claude == true
	local now = M.target:peek()
	current = {}
	forcing = nil
	ui.batch(function()
		M.fresh:set(false)
		M.read_error:set(nil)
		if now and now.id == id then
			if now.claude ~= claude then
				M.target:set({ id = id, device = device, remote = remote, claude = claude })
			end
			return
		end
		M.target:set({ id = id, device = device, remote = remote, claude = claude })
		M.key:set(nil)
		M.text:set("")
	end)
end

local function land(t: Target, r: any, forced: string?, n: number)
	local k = `{t.device}|{r.path}`
	local f = M.files:peek()[k]
	local now = M.text_of(k)
	local force = forced ~= nil and forced == now
	local clean = f == nil or now == f.loaded
	local old = not force and ((sent[k] or 0) > n or (heard[k] or 0) > n)
	local body: string? = if r.status == "read" then r.text or "" elseif r.status == "missing" then "" else nil
	ui.batch(function()
		update(k, function(file: File)
			file.path = r.path
			if r.status == "unreadable" then
				file.unreadable = r.reason or ""
				return
			end
			file.unreadable = nil
			if old or body == nil then
				return
			end
			local disk: string = body :: string
			if clean or force then
				if force or disk ~= file.loaded or r.hash ~= file.hash then
					file.saved = nil
				end
				file.loaded, file.text, file.hash = disk, disk, r.hash
				file.conflict, file.keep, file.error = nil, nil, nil
			elseif disk == now then
				file.loaded, file.hash = disk, r.hash
				file.conflict, file.keep = nil, nil
			end
		end)
		M.where:set_key({ t.id }, k)
		M.read_error:set(nil)
		M.fresh:set(true)
		if M.key:peek() ~= k or ((clean or force) and not old) then
			M.key:set(k)
			M.text:set(M.files:peek()[k].text)
		end
	end)
end

local function fetch(force: boolean)
	local t = M.target:peek()
	if not t or not t.claude or not M.host then
		return
	end
	seq += 1
	local n = seq
	local mine = {}
	current = mine
	if force then
		forcing = M.text:peek()
	elseif forcing ~= M.text:peek() then
		forcing = nil
	end
	local forced = forcing
	M.read_error:set(nil)
	M.host.settings_read():after(function(r: any)
		if mine == current then
			forcing = nil
			land(t, r, forced, n)
		end
	end, function(err: any)
		if mine == current then
			forcing = nil
			M.read_error:set(message(err))
		end
	end)
end

function M.read()
	fetch(false)
end

function M.reread()
	if M.key:peek() then
		fetch(false)
	end
end

function M.reload()
	fetch(true)
end

local function allowed(against: string?): boolean
	if not M.fresh:get() then
		return false
	end
	local k = M.key:peek()
	local f = if k then M.files:get()[k] else nil
	if not k or not f or f.saving or f.unreadable or (against == nil and f.conflict) then
		return false
	end
	local text = M.text:get()
	if text == (against or f.loaded) or M.check(text) ~= nil then
		return false
	end
	return not (M.view and (M.view:get() or {}).writing)
end

function M.can_save(): boolean
	return allowed(nil)
end

local function write(k: string, hash: string?)
	local text = M.text_of(k)
	seq += 1
	sent[k] = seq
	update(k, function(f: File)
		f.saving, f.error = true, nil
	end)
	M.host.settings_write({ text = text, hash = hash }):after(function(r: any)
		seq += 1
		heard[k] = seq
		local landed = r.status == "written" or (r.status == "changed" and r.text == text)
		if landed and M.key:peek() == k then
			M.read_error:set(nil)
		end
		update(k, function(f: File)
			f.saving = nil
			if landed then
				f.loaded, f.hash, f.conflict, f.keep = text, r.hash, nil, nil
				f.saved = M.text_of(k) == text
			elseif r.status == "changed" then
				f.conflict = { hash = r.hash, text = r.text }
			else
				f.error = r.reason or r.status
			end
		end)
	end, function(err: any)
		update(k, function(f: File)
			f.saving = nil
			f.error = message(err)
		end)
	end)
end

function M.save()
	if not M.can_save() or not M.host then
		return
	end
	local k = M.key:peek() :: string
	local f = M.files:peek()[k]
	write(k, if f.keep then f.keep.hash else f.hash)
end

function M.keep_mine()
	local k = M.key:peek()
	local f = if k then M.files:peek()[k] else nil
	if not k or not f or not f.conflict or not M.host then
		return
	end
	local hash, disk = f.conflict.hash, f.conflict.text
	if disk ~= nil and M.text_of(k) == disk then
		update(k, function(file: File)
			file.loaded, file.hash, file.conflict, file.keep, file.saved = disk, hash, nil, nil, nil
		end)
		return
	end
	if not allowed(disk or "") then
		return
	end
	update(k, function(file: File)
		file.conflict, file.keep = nil, { hash = hash }
	end)
	write(k, hash)
end

function M.discard()
	local k = M.key:peek()
	local f = if k then M.files:peek()[k] else nil
	if not k or not f or f.saving then
		return
	end
	ui.batch(function()
		update(k, function(file: File)
			file.text, file.conflict, file.keep, file.saved, file.error = file.loaded, nil, nil, nil, nil
		end)
		M.text:set(f.loaded)
	end)
	if f.conflict or f.keep then
		M.read()
	end
end

function M.shown_dirty(): boolean
	local t = M.target:get()
	local k = M.key:get() or (if t then M.where:get()[t.id] else nil)
	local f = if k then M.files:get()[k] else nil
	if not f then
		return false
	end
	local text = if M.key:get() == k then M.text:get() else f.text
	return text ~= f.loaded
end

local function device_line(): string
	local t = M.target:get()
	if not t or not t.remote then
		return ui.t("chat.config_panel.settings_json.sub_here"):get()
	end
	for _, d in (sessions.now:get() :: any).devices or {} do
		if d.id == t.device and d.name and d.name ~= "" then
			return ui.t("chat.config_panel.settings_json.sub_device", { device = d.name }):get()
		end
	end
	return ui.t("chat.config_panel.settings_json.sub_remote"):get()
end

local function file(): File?
	local k = M.key:get()
	return if k then M.files:get()[k] else nil
end

local function status(): (string, boolean)
	local f = file()
	if not f then
		return "", false
	end
	local text = M.text:get()
	if f.error then
		return f.error, true
	end
	local failed = M.read_error:get()
	if failed then
		return ui.t("chat.config_panel.settings_json.read_failed", { error = failed }):get(), true
	elseif not M.fresh:get() then
		return ui.t("chat.config_panel.settings_json.reading"):get(), false
	end
	if text == f.loaded then
		if f.saved then
			return ui.t("chat.config_panel.settings_json.saved"):get(), false
		elseif f.hash == nil then
			return ui.t("chat.config_panel.settings_json.missing"):get(), false
		end
		return "", false
	end
	local wrong = M.check(text)
	if wrong then
		return ui.t(`chat.config_panel.settings_json.{wrong}`):get(), true
	end
	return ui.t("chat.config_panel.settings_json.unsaved"):get(), false
end

local function line(id: string, text: () -> string, retry: (() -> ())?): Node
	return ui.row {
		id = id,
		w_full = true,
		gap = g(10),
		py = g(16),
		items = "center",
		ui.text { text, grow = 1, min_w = 0, text_size = g(12.5), color = "$text.tertiary", wrap = true },
		if retry
			then Button {
				id = "claude-settings-retry",
				size = "sm",
				tone = "secondary",
				on_click = retry,
				ui.t("common.try_again"),
			}
			else nil,
	}
end

function M.Pane(props: { on_leave: () -> (), selected: () -> boolean }): Node
	if props.selected() and not M.fresh:peek() then
		ui.after(0, M.read)
	end
	ui.effect(function()
		local text = M.text:get()
		local k = M.key:peek()
		local f = if k then M.files:peek()[k] else nil
		if k and f and f.text ~= text then
			update(k, function(file: File)
				file.text, file.saved = text, nil
				if file.error and not file.saving then
					file.error = nil
				end
			end)
		end
	end)
	local body = ui.switch(function(): string
		local f = file()
		if f and f.unreadable then
			return "unreadable"
		elseif f then
			return "editor"
		elseif M.read_error:get() then
			return "failed"
		end
		return "reading"
	end, {
		reading = line("claude-settings-reading", function(): string
			return ui.t("chat.config_panel.settings_json.reading"):get()
		end),
		failed = line("claude-settings-failed", function(): string
			return ui.t("chat.config_panel.settings_json.read_failed", { error = M.read_error:get() or "" }):get()
		end, M.read),
		unreadable = line("claude-settings-unreadable", function(): string
			local f = file()
			return if f then f.unreadable or "" else ""
		end, M.read),
		editor = CodeEditor {
			value = M.text,
			language = "json",
			line_numbers = true,
			status = false,
			label = "settings.json",
			escape_hint = locale.s("chat.config_panel.settings_json.escape_hint"),
			on_save = function()
				M.save()
			end,
			grow = 1,
			min_h = 0,
			w_full = true,
			border = 1,
			border_color = "$border",
			rounded = g(10),
			overflow = "hidden",
		},
	})
	return ui.column {
		id = "claude-config-settings",
		grow = 1,
		min_h = 0,
		w_full = true,
		px = g(14),
		pt = g(10),
		pb = g(10),
		gap = g(8),
		ui.column {
			w_full = true,
			shrink = 0,
			ui.text {
				id = "claude-settings-path",
				function(): string
					local f = file()
					return if f then f.path else "settings.json"
				end,
				font = "$font.mono",
				weight = "$font.weight.semibold",
				text_size = g(12.5),
				color = "$text.primary",
				wrap = false,
				truncate = true,
			},
			ui.text { id = "claude-settings-sub", device_line, text_size = g(11.5), color = "$text.tertiary", wrap = true },
		},
		ui.column { grow = 1, min_h = 0, w_full = true, body },
		ui.show(function(): boolean
			local f = file()
			return f ~= nil and f.conflict ~= nil and not f.unreadable
		end, function(): Node
			return ui.column {
				id = "claude-settings-conflict",
				w_full = true,
				shrink = 0,
				banner.Callout {
					tone = "warning",
					title = ui.t("chat.config_panel.settings_json.conflict"),
					actions = {
						{ label = ui.t("chat.config_panel.settings_json.keep_mine") :: any, on_click = M.keep_mine },
						{ label = ui.t("common.reload") :: any, primary = true, on_click = M.reload },
					},
				},
			}
		end),
		ui.text { ui.t("chat.config_panel.settings_json.note"), shrink = 0, text_size = g(11.5), color = "$text.tertiary", wrap = true },
		ui.show(function(): boolean
			local f = file()
			return f ~= nil and not f.unreadable
		end, function(): Node
			return ui.row {
				w_full = true,
				shrink = 0,
				gap = g(8),
				min_h = g(30),
				items = "center",
				ui.text {
					id = "claude-settings-status",
					function(): string
						return (status())
					end,
					grow = 1,
					min_w = 0,
					text_size = g(12),
					color = function(): string
						local _, bad = status()
						return if bad then "$danger" else "$text.secondary"
					end,
					wrap = true,
				},
				ui.show(function(): boolean
					return M.read_error:get() ~= nil or not M.fresh:get()
				end, function(): Node
					return Button {
						id = "claude-settings-again",
						size = "sm",
						tone = "secondary",
						on_click = function()
							M.read()
						end,
						ui.t("common.try_again"),
					}
				end),
				ui.show(function(): boolean
					local f = file()
					return f ~= nil and M.text:get() ~= f.loaded
				end, function(): Node
					return Button {
						id = "claude-settings-discard",
						size = "sm",
						tone = "secondary",
						disabled = function(): boolean
							local f = file()
							return f ~= nil and f.saving == true
						end,
						on_click = function()
							M.discard()
							props.on_leave()
						end,
						ui.t("common.discard"),
					}
				end),
				Button {
					id = "claude-settings-save",
					size = "sm",
					busy = function(): boolean
						local f = file()
						return f ~= nil and f.saving == true
					end,
					disabled = function(): boolean
						return not M.can_save()
					end,
					on_click = function()
						M.save()
					end,
					ui.t("chat.config_panel.save"),
				},
			}
		end),
	}
end

return M
