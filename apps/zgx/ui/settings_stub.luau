local host = require("@app/screens/settings/host")
local api = require("@account/api")
local auth = require("@account/auth")

local M = {}

local calls = ui.state("settings_stub_calls", {} :: { string })
local voice = ui.state("settings_stub_voice", { cohere = "absent", supported = true } :: any)
local refuse = ui.state("settings_stub_refuse", false)
local role = ui.state("settings_stub_role", "admin")
local about_next = ui.state("settings_stub_about_next", "ok")
local delete_word = ui.state("settings_stub_delete_word", "ok")
local step_up_word = ui.state("settings_stub_step_up_word", "ok")
local keys_mode = ui.state("settings_stub_keys", "some")
local signing_keys = {
	{ key = "k_dev", fingerprint = "9f3a 21c0 77be 04d1 aa10 bb20 cc30 dd40", device_name = "dev", device_id = "d_dev", this_device = false, created_at = 1793600000 },
	{ key = "k_old", fingerprint = "0b0b 1c1c 2d2d 3e3e 4f4f 5a5a 6b6b 7c7c", device_name = "old-laptop", device_id = "d_old", this_device = false, created_at = 1780000000, revoked_at = 1785000000 },
	{ key = "k_mac", fingerprint = "a1b2 c3d4 e5f6 0718 2930 4a5b 6c7d 8e9f", device_name = "Ada's MacBook Pro", device_id = "d_mac", this_device = true, created_at = 1790000000 },
}
local signing_in: { ok: any, bad: any }? = nil
local function waiting(): any
	local p = {}
	function p.after(_self: any, ok: ((any) -> ())?, bad: ((any) -> ())?)
		signing_in = { ok = ok, bad = bad }
	end
	return p
end
local function signed_in_again(word: string?)
	local w = signing_in
	signing_in = nil
	if not w then
		return
	end
	if word then
		if w.bad then
			w.bad({ message = word })
		end
	elseif w.ok then
		w.ok(true)
	end
end
local photo_word = ui.state("settings_stub_photo_word", "ok")
local last_crop = ui.state("settings_stub_last_crop", {} :: any)
local photo_n = 0

local function log(entry: string)
	calls:push(entry)
end

