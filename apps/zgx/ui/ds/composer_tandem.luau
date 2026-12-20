-- Tandem's parts in the composer: the model that runs each plan the chat's
-- own model writes (its picker, the machine it runs on, where the pair is
-- now) in the options row over the draft, and the pair in the footer after
-- the chat's model, the one working now lit while a run is live.

local Button = require("@self/button")
local Dropdown = require("@self/dropdown")
local Icon = require("@self/icon")
local Mark = require("@self/mark")
local ModelPicker = require("@self/model_picker")
local DeviceMark = require("@self/device_mark")
local Tooltip = require("@self/tooltip")
local status = require("@self/status")
local locale = require("@self/locale")

local M = {}

-- The executor as the host takes it: its model "<harness>/<model>", its
-- reasoning, and the device it runs on (nil: this one).
export type Pair = { model: string, effort: string?, device: string? }
-- What the transcript says of the pair (src/chat.rs `TandemNow`): `start`
-- the last "Tandem on" line, the rest the last hand-off since the person's
-- latest prompt: who it went to, whether the plan was done, the executor's
-- own chat, when (seconds). `sent`: the last prompt has no reply yet;
-- `handed`: the reply being written has handed a plan over.
export type Now = {
	start: { executor: { harness: string?, model: string? }?, device: string?, no_handoff: boolean? }?,
	leg: string?,
	finished: boolean?,
	child: string?,
	since: number?,
	sent: boolean?,
	handed: boolean?,
}
export type Props = {
	value: State<any>,
	harnesses: any,
	models: any,
	model: State<string?>,
	devices: any,
	device_look: ((id: string) -> DeviceMark.Look?)?,
	-- The device the chat runs on, where a pair with no device runs its plans (nil: this one).
	home: (() -> string?)?,
	-- While a run is live, which of the two works now: "planner" or "executor".
	working: () -> string?,
	now: (() -> Now?)?,
	-- Whether the executor's own chat is at work.
	child_works: ((chat: string) -> boolean)?,
	-- The hand-off tool is switched off for the chat, and what turns it on.
	tool_off: (() -> boolean)?,
	turn_on: (() -> ())?,
	menus_below: (boolean | () -> boolean)?,
	shown: () -> boolean,
}
export type Parts = { on: () -> boolean, first: () -> Pair?, hint: () -> string, steer: () -> string, options: () -> Node, pair: Node }

local OPTION_H = 24
-- The executor last picked in this app run: Tandem picked again starts on it.
local LAST = ui.state("composer_tandem_last", nil :: Pair?)

function M.Swap(size: number, color: string?): Node
	return ui.div { shrink = 0, rotate = 90, color = color, Icon { name = "sort-vertical", size = size } }
end

