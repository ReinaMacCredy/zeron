--!strict

local IconButton = require("@ds/icon_button").IconButton
local Menu = require("@ds/menu")
local Glass = require("@ds/glass")
local Dropdown = require("@ds/dropdown")
local Dialog = require("@ds/dialog").Dialog
local TextField = require("@ds/text_field")

-- What a checkout's head has, a chat's and the Git page's: its branch, and what else git does.
return function(zeron: any)
	local M = {}

	function M.branch_switcher(m: any): Node
		local value = ui.use_state(nil :: string?)
		local naming = ui.use_state(false)
		local name = ui.use_state("")
		ui.effect(function()
			local s = m.status:get()
			local now = if s then s.branch or (s.oid and string.sub(s.oid, 1, 7)) else nil
			if value:peek() ~= now then
				value:set(now)
			end
		end)
		local items = ui.computed(function(): { any }
			local out: { any } = {}
			local s = m.status:get()
			local current = s and s.branch
			local list = m.branches:get()
			if not list then
				if current then
					table.insert(out, { value = current, label = current, icon = "git-branch" })
				end
				return out
			end
			for _, b in list do
				local value_of = if b.remote then b.local_name or b.name else b.name
				local tag: string? = nil
				if b.current then
					tag = zeron.s("branches.current")
				elseif b.remote then
					tag = string.match(b.name, "^([^/]+)/") or "origin"
				else
					local parts: { string } = {}
					if (b.ahead or 0) > 0 then
						table.insert(parts, `↑{b.ahead}`)
					end
					if (b.behind or 0) > 0 then
						table.insert(parts, `↓{b.behind}`)
					end
					tag = if #parts > 0 then table.concat(parts, " ") else nil
				end
				table.insert(out, {
					value = value_of,
					label = value_of,
					icon = if b.remote then "cloud" else "git-branch",
					tag = tag,
				})
			end
			return out
		end)
		local function create()
			local wanted = string.gsub(string.gsub(name:peek(), "^%s+", ""), "%s+$", "")
			if wanted == "" then
				return
			end
			naming:set(false)
			m.act("switch", "switch", { branch = wanted, create = true }, function()
				name:set("")
				m.branches:set(nil)
				zeron.toast(zeron.s("branches.created", { name = wanted }))
			end)
		end
		return ui.row {
			id = "git-branch",
			shrink = 1,
			min_w = 0,
			Dropdown {
				value = value,
				items = items,
				tone = "chip",
				icon = "git-branch",
				placeholder = zeron.t("branches.none"),
				search = zeron.t("branches.search"),
				label = zeron.s("branches.label"),
				width = 300,
				placement = { side = "bottom", align = "end", offset = 4 },
				on_open = function()
					m.load_branches()
				end,
				on_choose = function(chosen: string)
					local s = m.status:peek()
					if s and chosen == s.branch then
						return
					end
					m.act("switch", "switch", { branch = chosen }, function()
						m.branches:set(nil)
						zeron.toast(zeron.s("branches.checked_out", { name = chosen }))
					end)
				end,
				actions = {
					{
						label = zeron.t("branches.new"),
						icon = "plus",
						on_click = function()
							naming:set(true)
						end,
					},
				},
				empty = function(query: string): any
					return { title = zeron.s("branches.no_match", { query = query }) }
				end,
			},
			Dialog {
				open = naming,
				title = zeron.t("branches.new_title"),
				body = function(): string
					local s = m.status:get()
					return zeron.s("branches.new_body", { from = (s and s.branch) or "HEAD" })
				end,
				confirm = { label = zeron.s("branches.create"), on_click = create },
				TextField {
					value = name,
					name = zeron.s("branches.name"),
					placeholder = zeron.t("branches.name_placeholder"),
					autofocus = true,
					on_commit = function()
						create()
					end,
				},
			},
		}
	end

	function M.more_menu(m: any): Node
		local open = ui.use_state(false)
		local trigger = IconButton {
			id = "git-more",
			icon = "more-horizontal",
			label = zeron.s("more.label"),
			tone = "quiet",
			tooltip_side = "bottom",
			lit = open,
			on_click = function()
				open:set(true)
			end,
		}
		return ui.popover(Glass.style({
			open = open,
			anchor = trigger,
			label = zeron.s("more.label"),
			placement = { side = "bottom", align = "end", offset = 4 },
			w = ui.theme.get("zeron.menu.width") :: number?,
			p = 0,
			gap = 0,
			rounded = "$radius.lg",
			build = function(): Node
				local busy = m.acting:peek() ~= nil
				local s = m.status:peek()
				local function row(icon: string, label: string, run: () -> (), danger: boolean?, disabled: boolean?): Node
					return Menu.Row {
						icon = icon :: any,
						label = label,
						danger = danger,
						role = "menuitem",
						disabled = disabled or busy,
						on_click = function()
							open:set(false)
							run()
						end,
					}
				end
				return Menu.Group {
					row("refresh", zeron.s("more.fetch"), function()
						m.act("fetch", "fetch")
					end),
					row("arrow-down", zeron.s("more.pull"), function()
						m.act("pull", "pull")
					end, false, not (s and s.upstream)),
					row("trash-bin-minimalistic", zeron.s("more.discard_all"), function()
						m.set_scope("working", nil)
						m.discard_ask:set(os.clock())
					end, true, not s or (s.changes or 0) == 0),
				}
			end,
		}, "menu"))
	end

	return M
end
