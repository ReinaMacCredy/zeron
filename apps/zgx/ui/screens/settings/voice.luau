-- Settings → Voice: dictation, as the shipping app's page has it (crates/ui
-- dictation/model.rs): turning it on downloads the speech model the first time,
-- then the microphone, the shortcut, and the model to remove. Above it, the
-- Voice built-in's switch (screens/plugins/builtins: off, no microphone and
-- no shortcut) and Codex's voice conversation (gpui's `codexVoice`,
-- `codexVoiceDevice`: this device, or another of yours that can stream
-- audio to Codex there, and the style; kept for a call, none in zgx yet).

local host = require("@app/screens/settings/host")
local ds = require("@ds")
local toast = require("@ds/toast")
local Shortcut = require("@ds/shortcut_recorder")
local prefs = require("@app/screens/settings/prefs")
local people = require("@ds/people")
local search = require("@app/screens/settings/search")
local visits = require("@app/screens/settings/visits")
local keys = require("@app/screens/shell/keys")
local dictation = require("@app/screens/chat/dictation")
local Builtins = require("@app/screens/plugins/builtins")

local M = {}

M.ID = "voice"
M.TITLE = "Voice"
local SHORTCUT = "shell.dictate"

search.index(M.ID, ui.t("settings.voice.title"), ui.t("settings.voice.terms"), {
	{ key = "feature_voice", title = ui.t("settings.features.voice.label"), terms = ui.t("settings.features.voice.terms") },
	{ key = "device", title = ui.t("settings.voice.device.label"), section = ui.t("settings.voice.conversation"), terms = ui.t("settings.voice.device.terms") },
	{ key = "style", title = ui.t("settings.voice.style.label"), section = ui.t("settings.voice.conversation"), terms = ui.t("settings.voice.style.terms") },
	{ key = "dictation", title = ui.t("settings.voice.dictation.label") },
	{ key = "microphone", title = ui.t("settings.voice.microphone") },
	{ key = "shortcut", title = ui.t("settings.voice.shortcut.label") },
	{ key = "model", title = ui.t("settings.voice.model.title") },
})