function M.parts(props: Props): Parts
	local function side(): string
		local below = props.menus_below
		local on = if type(below) == "function" then below() else below == true
		return if on then "bottom" else "top"
	end
	local function listed(v: any): { any }
		if type(v) == "function" then
			return (v :: () -> { any })()
		elseif type(v) == "userdata" then
			return (v :: State<any>):get()
		end
		return v or {}
	end
	local function harness_named(id: string?): ModelPicker.Harness?
		for _, h in listed(props.harnesses) do
			if h.id == id then
				return h
			end
		end
		return nil
	end
	-- (The catalog's value is "<harness>/<model>" already; one without the prefix gets it.)
	local function pair_model(m: ModelPicker.Model): string
		return if string.sub(m.value, 1, #m.harness + 1) == `{m.harness}/` then m.value else `{m.harness}/{m.value}`
	end
	local function model_row(value: string?): ModelPicker.Model?
		if value == nil then
			return nil
		end
		for _, m in listed(props.models) :: { ModelPicker.Model } do
			if m.value == value or pair_model(m) == value then
				return m
			end
		end
		return nil
	end
	local function name_of(value: string?): string
		local m = model_row(value)
		if m then
			return m.label
		end
		if value == nil then
			return ""
		end
		-- (A model the catalog doesn't list reads as its id; an agent's default, as the agent.)
		local harness, id = string.match(value, "^([^/]+)/(.*)$")
		if id and id ~= "" then
			return id
		end
		local h = harness_named(harness or value)
		return if h then h.label else harness or value
	end
	local function harness_of(value: string?): string?
		local m = model_row(value)
		if m then
			return m.harness
		end
		return if value then string.match(value, "^([^/]+)/") else nil
	end
	local function here(): string?
		for _, d in listed(props.devices) do
			if d.you then
				return d.value
			end
		end
		return nil
	end
	-- (The engine reads a pair with no device as the chat's own, which need not be this one.)
	local function home(): string?
		return (if props.home then props.home() else nil) or here()
	end
	-- Somewhere to send the plan: this device, or one that takes work and has the project or clones it.
	local function takes(d: any): boolean
		return d.you == true or ((d.state == "has" or d.state == "clones") and not d.disabled)
	end
	local function now(): Pair?
		local v = props.value:get()
		return if type(v) == "table" then v else nil
	end
	-- (The planner's agent: its default model, else another of its models, else another agent's; at its own reasoning.)
	local function first(): Pair?
		local planner = model_row(props.model:get())
		local last = LAST:get()
		if last and model_row(last.model) and not (planner and pair_model(planner) == last.model) then
			local p = table.clone(last)
			-- (Its device, while still somewhere to send the plan.)
			local fits = false
			for _, d in listed(props.devices) do
				fits = fits or (d.value == p.device and d.value ~= home() and takes(d))
			end
			if not fits then
				p.device = nil
			end
			return p
		end
		local function ok(m: ModelPicker.Model): boolean
			local h = harness_named(m.harness)
			return h ~= nil and h.state ~= "error" and not (planner ~= nil and m.value == planner.value)
		end
		local models = listed(props.models) :: { ModelPicker.Model }
		local found: ModelPicker.Model? = nil
		if planner then
			for _, m in models do
				if m.harness == planner.harness and m.default and ok(m) then
					found = m
					break
				end
			end
			if not found then
				for _, m in models do
					if m.harness == planner.harness and ok(m) then
						found = m
						break
					end
				end
			end
		end
		if not found then
			for _, m in models do
				if ok(m) then
					found = m
					break
				end
			end
		end
		return if found then { model = pair_model(found), effort = found.effort } else nil
	end
	-- What it says, on or still off: its executor, else the one Tandem would start on.
	local function shown(): Pair?
		return now() or first()
	end
	local function cross(): boolean
		local p, e = harness_of(props.model:get()), harness_of((shown() or {} :: any).model)
		return p ~= nil and e ~= nil and p ~= e
	end
	local function look(): DeviceMark.Look?
		local d = (now() or {} :: any).device
		return if d and props.device_look then props.device_look(d) else nil
	end
	local function device_name(): string
		local d = (now() or {} :: any).device or home()
		if d == nil or d == here() then
			return locale.s("ds.composer.tandem.this_mac")
		end
		local l = if props.device_look then props.device_look(d) else look()
		if l then
			return l.name
		end
		for _, row in listed(props.devices) do
			if row.value == d then
				return row.label
			end
		end
		return d
	end
	local function pick(p: Pair)
		ui.batch(function()
			props.value:set(p)
			LAST:set(table.clone(p))
		end)
	end
	local function hint(): string
		return locale.s("ds.composer.mode.tandem_hint", { planner = name_of(props.model:get()), executor = name_of((shown() or {} :: any).model) })
	end
	local function steer(): string
		return locale.s("ds.composer.placeholder.tandem", { planner = name_of(props.model:get()) })
	end
	local function note(): string
		local ex = name_of((shown() or {} :: any).model)
		if (now() or {} :: any).device ~= nil then
			return locale.s("ds.composer.tandem.note_device", { executor = ex, device = device_name() })
		end
		if cross() then
			local id = harness_of((shown() or {} :: any).model)
			local h = harness_named(id)
			return locale.s("ds.composer.tandem.note_agent", { executor = ex, agent = if h then h.label else id or "" })
		end
		return locale.s("ds.composer.tandem.note", { planner = name_of(props.model:get()), executor = ex })
	end

	-- Where the pair is: "new" until the planner has had its role, for this executor.
	local function state(): string
		local n: Now = (if props.now then props.now() else nil) or {}
		if props.tool_off and props.tool_off() then
			return "off"
		end
		local side_now = props.working()
		local p, start = now(), n.start
		if n.leg == "executor" and (side_now ~= nil or (n.child ~= nil and props.child_works ~= nil and props.child_works(n.child))) then
			return "running"
		end
		local ex = start and start.executor
		if p == nil or start == nil or ex == nil or start.no_handoff or (ex.model or `{ex.harness}/`) ~= p.model or start.device ~= p.device then
			return if side_now ~= nil and n.sent then "sent" else "new"
		end
		if side_now ~= nil then
			return if n.handed then "handed" else "planning"
		end
		if n.leg == "planner" then
			return if n.finished then "finished" else "returned"
		end
		return "ready"
	end
	local LIVE = { running = true, sent = true, planning = true, handed = true }
	local DETAIL = { planning = "has_role", handed = "handed_next", finished = "has_turn", returned = "has_turn" }
	local function names(): { [string]: any }
		return { planner = name_of(props.model:get()), executor = name_of((shown() or {} :: any).model) }
	end
	local function words(key: string): string
		return locale.s(`ds.composer.tandem.state.{key}`, names())
	end
	local clock = ui.component(function(): Node
		local at = ui.use_state(os.time())
		ui.every(1000, function()
			at:set(os.time())
		end)
		return ui.text {
			function(): string
				local n = if props.now then props.now() else nil
				local since = n and n.since
				return if since then `· {locale.elapsed(at:get() - since)}` else ""
			end,
			literal = true,
			shrink = 0,
		}
	end)
	local function state_line(): Node
		return ui.row {
			id = "composer-tandem-state",
			role = "status",
			pl = "$space.2",
			gap = ui.raw(6, "the mockup's state line"),
			items = "center",
			max_w = "100%",
			min_w = 0,
			overflow = "hidden",
			text_size = "$font.size.xs",
			color = "$text.secondary",
			tooltip = Tooltip.of(note),
			ui.show(function(): boolean
				return LIVE[state()] == true
			end, status.Spinner { size = 12, ink = "$accent" }),
			ui.show(function(): boolean
				return state() == "finished"
			end, status.StatusIcon { kind = "done", size = 13 }),
			ui.show(function(): boolean
				return not LIVE[state()] and state() ~= "finished"
			end, ui.div {
				w = 7,
				h = 7,
				shrink = 0,
				rounded = "$radius.full",
				aria_hidden = true,
				bg = function(): string
					return if state() == "off" then "$zeron.tone.warning.ink" else "$text.tertiary"
				end,
			}),
			ui.text {
				function(): string
					local s = state()
					return words(if s == "sent" then "planning" else s)
				end,
				id = "composer-tandem-state-now",
				truncate = true,
				min_w = 0,
				shrink = 1,
				color = function(): string
					local s = state()
					return if s == "off" then "$zeron.tone.warning.ink" elseif s == "new" or s == "ready" then "$text.secondary" else "$text.primary"
				end,
			},
			ui.show(function(): boolean
				return DETAIL[state()] ~= nil
			end, ui.text {
				function(): string
					local key = DETAIL[state()]
					return if key then `· {words(key)}` else ""
				end,
				literal = true,
				truncate = true,
				min_w = 0,
				-- (It gives way whole before the words in front lose a letter.)
				shrink = 1e12,
			}),
			ui.show(function(): boolean
				return state() == "running"
			end, function(): Node
				return clock {}
			end),
			ui.show(function(): boolean
				return state() == "off" and props.turn_on ~= nil
			end, Button {
				locale.t("ds.composer.tandem.state.turn_on"),
				id = "composer-tandem-turn-on",
				tone = "secondary",
				size = "xs",
				shrink = 0,
				on_click = function()
					if props.turn_on then
						props.turn_on()
					end
				end,
			}),
		}
	end

	-- The picker's own cells, the pair's model and reasoning in them.
	local ex_model = ui.use_state(nil :: string?)
	local ex_effort = ui.use_state(nil :: string?)
	ui.effect(function()
		local p = now()
		if not p then
			return
		end
		local m = model_row(p.model)
		local v = if m then m.value else p.model
		ui.batch(function()
			if ex_model:peek() ~= v then
				ex_model:set(v)
			end
			if ex_effort:peek() ~= p.effort then
				ex_effort:set(p.effort)
			end
		end)
	end)
	-- (Written only from the open picker: a pair the chat already holds, its reasoning fitted to the model as it's shown, isn't a pick.)
	local picker_open = ui.use_state(false)
	ui.effect(function()
		local v, e = ex_model:get(), ex_effort:get()
		if not picker_open:peek() then
			return
		end
		local p = props.value:peek()
		local m = model_row(v)
		if type(p) ~= "table" or not m then
			return
		end
		local model = pair_model(m)
		if p.model ~= model or p.effort ~= e then
			pick({ model = model, effort = e, device = p.device })
		end
	end)
	local opener = ui.use_state(0)

	local function runs_on(): Node
		return ui.row {
			id = "composer-tandem-runs",
			h = OPTION_H,
			shrink = 0,
			items = "center",
			ui.button {
				id = "composer-tandem-runs-on",
				label = locale.t("ds.composer.tandem.runs_on_label"),
				focus_on_press = false,
				h = OPTION_H,
				pl = "$space.2",
				gap = "$space.1",
				items = "center",
				bg = "#00000000",
				color = "$text.secondary",
				text_size = "$font.size.xs",
				on_click = function()
					opener:set(opener:peek() + 1)
				end,
				M.Swap(12),
				ui.text { locale.t("ds.composer.tandem.runs_on"), shrink = 0 },
			},
			ModelPicker {
				model = ex_model,
				effort = ex_effort,
				harnesses = props.harnesses,
				models = props.models,
				tone = "chip",
				label = locale.s("ds.composer.tandem.runs_on_label"),
				placement = { side = side(), align = "start", offset = 6 },
				open_with = opener,
				showing = picker_open,
				-- (Its tabs only browse, and a pick here teaches the chat's own picker nothing.)
				committed = function(): boolean
					return true
				end,
				-- (The chat's own model plans: it can't run the plan too.)
				take = function(value: string): boolean
					local planner = model_row(props.model:peek())
					return planner ~= nil and planner.value == value
				end,
			},
		}
	end

	-- The chat's own model plans: made the executor's too, the executor moves to the one Tandem would start on.
	ui.effect(function()
		local planner, p = model_row(props.model:get()), now()
		if planner and p and pair_model(planner) == p.model then
			local other = first()
			props.value:set(if other then { model = other.model, effort = other.effort, device = p.device } else false)
		end
	end)

	local device_pick = ui.use_state(nil :: string?)
	ui.effect(function()
		local d = (now() or {} :: any).device or home()
		if device_pick:peek() ~= d then
			device_pick:set(d)
		end
	end)
	local function device_items(): { Dropdown.Item }
		local items: { Dropdown.Item } = {}
		for _, d in listed(props.devices) do
			local look_of = props.device_look
			if not d.cloud then
				local l = if not d.you and look_of then look_of(d.value) else nil
				table.insert(items, {
					value = d.value,
					label = if d.you then locale.s("ds.composer.tandem.this_mac") else d.label,
					icon = (if d.you then "laptop" elseif l then l.icon else "monitor") :: any,
					description = if d.value ~= home() then d.description or d.note elseif d.you then locale.s("ds.composer.tandem.this_device") else locale.s("ds.composer.tandem.chat_device"),
					disabled = (d.value ~= home() and not takes(d)) or nil,
				})
			end
		end
		return items
	end
	local function device_chip(): Node
		return Dropdown {
			value = device_pick,
			items = device_items,
			search = false,
			width = 286,
			placement = { side = side(), align = "start", offset = 6 },
			on_choose = function(v: string)
				local p = now()
				if p then
					local dev = if v == home() then nil else v
					if p.device ~= dev then
						pick({ model = p.model, effort = p.effort, device = dev })
					end
				end
				return nil
			end,
			head = ui.row {
				w_full = true,
				px = "$space.2",
				pt = "$space.1",
				items = "center",
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				ui.text { locale.t("ds.composer.work_in"), weight = "$font.weight.medium" },
			},
			extra = ui.text {
				locale.t("ds.composer.tandem.device_foot"),
				px = "$space.2",
				py = "$zeron.space.tight",
				text_size = "$font.size.xs",
				line_height = "$font.line.xs",
				color = "$text.tertiary",
				wrap = true,
			},
			extra_when = function(): boolean
				return true
			end,
			trigger = function(menu: Dropdown.Menu): Node
				return Button {
					id = "composer-tandem-device",
					tone = "ghost",
					size = "xs",
					gap = "$space.1",
					shrink = 0,
					label = locale.t("ds.composer.tandem.device_label"),
					on_click = menu.toggle,
					ui.text { locale.t("ds.composer.tandem.on"), shrink = 0, color = "$text.secondary" },
					DeviceMark.Glyph { look = look, size = 12 },
					ui.text { device_name, color = "$text.primary", weight = "$font.weight.medium", shrink = 0 },
					Icon { name = "alt-arrow-down", size = 12 },
				}
			end,
		}
	end

	local function options(): Node
		return ui.row {
			w_full = true,
			h_full = true,
			items = "center",
			gap = "$zeron.space.hair",
			min_w = 0,
			pointer_events = "none",
			runs_on(),
			device_chip(),
			-- (A tooltip's node takes no part in its row's flex.)
			ui.row { grow = 1, basis = 0, min_w = 0, state_line() },
		}
	end

	local function live(side_now: string): Node
		return ui.show(function(): boolean
			return props.working() == side_now
		end, ui.div { w = 6, h = 6, shrink = 0, rounded = "$radius.full", bg = "$accent", aria_hidden = true })
	end
	local pair = ui.row {
		id = "composer-tandem-pair",
		items = "center",
		gap = "$zeron.space.tight",
		shrink = 0,
		pl = "$zeron.space.tight",
		text_size = "$font.size.sm",
		live("planner"),
		M.Swap(12, "$text.tertiary"),
		ui.show(cross, ui.div {
			shrink = 0,
			Mark {
				name = function(): any
					local m = model_row((now() or {} :: any).model)
					local h = if m then harness_named(m.harness) else nil
					return if h then h.mark else "claude"
				end,
				size = 14,
				bare = true,
			},
		}),
		ui.text {
			function(): string
				return name_of((now() or {} :: any).model)
			end,
			id = "composer-tandem-executor",
			weight = "$font.weight.semibold",
			truncate = true,
			max_w = 140,
			color = function(): string
				return if props.working() == "executor" then "$text.primary" else "$text.secondary"
			end,
		},
		live("executor"),
		DeviceMark.Tag { look = look, lead = locale.s("ds.composer.tandem.on"), shrink = 0 },
	}

	return {
		-- Tandem on: offered, and an executor picked.
		on = function(): boolean
			return props.shown() and now() ~= nil
		end,
		first = first,
		hint = hint,
		steer = steer,
		options = options,
		pair = pair,
	}
end

return M
