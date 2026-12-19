-- This Mac's preferences, as Settings sets them, kept across launches: the shipping app's device-local ones (crates/ui settings.rs, ui-settings.json), read by wha

local PrivateText = require("@ds/private_text")
local host = require("@app/screens/settings/host")

local M = {}

M.send_with = ui.persist("settings_send_with", "enter")
M.follow_up = ui.persist("settings_follow_up", "queue")
-- Settings → Git: where a new chat runs, "local" or "worktree" (a pick in the composer is that chat's alone).
M.new_chat_checkout = ui.persist("settings_new_chat_checkout", "local")
-- Settings → Voice: dictation on (the shipping app's `dictation_enabled`, off
-- by default), and the microphone it hears ("system" for the system's).
M.dictation = ui.persist("settings_dictation", false)
M.dictation_input = ui.persist("settings_dictation_input", "system")
M.dictation_model = ui.persist("settings_dictation_model", "")
M.dictation_keep = ui.persist("settings_dictation_keep", 300)
M.escape_stops = ui.persist("settings_escape_stops", false)
M.close_panel_with_last_tab = ui.persist("settings_close_panel_with_last_tab", true)
M.compact_transcript = ui.persist("settings_compact_transcript", false)
M.mission_defaults = ui.persist("settings_mission_defaults", { same_agents = false, approve = true, size = "medium" })
-- (Told to the host, which lays a reply being written out compact only while
-- the transcript shows it so: src/chat.rs `compact_shown`.)
local compact_shown = ui.shared("chat.compact", false)
ui.effect(function()
	compact_shown:set(M.compact_transcript:get())
end)
M.sync_tabs = ui.persist("settings_sync_tabs", false)
M.copy_on_select = ui.persist("settings_copy_on_select", false)
local copy_on_select_shown = ui.shared("selection.copy_on_select", false)
ui.effect(function()
	copy_on_select_shown:set(M.copy_on_select:get())
end)
M.font_smoothing = ui.persist("settings_font_smoothing", true)
local font_smoothing_shown = ui.shared("appearance.font_smoothing", true)
ui.effect(function()
	font_smoothing_shown:set(M.font_smoothing:get())
end)
M.open_links = ui.persist("settings_open_links", "zeron")
M.hide_emails = PrivateText.hidden

M.autosave = ui.persist("settings_files_autosave", false)
M.autosave_delay = ui.persist("settings_files_autosave_delay", 900)
M.word_wrap = ui.persist("settings_files_word_wrap", false)
M.show_all_files = ui.persist("settings_files_show_all", false)
function M.AUTOSAVE_DELAYS(): { { value: number, label: string } }
	local function ms(n: number): string
		return ui.t("settings.prefs.milliseconds", { n = n }):get()
	end
	local function s(n: string): string
		return ui.t("settings.prefs.seconds", { n = n }):get()
	end
	return {
		{ value = 300, label = ms(300) },
		{ value = 600, label = ms(600) },
		{ value = 900, label = ms(900) },
		{ value = 1500, label = s("1.5") },
		{ value = 3000, label = s("3") },
	}
end

M.code_font_size = ui.persist("settings_code_font_size", 13)
M.CODE_FONT_SIZES = { 11, 12, 13, 14, 15, 16 }

-- How wide a conversation and its composer go (crates/ui settings.rs
-- TRANSCRIPT_WIDTH_*: 560 to 1200; the default is the gallery's measure,
-- `zeron.prose.measure`).
M.CONVERSATION_WIDTH = { min = 560, max = 1200, step = 20, default = 660 }
M.conversation_width = ui.persist("settings_conversation_width", 660)

-- (Read field by field: a key a later build adds takes its default.)
local HOME_WIDGETS = {
	pull_requests = true,
	git_activity = true,
	this_mac = true,
	running_services = true,
	ci_failures = true,
	services_all_ports = false,
	collapsed = true,
}
M.home_widgets = ui.persist("settings_home_widgets", HOME_WIDGETS :: { [string]: boolean })

function M.home_widget(key: string): boolean
	local v = M.home_widgets:get()[key]
	if v == nil then
		return HOME_WIDGETS[key] == true
	end
	return v
end

function M.set_home_widget(key: string, on: boolean)
	local now = table.clone(M.home_widgets:peek())
	now[key] = on
	M.home_widgets:set(now)
end

-- The chimes: all of them, then each (each counts only while all are on).
M.sounds = ui.persist("settings_sounds", true)
local each = {
	done = ui.persist("settings_sound_done", true),
	request = ui.persist("settings_sound_request", true),
	attention = ui.persist("settings_sound_attention", true),
}

function M.sound(kind: string): State<boolean>
	return each[kind] or M.sounds
end

function M.chimes(kind: string): boolean
	local one = each[kind]
	return M.sounds:peek() and one ~= nil and one:peek()
end

M.skill_completion = ui.persist("settings_skill_completion", {} :: { [string]: { dollar: boolean?, separate: boolean? } })

export type Completion = { dollar: boolean, separate: boolean }

local function separate_default(harness: string?): boolean
	return harness ~= "codex"
end

function M.completion(harness: string?): Completion
	local one = if harness then M.skill_completion:get()[harness] else nil
	local separate = if one and one.separate ~= nil then one.separate else separate_default(harness)
	return {
		dollar = not (one and one.dollar == false),
		separate = separate,
	}
end

function M.set_completion(harness: string, key: "dollar" | "separate", on: boolean)
	local all = table.clone(M.skill_completion:peek())
	local was = all[harness]
	local one: { dollar: boolean?, separate: boolean? } = { dollar = was and was.dollar, separate = was and was.separate }
	if key == "dollar" then
		one.dollar = if on then nil else false
	else
		one.separate = if on == separate_default(harness) then nil else on
	end
	all[harness] = if one.dollar == nil and one.separate == nil then nil else one
	M.skill_completion:set(all)
end

function M.SEND_WITH(): { { value: string, label: string } }
	return {
		{ value = "enter", label = ui.t("settings.prefs.send_with.enter"):get() },
		{ value = "mod_enter", label = ui.t("settings.prefs.send_with.mod_enter", { key = ui.shortcut_text("cmd+enter") }):get() },
	}
end
function M.FOLLOW_UP(): { { value: string, label: string } }
	return {
		{ value = "queue", label = ui.t("settings.prefs.follow_up.queue"):get() },
		{ value = "steer", label = ui.t("settings.prefs.follow_up.steer"):get() },
	}
end
function M.NEW_CHAT_CHECKOUT(): { { value: string, label: string } }
	return {
		{ value = "local", label = ui.t("ds.composer.checkout.local"):get() },
		{ value = "worktree", label = ui.t("ds.composer.checkout.worktree"):get() },
	}
end
function M.OPEN_LINKS(): { { value: string, label: string } }
	return {
		{ value = "zeron", label = "Zeron" },
		{ value = "external", label = ui.t("settings.prefs.default_browser"):get() },
	}
end

return M