-- Codex's voice: "" its default and this device.
M.codex_voice = ui.persist("codex_voice", "")
M.codex_voice_device = ui.persist("codex_voice_device", "")
-- (gpui's `zeron_proto::voice::DEFAULT_VOICES`, until a live session names its own.)
M.VOICES = { "juniper", "maple", "spruce", "ember", "vale", "breeze", "arbor", "sol", "cove" }
-- Your other devices that can stream voice to Codex (src/voice.rs `voice.remote`).
local remote = ui.state("settings_voice_remote", {} :: { [string]: boolean })

-- The models on offer, as the host lists them: { id, name, size,
-- languages, installed }, the default first.
local models = ui.state("settings_voice_models", {} :: { any })
local supported = ui.state("settings_voice_supported", true)
local function chosen(): any?
	local list, want = models:get(), prefs.dictation_model:get()
	for _, m in list do
		if m.id == want then return m end
	end
	return list[1]
end
local installed = ui.computed(function(): boolean
	local m = chosen()
	return m ~= nil and m.installed
end)
local size = ui.computed(function(): number
	local m = chosen()
	return if m then m.size else 0
end)
local inputs = ui.state("settings_voice_inputs", {} :: { any })
local on = ui.state("settings_voice_on", false)

local function refresh()
	host.call("dictation.call", { op = "status" }):after(function(s: any)
		ui.batch(function()
			models:set(s.models or {})
			supported:set(s.supported ~= false)
		end)
	end, function() end)
	host.call("dictation.call", { op = "inputs" }):after(function(list: any)
		inputs:set(list)
	end, function() end)
end
local function refused(err: any)
	toast.show {
		title = ui.t("settings.voice.couldnt"):get(),
		body = if type(err) == "table" and err.message then tostring(err.message) elseif err ~= nil then tostring(err) else nil,
		tone = "warning",
	}
end
local function mb(bytes: number): string
	return string.format("%.0f", bytes / 1e6)
end
local function weight(bytes: number): string
	return if bytes >= 1e9
		then ui.t("settings.voice.model.gb", { n = string.format("%.1f", bytes / 1e9) }):get()
		else ui.t("settings.voice.model.mb", { n = mb(bytes) }):get()
end

local fetching = ui.state("settings_voice_fetching", "")
local switching = ui.state("settings_voice_switching", false)
ui.effect(function()
	local now = (prefs.dictation:get() and installed:get()) or (switching:get() and fetching:get() ~= "")
	if on:peek() ~= now then
		on:set(now)
	end
end)
ui.effect(function()
	local s = dictation.state:get()
	local id = fetching:peek()
	if s.phase == "downloading" or id == "" then
		return
	end
	ui.batch(function()
		fetching:set("")
		switching:set(false)
		if s.phase == "ready" then
			prefs.dictation_model:set(id)
			prefs.dictation:set(true)
		elseif s.phase == "download_failed" then
			refused({ message = s.error })
		end
	end)
	refresh()
end)
local function download(id: string, from_switch: boolean?)
	ui.batch(function()
		fetching:set(id)
		switching:set(from_switch == true)
	end)
	host.call("dictation.call", { op = "download", model = id }):after(function() end, function(err: any)
		ui.batch(function()
			fetching:set("")
			switching:set(false)
		end)
		refused(err)
	end)
end
local function cancel_download()
	host.call("dictation.call", { op = "cancel" }):after(function() end, refused)
end
local function flip(want: boolean)
	local m = chosen()
	if fetching:peek() ~= "" and switching:peek() and not want then
		cancel_download()
	elseif installed:peek() or not want then
		prefs.dictation:set(want)
	elseif m then
		download(m.id, true)
	end
end
local function remove(id: string)
	host.call("dictation.call", { op = "remove", model = id }):after(function()
		local list = table.clone(models:peek())
		for i, m in list do
			if m.id == id then
				list[i] = table.clone(m)
				list[i].installed, list[i].present = false, false
			end
		end
		ui.batch(function()
			local was = chosen()
			models:set(list)
			if was and was.id == id then
				local other: any = nil
				for _, m in list do
					if m.installed then other = m; break end
				end
				if other then
					prefs.dictation_model:set(other.id)
				else
					prefs.dictation:set(false)
				end
			end
		end)
	end, refused)
end

local function row(key: string, props: any): Node
	return search.anchor(key, ds.Settings.Row(props))
end
local function microphones(): { any }
	local saved = prefs.dictation_input:get()
	local options = { { value = "system", label = ui.t("settings.voice.system_default"):get() } }
	local listed = saved == "system"
	for _, d in inputs:get() do
		table.insert(options, { value = d.id, label = d.name })
		listed = listed or d.id == saved
	end
	if not listed then
		table.insert(options, { value = saved, label = ui.t("settings.voice.disconnected"):get() })
	end
	return options
end

-- Codex voice's devices (gpui's `set_hosts`): this one, then each other of yours, usable when online with remote voice.
local function voice_hosts(): { any }
	local function t(key: string): string
		return ui.t(`settings.voice.device.{key}`):get()
	end
	local out = { { value = "", label = t("this"), description = t("local") } }
	local ok, sessions = pcall(require, "@account/sessions")
	local now = if ok then (sessions :: any).now:get() else nil
	local saved = M.codex_voice_device:get()
	local found = saved == ""
	for _, d in (now and now.devices) or {} do
		if not d.here and not d.cloud then
			local compatible = remote:get()[d.id] == true
			local detail = if d.online == false then t("offline") elseif not compatible then t("update") else t("available")
			table.insert(out, { value = d.id, label = d.name, description = detail, disabled = d.online == false or not compatible })
			found = found or d.id == saved
		end
	end
	if not found then
		table.insert(out, { value = saved, label = t("unavailable"), description = t("choose"), disabled = true })
	end
	return out
end
local function voice_styles(): { any }
	local function named(v: string): string
		return string.upper(string.sub(v, 1, 1)) .. string.sub(v, 2)
	end
	local out = { { value = "", label = ui.t("settings.voice.style.default"):get() } }
	local saved = M.codex_voice:get()
	local found = saved == ""
	for _, v in M.VOICES do
		table.insert(out, { value = v, label = named(v) })
		found = found or v == saved
	end
	if not found then
		table.insert(out, { value = saved, label = named(saved) })
	end
	return out