local function settled(value: any, word: string?): any
	local p = { done = true, value = if word then nil else value, error = if word then { message = word } else nil }
	function p.after(self: any, ok: ((any) -> ())?, bad: ((any) -> ())?)
		if word then
			if bad then
				bad({ message = word })
			end
		elseif ok then
			ok(value)
		end
	end
	-- (The host's promise is userdata, not a table.)
	local u = newproxy(true)
	getmetatable(u).__index = p
	return u
end

local function change(value: any): any
	if refuse:peek() then
		refuse:set(false)
		return settled(nil, "refused")
	end
	return settled(value)
end

local me = { first_name = "Ada", last_name = "Lovelace", name = "Ada Lovelace", email = "ada@example.net" }
local card: api.Card = {
	username = "ada",
	first_name = "Ada",
	number = 1815,
	joined_on = "2026-10-31",
	badges = {},
	scene = 0,
	holo = "glyph",
	sky = 0,
}
local members = {
	{ id = "om_ada", name = "Ada Lovelace", email = "ada@example.net", role = "admin", you = true, username = "ada" },
	{ id = "om_grace", name = "Grace Hopper", email = "grace@example.net", role = "member" },
	{ id = "om_alan", name = "Alan Turing", email = "alan@example.net", role = "member" },
}
local invitations = {
	{ id = "inv_1", email = "edsger@example.net", state = "pending", created_at = "2026-10-30T10:00:00Z" },
	{ id = "inv_2", email = "barbara@example.net", state = "expired", created_at = "2026-10-01T10:00:00Z" },
}
local engine: { [string]: any } = {
	GetCommitCredit = { enabled = false, cloud = false },
	GetWorktreeSettings = {
		settings = { useCustomDirectory = false },
		defaultDirectory = "~/.zeron/worktrees",
		effectiveDirectory = "~/.zeron/worktrees",
	},
	GetTitleSettings = {},
	GetAdvisorSettings = { enabled = false },
	GetNativeSubagents = { switchable = { "claude-code" }, off = {} },
	GetCodeMode = { supported = { "codex", "muse" }, enabled = {} },
	GetZeronMcpOnly = { supported = { "claude-code", "codex", "pi" }, on = {} },
	GetAccountSwitch = { supported = { "codex" }, on = { "codex" } },
	GetBackgroundSettings = { keepRunningAfterQuit = true },
	GetPrivacySettings = {
		agentTelemetry = true,
		catalogs = true,
		errorReports = true,
		usageChecks = true,
		updateChecks = true,
	},
	-- (Settings → Compaction: the engine's defaults.)
	GetCompactionSettings = {
		enabled = true,
		minTokens = 100000,
		nudgeTokens = 150000,
		missions = true,
		beforeResume = true,
	},
	GetToolSettings = { settings = { disabledTools = {}, disabledGroups = {}, agentsUseFullToken = false }, disabled = { "computer_screenshot", "device_open" } },
	-- (Settings → Browser and computer: the engine's defaults, and two apps and a site once allowed always.)
	GetComputerSettings = {
		computerControlEnabled = false,
		browserDeveloperAccess = false,
		agentCursorColorMode = "stock",
		agentCursorFillColor = "",
		agentCursorRimColor = "",
		alwaysAllowedApps = {
			{ bundleId = "com.mitchellh.ghostty", name = "Ghostty" },
			{ bundleId = "com.example.tool" },
			{ bundleId = "site:https://shop.example", name = "https://shop.example" },
		},
	},
	-- (General → Predictions: the engine's defaults.)
	GetPredictionSettings = { enabled = false },
	-- (Settings → Routing: the engine's defaults, nothing routed; create_chat's limits.)
	GetRoutingSettings = { roles = {}, outOfQuota = "native", fallback = {}, midRun = "after30s", native = "sameModelOnly" },
	GetDelegationSettings = { maxDepth = 2, maxRunningChildren = 8 },
	-- (Settings → Code review: Auto, no instructions.)
	GetReviewSettings = { reviewer = { kind = "auto" }, instructions = "" },
}
-- (zeron_proto's reviewer list, as `review.reviewers` builds it: Auto naming whom it picks, each agent, each profile.)
local REVIEWERS = {
	{ choice = { kind = "auto" }, label = "Auto", detail = "Codex" },
	{ choice = { kind = "harness", harness = "claude-code" }, label = "Claude Code" },
	{ choice = { kind = "harness", harness = "codex" }, label = "Codex" },
	{ choice = { kind = "profile", id = "p1" }, label = "Careful", detail = "Profile" },
}
local LEVELS = { ["claude-code"] = { { value = "low", label = "Low" }, { value = "high", label = "High" } }, codex = {} }
local MODELS = {
	["claude-code"] = { { id = "opus", label = "Opus", levels = {} }, { id = "haiku", label = "Haiku", levels = { { value = "low", label = "Low" } } } },
	codex = { { id = "gpt-5.5", label = "GPT-5.5", levels = {} } },
}
local banners = { desktop = true, background_only = true, agent_updates = true }
-- The engine's `keepAwakeWhileWorking` (Settings → Plugins' Keep awake).
local keep_awake = true
local TOOL_GROUPS = {
	{ group = "threads", title = "Threads", summary = "Read, write and steer the chats in the sidebar.", tools = {
		{ name = "list_threads", summary = "List the chats in the sidebar." },
		{ name = "read_thread", summary = "Read the tail of a thread's transcript." },
		{ name = "wait_thread", summary = "Wait for a thread.", needs = "read_thread" },
	} },
	{ group = "workspace", title = "Workspace", summary = "Files and shells.", tools = {
		{ name = "run_shell", summary = "Run a shell." },
		{ name = "read_file", summary = "Read a file." },
	} },
	{ group = "browser", title = "Browser", summary = "Real web pages.", tools = {
		{ name = "browser", summary = "" },
	} },
	{ group = "computer", title = "Computer", summary = "Use the desktop.", tools = {
		{ name = "computer_screenshot", summary = "" },
	} },
	{ group = "devices", title = "Device hub", summary = "Simulators and emulators.", tools = {
		{ name = "device_open", summary = "" },
	} },
}
local function tool_off(_: string): any
	local off = table.clone(engine.GetToolSettings.settings.disabledTools or {})
	for _, g in TOOL_GROUPS do
		local group_off = false
		for _, x in engine.GetToolSettings.settings.disabledGroups or {} do
			group_off = group_off or x == g.group
		end
		for _, t in g.tools do
			local own = false
			for _, x in engine.GetToolSettings.settings.disabledTools or {} do
				own = own or x == t.name
			end
			if (group_off or own or g.group == "computer" or g.group == "devices") and not table.find(off, t.name) then
				table.insert(off, t.name)
			end
		end
	end
	for _, g in TOOL_GROUPS do
		for _, t in g.tools do
			if t.needs and table.find(off, t.needs) and not table.find(off, t.name) then
				table.insert(off, t.name)
			end
		end
	end
	return off
end
local error_reporting = { enabled = true, envDisabled = false }

local function find(list: { any }, id: string): number?
	for i, item in list do
		if item.id == id then
			return i
		end
	end
	return nil
end

local answers: { [string]: (arg: any) -> any } = {
	["account.me"] = function()
		return settled(table.clone(me))
	end,
	["dictation.call"] = function(arg: any)
		local v = voice:peek()
		return settled(if arg.op == "status"
			then {
				supported = v.supported,
				models = {
					{ id = "parakeet-ultra-q8", name = "Parakeet Ultra", size = 740363168, memory = 1150000000, installed = true, present = true, marks = { "nvidia", "moondream" }, languages = table.create(25, "") },
					{ id = "cohere-transcribe-q5", name = "Cohere Transcribe", size = 1796963840, memory = 2800000000, installed = v.cohere == "installed", present = v.cohere ~= "absent", slow = true, marks = { "cohere" }, languages = table.create(14, "") },
				},
			}
			elseif arg.op == "inputs" then {}
			else nil)
	end,
	["account.rename"] = function(name: string)
		local r = change(nil)
		if r.error then
			return r
		end
		local first, rest = string.match(name, "^(%S+)%s*(.*)$")
		me.name, me.first_name, me.last_name = name, first or name, rest or ""
		return settled(table.clone(me))
	end,
	["account.set_title"] = function(title: string)
		local r = change(nil)
		if r.error then
			return r
		end
		me.title = if title ~= "" then title else nil
		return settled(table.clone(me))
	end,
	["account.photo_size"] = function()
		return settled({ w = 1200, h = 800 })
	end,
	["account.set_photo"] = function(arg: any)
		local r = change(nil)
		if r.error then
			return r
		end
		if photo_word:peek() ~= "ok" then
			local word = photo_word:peek()
			photo_word:set("ok")
			return settled(nil, word)
		end
		photo_n += 1
		me.avatar = string.format("https://staging.zeron.sh/auth/avatars/%032x", photo_n)
		last_crop:set({ x = arg.x, y = arg.y, side = arg.side })
		return settled(table.clone(me))
	end,
	["account.photo_file"] = function()
		return settled("assets/favicons/zeron.png")
	end,
	["account.remove_photo"] = function()
		me.avatar = nil
		return settled(table.clone(me))
	end,
	["account.delete"] = function(arg: any)
		local word = delete_word:peek()
		if arg.confirm ~= me.email then
			return settled(nil, "invalid")
		elseif word ~= "ok" then
			return settled(nil, word)
		end
		return settled(true)
	end,
	["account.delete_signed_in"] = function(arg: any)
		local word = step_up_word:peek()
		if arg.confirm ~= me.email then
			return settled(nil, "invalid")
		elseif word == "wait" then
			return waiting()
		elseif word ~= "ok" then
			return settled(nil, word)
		end
		return settled(true)
	end,
	["account.signing_keys"] = function()
		if keys_mode:peek() == "none" then
			return settled({ keys = {}, new_keys = {} })
		end
		local out = {}
		for _, k in signing_keys do
			table.insert(out, table.clone(k))
		end
		return settled({ keys = out, new_keys = { "k_dev" } })
	end,
	["account.revoke_key"] = function(key: string)
		for _, k in signing_keys do
			if k.key == key then
				k.revoked_at = 1793700000
			end
		end
		return settled(true)
	end,
	["account.members"] = function()
		local out = {}
		for _, m in members do
			table.insert(out, table.clone(m))
		end
		return settled(out)
	end,
	["account.invitations"] = function()
		if role:peek() ~= "admin" then
			return settled(nil, "refused")
		end
		local out = {}
		for _, i in invitations do
			table.insert(out, table.clone(i))
		end
		return settled(out)
	end,
	["account.remove_member"] = function(arg: any)
		local r = change(nil)
		if not r.error then
			local at = find(members, arg.id)
			if at then
				table.remove(members, at)
			end
		end
		return r
	end,
	["account.set_role"] = function(arg: any)
		local r = change(nil)
		if not r.error then
			local at = find(members, arg.id)
			if at then
				members[at].role = arg.role
			end
		end
		return r
	end,
	["account.revoke_invite"] = function(arg: any)
		local r = change(nil)
		if not r.error then
			local at = find(invitations, arg.id)
			if at then
				table.remove(invitations, at)
			end
		end
		return r
	end,
	["account.resend_invite"] = function()
		return change(nil)
	end,
	["account.rename_org"] = function()
		return change(nil)
	end,
	["settings.engine"] = function(arg: any)
		local m = arg.method
		if string.sub(m, 1, 3) == "Set" then
			local r = change(nil)
			if r.error then
				return r
			end
			local get = "Get" .. string.sub(m, 4)
			if m == "SetZeronMcpOnly" or m == "SetCodeMode" or m == "SetNativeSubagents" then
				log(`settings.engine:{m}:{arg.params.harness}:{arg.params.targetDeviceId or ""}`)
			end
			if m == "SetCommitCredit" then
				engine[get] = { enabled = arg.params.enabled, cloud = false }
			elseif m == "SetWorktreeSettings" then
				local w = table.clone(engine[get])
				w.settings = arg.params
				engine[get] = w
			elseif m == "SetTitleSettings" or m == "SetAdvisorSettings" or m == "SetBackgroundSettings" or m == "SetPrivacySettings" then
				engine[get] = arg.params
			elseif m == "SetToolSettings" then
				engine[get] = { settings = arg.params, disabled = {} }
				engine[get].disabled = tool_off("")
			elseif m == "SetCompactionSettings" or m == "SetComputerSettings" or m == "SetReviewSettings" or m == "SetPredictionSettings" then
				engine[get] = table.clone(arg.params)
			elseif m == "SetRoutingSettings" or m == "SetDelegationSettings" then
				local roles = arg.params.roles
				-- zgx sends an empty or array-like table as a JSON list; proto's `roles` is a map.
				if m == "SetRoutingSettings" and type(roles) == "table" and (roles[1] ~= nil or next(roles) == nil) then
					return settled(nil, "invalid type: sequence, expected a map")
				end
				local notes = arg.params.modelNotes
				if m == "SetRoutingSettings" and type(notes) == "table" and next(notes) == nil then
					return settled(nil, "invalid type: sequence, expected a map")
				end
				engine[get] = table.clone(arg.params)
				if m == "SetRoutingSettings" then
					engine[get].roles = roles or {}
				end
			elseif m == "SetAutoResumeLimits" then
				engine.auto_resume = arg.params.enabled == true
				return settled({ autoResume = engine.auto_resume, chats = {} })
			elseif m == "SetZeronMcpOnly" or m == "SetAccountSwitch" then
				local cur = engine[get]
				local on = table.clone(cur.on)
				local idx = table.find(on, arg.params.harness)
				if arg.params.enabled and not idx then
					table.insert(on, arg.params.harness)
				elseif not arg.params.enabled and idx then
					table.remove(on, idx)
				end
				engine[get] = { supported = cur.supported, on = on }
			elseif m == "SetCodeMode" then
				local cur = engine[get]
				local enabled = table.clone(cur.enabled)
				local idx = table.find(enabled, arg.params.harness)
				if arg.params.enabled and not idx then
					table.insert(enabled, arg.params.harness)
				elseif not arg.params.enabled and idx then
					table.remove(enabled, idx)
				end
				engine[get] = { supported = cur.supported, enabled = enabled }
			end
			return settled(engine[get])
		end
		return settled(engine[m])
	end,
	-- Settings → Routing's agents (src/chat/review.rs) and its PreviewRoutes as src/settings.rs reads it:
	-- Codex reports its quota (42%), Claude Code none; a role on Codex costs half.
	["routing.harnesses"] = function(): any
		return settled({
			{ id = "claude-code", label = "Claude Code", short = "Claude", levels = LEVELS["claude-code"] },
			{ id = "codex", label = "Codex", short = "Codex", levels = {} },
		})
	end,
	["settings.routing_preview"] = function(): any
		local r = engine.GetRoutingSettings
		local rows, told = {}, {}
		for role, route in r.roles or {} do
			if route.kind == "target" then
				rows[role] = { fell_back = false, multiplier = if route.harness == "codex" then "0.5x" else nil }
				table.insert(told, `{role} → {route.harness}{if route.model then " " .. route.model else ""}`)
			end
		end
		table.sort(told)
		return settled({
			base = "opus",
			guidance = if #told > 0 then `Pass a role: {table.concat(told, ", ")}.` else "",
			rows = rows,
			quota = { codex = { fraction = 0.42, resets_at = 1893456000000, name = "Codex" } },
		})
	end,
	-- Settings → Routing's built-in model notes (proto's DEFAULT_MODEL_NOTES): one of the models here has one.
	["settings.model_note_defaults"] = function(): any
		return settled({ opus = "Mid cost. Everyday engineering." })
	end,
	-- Providers' auto-resume (src/settings.rs reads it off WatchLimitResumes).
	["settings.auto_resume"] = function(): any
		return settled(engine.auto_resume == true)
	end,
	-- Settings → Tools' groups (src/settings.rs `tool_groups`): a few of proto's, counted against what's off.
	["settings.tool_groups"] = function(arg: any): any
		local off: { [string]: boolean } = {}
		for _, name in (arg and arg.disabled) or {} do
			off[name] = true
		end
		local out = {}
		for _, g in TOOL_GROUPS do
			local live = 0
			for _, t in g.tools do
				live += if off[t.name] then 0 else 1
			end
			table.insert(out, { group = g.group, title = g.title, summary = g.summary, tools = g.tools, count = { tools = #g.tools, live_tools = live, actions = 0, live_actions = 0 } })
		end
		log(`tool_groups:{#((arg and arg.disabled) or {})}`)
		return settled(out)
	end,
	-- Computer use's status line (src/settings.rs `computer_status_value`): a desktop host up and ready.
	["settings.computer_status"] = function()
		return settled({
			kind = "ready",
			title = "Computer control available",
			description = "The agent can use the desktop through its computer tools.",
			attention = false,
			line = "Host sh.zeron.app · Driver revision 39",
			driver = "Revision 39, matching this build.",
			host = "Registered host: sh.zeron.app",
		})
	end,
	["review.reviewers"] = function(arg: any)
		local current = (arg or {}).current or { kind = "auto" }
		local list = table.clone(REVIEWERS)
		local selected = 1
		for i, c in list do
			if c.choice.kind == current.kind and (c.choice.harness == current.harness and c.choice.id == current.id) then
				selected = i
			end
		end
		return settled({ choices = list, selected = selected, levels = if current.kind == "harness" then LEVELS[current.harness] or {} else {} })
	end,
	["review.models"] = function(arg: any)
		return settled(MODELS[arg.harness] or {})
	end,
	["notifications.get"] = function()
		if refuse:peek() then
			refuse:set(false)
			return settled(nil, "failed")
		end
		return settled(table.clone(banners))
	end,
	["notifications.set"] = function(arg: any)
		local r = change(nil)
		if not r.error then
			for k, v in arg do
				banners[k] = v
			end
		end
		return r
	end,
	["keep_awake.get"] = function()
		return settled(keep_awake)
	end,
	["keep_awake.set"] = function(arg: any)
		local r = change(nil)
		if not r.error then
			keep_awake = arg.on == true
		end
		return r
	end,
	["errors.get"] = function()
		return settled({
			enabled = error_reporting.enabled and not error_reporting.envDisabled,
			envDisabled = error_reporting.envDisabled,
		})
	end,
	["errors.set"] = function(on: any)
		local r = change(nil)
		if r.error then
			return r
		end
		error_reporting.enabled = on == true
		return settled({
			enabled = error_reporting.enabled and not error_reporting.envDisabled,
			envDisabled = error_reporting.envDisabled,
		})
	end,
	["agents.update"] = function()
		return settled(nil)
	end,
	["agents.set_update_policy"] = function()
		return settled(nil)
	end,
	["about.check"] = function()
		local next = about_next:peek()
		if next == "pending" then
			return { done = false, after = function() end }
		elseif next ~= "ok" then
			return settled(nil, next)
		end
		return settled({ latest = "0.2.140", available = true })
	end,
	["about.apply"] = function()
		local next = about_next:peek()
		if next == "pending" then
			return { done = false, after = function() end }
		elseif next ~= "ok" then
			return settled(nil, next)
		end
		return settled({ version = "0.2.140" })
	end,
	["fonts.list"] = function()
		return settled({
			{ family = "Fira Code", mono = true },
			{ family = "Inter", mono = false },
			{ family = "JetBrains Mono", mono = true },
			{ family = "Noto Serif", mono = false },
		})
	end,
	["wallpaper.keep"] = function(arg: any)
		local name = string.match(arg.path, "[^/]+$") or arg.path
		if string.find(name, "damaged", 1, true) then
			return settled(nil, "invalid")
		end
		return settled({ path = arg.path, name = name, w = 512, h = 512, color = "#3366cc" })
	end,
	["wallpaper.folder"] = function(arg: any)
		if arg.path == "/missing" then
			return settled(nil, "not_found")
		end
		local out = {}
		for i = 1, 6 do
			table.insert(out, `{arg.path}/w{i}.png`)
		end
		if arg.path == "/damaged" then
			out = { "/damaged/damaged.png", "/damaged/fine.png" }
		end
		return settled(out)
	end,
	["wallpaper.color"] = function()
		return settled("#3366cc")
	end,
	["wallpaper.blurred"] = function(arg: any)
		if string.find(arg.path, "/elsewhere/", 1, true) then
			return settled(nil, "invalid")
		end
		return settled(arg.path)
	end,
}

local function detail(arg: any): string
	if type(arg) == "string" then
		return arg
	elseif type(arg) == "table" then
		return arg.id or arg.method or arg.name or arg.path or ""
	end
	return ""
end

local stub = host :: any
stub.call = function(name: string, arg: any?): any
	log(if detail(arg) ~= "" then `{name}:{detail(arg)}` else name)
	local answer = answers[name]
	return if answer then answer(arg) else settled(nil)
end
stub.invoke = function(name: string, arg: any?)
	log(if detail(arg) ~= "" then `{name}:{detail(arg)}` else name)
	if name == "account.cancel_step_up" then
		signed_in_again("cancelled")
	end
end
stub.open_files = function(_opts: any): any
	log("open_files")
	return settled({ { path = "assets/favicons/zeron.png", name = "zeron.png", size = 1, type = "image/png" } })
end

local apis = api :: any
apis.username = function(): any
	log("account.username")
	return settled(nil)
end
apis.check = function(name: string): any
	log(`account.check_username:{name}`)
	return settled({ available = true })
end
apis.card = function(name: string): any
	log(`account.card:{name}`)
	return settled(table.clone(card))
end
apis.orgs = function(): any
	log("account.orgs")
	return settled({ { id = "om_ada", organization_id = "org_1", name = "Analytical Engines", role = role:peek() } })
end
apis.invite = function(_org: string, emails: { string }): any
	log(`account.invite:{#emails}`)
	if refuse:peek() then
		refuse:set(false)
		return settled(nil, "refused")
	end
	local sent, failed = {}, {}
	for _, e in emails do
		if string.find(e, "taken", 1, true) then
			table.insert(failed, { email = e, error = "exists" })
		else
			table.insert(sent, e)
			table.insert(invitations, 1, { id = `inv_{e}`, email = e, state = "pending", created_at = "2026-10-31T10:00:00Z" })
		end
	end
	return settled({ sent = sent, failed = failed })
end
local agents = require("@account/agents")
local function agents_of(target: string?): any
	if target == "cloud" then
		local function one(id: string, name: string, mark: string, group: any, accounts: { any }): any
			group.accounts = accounts
			return {
				id = id,
				name = name,
				mark = mark,
				installed = true,
				can_install = false,
				can_add = true,
				enabled = #accounts > 0,
				version = nil,
				installing = false,
				login = "idle",
				accounts = accounts,
				groups = { group },
			}
		end
		local codex = { { id = "c1", email = "ada@example.com", plan = "Pro", session = 0.1, week = 0.2, active = true } }
		return {
			state = "ready",
			target = target,
			list = {
				one("claude-code", "Claude Code", "claude", { id = "anthropic", name = "Anthropic", login = "Claude Code", key = "Anthropic" }, {}),
				one("codex", "Codex", "openai", { id = "openai", name = "OpenAI", login = "Codex", key = "OpenAI" }, codex),
				one("muse", "Muse Code", "muse", { id = "meta", name = "Meta", login = "Muse Code", key = "Meta" }, {}),
			},
		}
	end
	local name = if target then "Codex" else "Claude Code"
	local id = if target then "codex" else "claude-code"
	return {
		state = "ready",
		target = target,
		list = {
			{
				id = id,
				name = name,
				mark = if target then "openai" else "claude",
				installed = true,
				can_install = true,
				enabled = true,
				version = "1.0.0",
				installing = false,
				login = "idle",
				accounts = {},
			},
		},
	}
end
local agent_stub = agents :: any
agent_stub.load = function()
	log("agents.load")
	agents.now:set(agents_of(agents.now:peek().target))
end
agent_stub.target = function(device: string?)
	log(`agents.target:{device or ""}`)
	agents.now:set(agents_of(device))
end
local function set_login(id: string, login: string, account: any?)
	local now = table.clone(agents.now:peek())
	local list = {}
	for _, a in now.list do
		local one = table.clone(a)
		if one.id == id then
			one.login = login
			if account then
				one.accounts = { account }
			end
		end
		table.insert(list, one)
	end
	now.list = list
	agents.now:set(now)
end
agent_stub.add_key = function(id: string, provider: string, _key: string, name: string?): any
	log(if name then `agents.add_key:{id}:{provider}:{name}` else `agents.add_key:{id}:{provider}`)
	local p = {}
	function p.after(_self: any, ok: ((any) -> ())?, _bad: ((any) -> ())?)
		if ok then
			ok(nil)
		end
	end
	return p
end
agent_stub.sign_in_to = function(id: string, provider: string)
	log(`agents.sign_in_to:{id}:{provider}`)
end
agent_stub.sign_in = function(id: string)
	log(`agents.sign_in:{id}`)
	set_login(id, "code")
end
agent_stub.cancel = function(id: string)
	log(`agents.cancel:{id}`)
	set_login(id, "idle")
end
agent_stub.complete = function(id: string, code: string)
	log(`agents.complete:{id}:{code}`)
	set_login(id, "idle", { id = "acc_1", email = "ada@example.net", plan = "Max", session = 0.2, week = 0.4, active = true })
end

local sessions_stub = require("@account/sessions") :: any
sessions_stub.rename_device = function(id: string, name: string): any
	log(`sessions.rename_device:{id}:{name}`)
	return change(nil)
end
local PROFILES: { [string]: any } = {
	mac = { os = "macos", toolchains = { "rustc 1.92.0", "node 24.1.0", "xcode 27.0" }, agents = { "Claude Code", "Codex" }, signed_out = { "Gemini CLI" } },
	box = { os = "linux", toolchains = { "rustc 1.92.0", "docker 28.1" }, agents = { "Claude Code" }, signed_out = {} },
}
local forgotten: { [string]: boolean } = {}
local accepts: { [string]: boolean } = {}
local forget_word = ui.state("settings_stub_forget_word", "")
sessions_stub.device_profile = function(id: string): any
	log(`sessions.device_profile:{id}`)
	local base = PROFILES[id]
	if not base then
		return settled(nil, "outdated")
	end
	local now = sessions_stub.now:peek()
	local d: any = nil
	for _, one in now.devices do
		if one.id == id then
			d = one
		end
	end
	local projects = {}
	for _, p in now.projects do
		if p.device == id and not forgotten[p.id] then
			local kept = string.find(p.path, "/.zeron/projects/", 1, true) ~= nil
			local running = 0
			for _, c in now.chats do
				if c.project == p.id and c.status == "working" then
					running += 1
				end
			end
			table.insert(projects, { id = p.id, name = p.name, path = p.path, kept = kept, bytes = if kept then 2254857830 else nil, running = running })
		end
	end
	local p = table.clone(base)
	p.accepts = if accepts[id] ~= nil then accepts[id] else (d ~= nil and d.work == true and d.work_off ~= true)
	p.projects = projects
	return settled(p)
end
sessions_stub.set_accept_work = function(accept: boolean): any
	log(`sessions.set_accept_work:{accept}`)
	local r = change(nil)
	if r.error then
		return r
	end
	local now = sessions_stub.now:peek()
	accepts[now.here] = accept
	local devices = {}
	for _, d in now.devices do
		local one = table.clone(d)
		if one.id == now.here then
			one.work_off = if accept then nil else true
		end
		table.insert(devices, one)
	end
	local next = table.clone(now)
	next.devices = devices
	sessions_stub.now:set(next)
	return r
end
sessions_stub.forget_project = function(id: string): any
	log(`sessions.forget_project:{id}`)
	local word = forget_word:peek()
	if word ~= "" then
		forget_word:set("")
		return settled(nil, word)
	end
	forgotten[id] = true
	return settled(true)
end
ui.command {
	id = "settings_stub.forget_busy",
	title = "The next Forget is refused: a chat works there",
	run = function()
		forget_word:set("A chat is working in that project. Stop it or wait, then forget the project.")
	end,
}

local auths = auth :: any
auths.sign_out = function(done: (() -> ())?)
	log("account.sign_out")
	auth.account:set({ state = "signed_out", env = "staging" } :: any)
	if done then
		done()
	end
end

ui.command {
	id = "settings_stub.restoring",
	title = "The engine hasn't answered yet",
	run = function()
		auth.account:set({ state = "restoring", env = "staging" } :: any)
	end,
}
ui.command {
	id = "settings_stub.signed_out",
	title = "The engine says signed out",
	run = function()
		auth.account:set({ state = "signed_out", env = "staging" } :: any)
	end,
}

ui.command {
	id = "settings_stub.member_joins",
	title = "A member joins",
	run = function()
		table.insert(members, { id = "om_edsger", name = "Edsger Dijkstra", email = "edsger@example.net", role = "member" })
		local at = find(invitations, "inv_1")
		if at then
			table.remove(invitations, at)
		end
		local store = require("@app/screens/settings/store")
		store.load_members()
		store.load_invitations()
	end,
}
ui.command {
	id = "settings_stub.signed_in_again",
	title = "Signed in again in the browser",
	run = function()
		signed_in_again(nil)
	end,
}
ui.command {
	id = "settings_stub.sign_in",
	title = "Signed in",
	run = function()
		auth.account:set({
			state = "signed_in",
			env = "staging",
			user = { id = "user_ada", email = "ada@example.net", first_name = "Ada" },
			organization_id = "org_1",
		} :: any)
	end,
}
ui.command {
	id = "settings_stub.open_account",
	title = "Open Settings' old Account page",
	run = function()
		require("@app/screens/shell/route").settings("account")
	end,
}
local window_theme = ui.state("settings_stub_window_theme", {} :: { [string]: any })
ui.command {
	id = "settings_stub.read_theme",
	title = "Read the window's theme",
	run = function()
		local t = require("@ds/look").window_theme() or {}
		window_theme:set({
			accent = t.accent,
			keyword = t["zeron.syntax.keyword"],
			body = t["font.size.md"],
			window = t["zeron.window"],
			sans = t["font.sans"],
			mono = t["font.mono"],
			secondary = t["text.secondary"],
			tertiary = t["text.tertiary"],
			page_bg = t["zeron.inset.bg"],
			page_edge = t["zeron.inset.edge"],
			working_dot = t["zeron.status.dot.working"],
			working = t["zeron.status.working"],
			find = t["zeron.editor.match"],
			file_token = t["zeron.composer.token.file"],
			marker = t["zeron.prose.marker"],
			link = require("@ds/look").accented_ink(nil)(),
			accented_ink = ui.theme.get("zeron.accented.ink"),
			accent_ink = ui.theme.get("accent"),
		})
	end,
}
ui.command {
	id = "settings_stub.refuse_next",
	title = "Refuse the next change",
	run = function()
		refuse:set(true)
	end,
}
ui.command {
	id = "settings_stub.error_reporting_env_disabled",
	title = "Error reporting disabled by env",
	run = function()
		error_reporting.envDisabled = true
	end,
}
ui.command {
	id = "settings_stub.not_admin",
	title = "Not an admin",
	run = function()
		role:set("member")
	end,
}

require("./cloud_stub")
require("./usage_stub")
-- The ACP registry's agents (Settings → Providers → Add an agent).
require("./registry_stub")
-- The device hub (Settings → Device hub, a chat's Device tab).
require("./device_stub")
-- Voice (Settings → Voice) and dictation's fake microphone.
require("./voice_stub")

return M
