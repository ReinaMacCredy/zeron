-- Compare's parts in the composer: who answers (each a harness and one of
-- its models), their picker, the options row over the draft and the
-- footer's stack of their marks in the model's place.

local Button = require("@self/button")
local Dropdown = require("@self/dropdown")
local Icon = require("@self/icon")
local Mark = require("@self/mark")
local MarkStack = require("@self/mark_stack")
local ModelPicker = require("@self/model_picker")
local locale = require("@self/locale")

local M = {}

export type Agent = { harness: string, model: string }
export type Props = {
	agents: State<{ Agent }>,
	worktrees: () -> boolean,
	harnesses: any,
	models: any,
	model: State<string?>,
	menus_below: (boolean | () -> boolean)?,
}
export type Parts = { first: () -> { Agent }, options: () -> Node, stack: Node }

local OPTION_H = 24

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
	local function agent_key(a: Agent): string
		return `{a.harness}\n{a.model}`
	end
	local function harness_named(id: string): ModelPicker.Harness?
		for _, h in listed(props.harnesses) do
			if h.id == id then
				return h
			end
		end
		return nil
	end
	-- (This chat's agent and one more: of another harness where one is signed in, else another model.)
	local function first_agents(): { Agent }
		local out: { Agent } = {}
		local function add(m: ModelPicker.Model, other_harness: boolean)
			local h = harness_named(m.harness)
			if #out >= 2 or not h or h.state == "error" then
				return
			end
			for _, a in out do
				if (a.harness == m.harness and a.model == m.value) or (other_harness and a.harness == m.harness) then
					return
				end
			end
			table.insert(out, { harness = m.harness, model = m.value })
		end
		local models = listed(props.models) :: { ModelPicker.Model }
		for _, m in models do
			if m.value == props.model:peek() then
				add(m, false)
			end
		end
		for _, m in models do
			add(m, true)
		end
		for _, m in models do
			add(m, false)
		end
		return out
	end
	local compare_pick = ui.use_state(nil :: string?)
	local function agents_now(): { Agent }
		return props.agents:get()
	end
	local function agent_picked(key: string): boolean
		for _, a in agents_now() do
			if agent_key(a) == key then
				return true
			end
		end
		return false
	end
	local function flip_agent(key: string)
		local out: { Agent } = {}
		local had = false
		for _, a in props.agents:peek() do
			if agent_key(a) == key then
				had = true
			else
				table.insert(out, a)
			end
		end
		if not had then
			local cut = string.find(key, "\n", 1, true) :: number
			table.insert(out, { harness = string.sub(key, 1, cut - 1), model = string.sub(key, cut + 1) })
		end
		props.agents:set(out)
	end
	local function agent_items(): { Dropdown.Item }
		local items: { Dropdown.Item } = {}
		local headed: { [string]: boolean } = {}
		for _, m in listed(props.models) :: { ModelPicker.Model } do
			local h = harness_named(m.harness)
			if h then
				local out = h.state == "error"
				table.insert(items, {
					value = agent_key({ harness = m.harness, model = m.value }),
					label = m.label,
					mark = h.mark,
					heading = if headed[m.harness] then nil else h.label,
					disabled = out,
					tip = if out then h.error else nil,
				})
				headed[m.harness] = true
			end
		end
		return items
	end
	local function agent_names(): string
		local names: { string } = {}
		for _, a in agents_now() do
			local label = a.model
			for _, m in listed(props.models) :: { ModelPicker.Model } do
				if m.harness == a.harness and m.value == a.model then
					label = m.label
				end
			end
			table.insert(names, label)
		end
		return table.concat(names, ", ")
	end
	local function tick(on: () -> boolean): Node
		return ui.div {
			w = 16,
			h = 16,
			shrink = 0,
			self = "center",
			rounded = ui.raw(5, "the mockup's checkbox"),
			border = 1,
			border_color = function(): string
				return if on() then "$accent" else "$border"
			end,
			bg = function(): string
				return if on() then "$accent" else "#00000000"
			end,
			color = "$accent.text",
			items = "center",
			justify = "center",
			ui.div {
				opacity = function(): number
					return if on() then 1 else 0
				end,
				Icon { name = "check", size = 12 },
			},
		}
	end
	local function agents_picker(trigger: (menu: Dropdown.Menu) -> Node): Node
		return Dropdown {
			value = compare_pick,
			items = agent_items,
			search = locale.t("ds.composer.compare.search"),
			label = locale.t("ds.composer.compare.agents") :: any,
			width = 300,
			keep_open = true,
			placement = { side = side(), align = "start", offset = 6 },
			on_choose = function(v: string)
				flip_agent(v)
				return nil
			end,
			trailing_item = function(item: Dropdown.Item): Node
				return tick(function(): boolean
					return agent_picked(item.value)
				end)
			end,
			head = ui.row {
				w_full = true,
				px = "$space.2",
				pt = "$space.1",
				items = "center",
				justify = "between",
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				ui.text { locale.t("ds.composer.compare.with"), weight = "$font.weight.medium" },
				ui.text {
					function(): string
						return locale.s("ds.composer.compare.picked", { n = #agents_now() })
					end,
				},
			},
			trigger = trigger,
		}
	end
	local function compare_options(): Node
		return ui.row {
			w_full = true,
			h_full = true,
			items = "center",
			gap = "$space.1",
			min_w = 0,
			pointer_events = "none",
			agents_picker(function(menu: Dropdown.Menu): Node
				return Button {
					id = "composer-compare-agents",
					tone = "ghost",
					size = "xs",
					gap = "$space.1",
					shrink = 1,
					min_w = 0,
					label = function(): string
						return locale.s("ds.composer.compare.agents_label", { names = agent_names() })
					end,
					on_click = menu.toggle,
					Icon { name = "users-group-rounded", size = 12 },
					ui.text { agent_names, color = "$text.primary", truncate = true, min_w = 0 },
					Icon { name = "alt-arrow-down", size = 12 },
				}
			end),
			ui.row {
				id = "composer-compare-where",
				h = OPTION_H,
				px = "$space.2",
				gap = "$space.1",
				items = "center",
				shrink = 0,
				text_size = "$font.size.xs",
				color = "$text.secondary",
				Icon {
					name = function(): Icon.Name
						return if props.worktrees() then "worktree" else "folder"
					end,
					size = 12,
				},
				ui.text {
					function(): string
						return locale.s(if props.worktrees() then "ds.composer.compare.worktrees" else "ds.composer.compare.folder")
					end,
				},
			},
		}
	end
	local stack_hovered = ui.use_state(false)
	local stack = agents_picker(function(menu: Dropdown.Menu): Node
		return MarkStack.Trigger {
			id = "composer-compare-stack",
			label = function(): string
				return locale.s("ds.composer.compare.count", { n = #agents_now() })
			end,
			open = menu.open,
			hovered = stack_hovered,
			on_click = menu.toggle,
			stack = MarkStack.Stack {
				id = "composer-compare-mark",
				marks = agents_now,
				key = agent_key,
				mark = function(a: any, size: number): Node
					local h = harness_named(a.harness)
					return if h then Mark { name = h.mark, size = size, bare = true } else ui.div {}
				end,
			},
			ui.text {
				function(): string
					return locale.s("ds.composer.compare.count", { n = #agents_now() })
				end,
				text_size = "$font.size.sm",
				weight = "$font.weight.semibold",
				color = "$text.primary",
			},
			Icon { name = "alt-arrow-down", size = 12 },
		}
	end)
	return { first = first_agents, options = compare_options, stack = stack }
end

return M