end
-- Which of your other devices can stream voice (asked as the page opens and as they change).
local function ask_remote()
	local ok, sessions = pcall(require, "@account/sessions")
	local now = if ok then (sessions :: any).now:get() else nil
	local ids = {}
	for _, d in (now and now.devices) or {} do
		if not d.here then
			table.insert(ids, d.id)
		end
	end
	if #ids == 0 then
		return
	end
	local asked, p = pcall(host.call, "voice.remote", { ids = ids })
	if asked and p then
		p:after(function(v: any)
			if type(v) == "table" then
				remote:set(v)
			end
		end, function() end)
	end
end
-- A model's line: its size, how many languages it speaks, and whether it's
-- slow here (on the CPU).
local function about(m: any): string
	if not supported:get() then
		return ui.t("settings.voice.model.unsupported"):get()
	end
	return ui.t(if m.slow then "settings.voice.model.about_slow" else "settings.voice.model.about", { size = weight(m.size), n = #(m.languages or {}) }):get()
end
local function model_action(m: () -> any?): Node
	local function getting(): boolean
		local now = m()
		return now ~= nil and fetching:get() == now.id
	end
	return ui.row {
		gap = "$space.2",
		ui.show(getting, ds.Button { ui.t("common.cancel"), tone = "secondary", size = "sm", on_click = cancel_download }),
		ui.show(function(): boolean
			local now = m()
			return now ~= nil and not getting() and not now.installed and supported:get()
		end, ds.Button {
			ui.t("settings.voice.model.download"), tone = "secondary", size = "sm",
			disabled = function(): boolean return fetching:get() ~= "" end,
			on_click = function() download(m().id) end,
		}),
		ui.show(function(): boolean
			local now = m()
			return now ~= nil and not getting() and (now.installed or now.present == true)
		end, ds.Button {
			ui.t("settings.voice.model.remove"), tone = "secondary", size = "sm",
			on_click = function() remove(m().id) end,
		}),
	}
end
local function progress(m: any): string?
	local s = dictation.state:get()
	if fetching:get() ~= m.id or s.phase ~= "downloading" then
		return nil
	end
	return ui.t("settings.voice.model.downloading", { done = weight(s.bytes or 0), total = weight(s.total or m.size) }):get()
end

local function holds(): string
	local m = chosen()
	return if m and m.memory then weight(m.memory) else ""
end
local function name(): string
	local m = chosen()
	return if m then m.name else ""
end
local keep_choices = {
	{ value = 0, key = "settings.voice.keep.instant" },
	{ value = 15, key = "settings.voice.keep.s15" },
	{ value = 60, key = "settings.voice.keep.m1" },
	{ value = 300, key = "settings.voice.keep.m5" },
	{ value = 900, key = "settings.voice.keep.m15" },
	{ value = 3600, key = "settings.voice.keep.h1" },
	{ value = -1, key = "settings.voice.keep.always" },
}
local function keep_row(): Node
	return ui.show(installed, ds.Settings.Group {
		ds.Settings.Row {
			label = ui.t("settings.voice.keep.label"),
			description = function(): string
				return ui.t("settings.voice.keep.description", { name = name(), memory = holds() }):get()
			end,
			control = ds.Select {
				value = prefs.dictation_keep,
				name = ui.t("settings.voice.keep.label"),
				options = function(): { any }
					local list = {}
					for _, c in keep_choices do
						table.insert(list, { value = c.value, label = ui.t(c.key):get() })
					end
					return list
				end,
				w = 200,
			},
		},
	})
end

local ROUND = { moondream = true }
local function marks(list: { string }, size: number): Node
	local overlap = math.floor(size * 0.3)
	local cut = { x = size - overlap + size / 2, r = size / 2 + 1.5 }
	local items: { Node } = {}
	for i, name in list do
		local whole = ROUND[name] == true
		local held: { [any]: any } = {
			w = size,
			h = size,
			shrink = 0,
			rounded = "$radius.full",
			overflow = "hidden",
			items = "center",
			justify = "center",
			bg = if whole then nil else "$zeron.mark.bg",
			border = if whole then nil else 1,
			border_color = if whole then nil else "$zeron.mark.border",
			ds.Mark { name = name, size = if whole then size else size * 0.62, bare = true },
		}
		if i < #list then
			people.cut_into(held, size, cut)
		end
		table.insert(items, ui.div {
			shrink = 0,
			ml = if i == 1 then 0 else ui.raw(-overlap, "marks overlap by a third, as faces do"),
			ui.column(held),
		})
	end
	return ui.row { shrink = 0, items = "center", table.unpack(items) }
end
local function lead(m: () -> any): Node?
	local list = m().marks or {}
	if #list == 0 then return nil end
	local size = 32
	return ui.row {
		w = ui.raw(2 * size - math.floor(size * 0.3), "two overlapping marks, on every row"),
		shrink = 0,
		marks(list, size),
	}
end

local function model_rows(): Node
	return search.anchor("model", ds.Settings.Section {
		title = ui.t("settings.voice.model.title"),
		ds.Settings.Each(models, function(_, _, now: any): Node
			local function m(): any return now:get() end
			local function in_use(): boolean
				local active = chosen()
				return active ~= nil and active.id == m().id and m().installed
			end
			return ds.Settings.Row {
				lead = lead(m),
				label = function(): string return m().name end,
				badge = ui.show(in_use, ds.Badge { ui.t("settings.voice.model.in_use"), size = "sm" }),
				description = function(): string return progress(m()) or about(m()) end,
				control = ui.row {
					gap = "$space.2",
					items = "center",
					ui.show(function(): boolean return m().installed and not in_use() end, ds.Button {
						ui.t("settings.voice.model.use"), tone = "secondary", size = "sm",
						on_click = function() prefs.dictation_model:set(m().id) end,
					}),
					model_action(m),
				},
			}
		end, { key = function(m: any): string return m.id end }),
		keep_row(),
	})
end

function M.view(): Node
	visits.once(M.ID, refresh)
	ui.effect(ask_remote)
	return ds.Settings.Page {
		title = ui.t("settings.voice.title"),
		description = ui.t("settings.voice.description"),
		search.anchor("feature_voice", Builtins.Row("voice")),
		ds.Settings.Section {
			title = ui.t("settings.voice.conversation"),
			ds.Settings.Group {
				row("device", {
					label = ui.t("settings.voice.device.label"),
					description = ui.t("settings.voice.device.hint"),
					control = ds.Select { value = M.codex_voice_device, options = voice_hosts, name = ui.t("settings.voice.device.label"), w = 200 },
				}),
				row("style", {
					label = ui.t("settings.voice.style.label"),
					description = ui.t("settings.voice.style.hint"),
					control = ds.Select { value = M.codex_voice, options = voice_styles, name = ui.t("settings.voice.style.label"), w = 200 },
				}),
			},
		},
		ds.Settings.Section {
			title = ui.t("settings.voice.dictation.section"),
			ds.Settings.Group {
				row("dictation", {
					label = ui.t("settings.voice.dictation.label"),
					description = function(): string
						if not supported:get() then
							return ui.t("settings.voice.model.unsupported"):get()
						elseif not installed:get() then
							return ui.t("settings.voice.dictation.needs_download", { total = weight(size:get()) }):get()
						end
						return ui.t("settings.voice.dictation.description"):get()
					end,
					control = ds.Switch { value = on, label = ui.t("settings.voice.dictation.label"), on_change = flip },
				}),
				search.anchor(
					"microphone",
					ui.div {
						w_full = true,
						opacity = function()
							return if on:get() then 1 else "$zeron.disabled"
						end,
						disabled = function()
							return not on:get()
						end,
						ds.Settings.Row {
							label = ui.t("settings.voice.microphone"),
							control = ds.Select { value = prefs.dictation_input, options = microphones, name = ui.t("settings.voice.microphone"), w = 200 },
						},
					}
				),
				row("shortcut", {
					label = ui.t("settings.voice.shortcut.label"),
					description = ui.t("settings.voice.shortcut.description"),
					control = Shortcut.Recorder {
						value = function(): string
							return keys.combo(SHORTCUT)
						end,
						label = ui.t("settings.voice.shortcut.label") :: any,
						on_change = function(combo: string)
							local owner = keys.owner(combo, SHORTCUT)
							local taken = if owner then keys.get(owner) else nil
							if owner then
								refused({ message = ui.t("settings.shortcuts.taken", { keys = Shortcut.shown(combo), name = if taken then keys.title(taken) else owner }):get() })
								return
							end
							keys.bind(SHORTCUT, combo)
						end,
					},
				}),
			},
		},
		model_rows(),
	}
end

return M
