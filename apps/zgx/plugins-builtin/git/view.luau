--!strict

local Button = require("@ds/button")
local Icon = require("@ds/icon")
local IconButton = require("@ds/icon_button").IconButton
local Tooltip = require("@ds/tooltip")
local git = require("@ds/git")
local Dropdown = require("@ds/dropdown")
local EmptyState = require("@ds/empty_state")
local progress = require("@ds/progress")

local SCOPES = { "working", "branch", "turn" }
local SCOPE_ICON: { [string]: string } = { working = "pen", branch = "git-branch", turn = "chat-round-line" }

local WIDE, ROOMY = 760, 520

return function(zeron: any, Repo: any, words: any, Target: any)
	local Head = require("./head")(zeron)
	local ChangesView = require("./changes")(zeron, Repo, words)
	local HistoryView, CommitView = require("./history")(zeron, Repo, words)

	local taken: { [string]: boolean } = {}

	local function scope_chip(m: any): Node
		local value = ui.use_state(m.scope:peek() :: string?)
		ui.effect(function()
			local s = m.scope:get()
			if value:peek() ~= s then
				value:set(s)
			end
		end)
		local items: { any } = {}
		for _, s in SCOPES do
			table.insert(items, { value = s, label = zeron.s(`scope.{s}`), icon = SCOPE_ICON[s], description = zeron.s(`scope.{s}_about`) })
		end
		return ui.row {
			id = "git-scope",
			shrink = 0,
			Dropdown {
				value = value,
				items = items,
				search = false,
				tone = "chip",
				icon = function(): any
					return SCOPE_ICON[m.scope:get()] or "pen"
				end,
				label = zeron.s("scope.label"),
				width = 280,
				placement = { side = "bottom", align = "start", offset = 4 },
				on_choose = function(chosen: string)
					m.set_scope(chosen, nil)
				end,
			},
		}
	end

	local function base_chip(m: any, wrapped: State<boolean>): Node
		local value = ui.use_state(nil :: string?)
		ui.effect(function()
			local c = m.changes:get()
			local s = m.status:get()
			local now = m.base:get() or (c and c.base) or (s and s.base)
			if value:peek() ~= now then
				value:set(now)
			end
		end)
		local items = ui.computed(function(): { any }
			local out: { any } = {}
			local list = m.branches:get()
			local current = value:get()
			if not list then
				if current then
					table.insert(out, { value = current, label = current, icon = "git-branch" })
				end
				return out
			end
			for _, b in list do
				if not b.current then
					table.insert(out, { value = b.name, label = b.name, icon = if b.remote then "cloud" else "git-branch" })
				end
			end
			return out
		end)
		return ui.show(function(): boolean
			return m.scope:get() == "branch"
		end, ui.row {
			id = "git-base",
			shrink = 0,
			h = 24,
			pl = function(): any
				if not wrapped:get() then
					return 0
				end
				local tight = (ui.theme.get("zeron.space.tight") :: number?) or 6
				return ui.raw(tight * 2 + 12, "where a chip's words start: its padding, glyph and gap")
			end,
			items = "center",
			gap = "$space.1",
			ui.text {
				zeron.t("scope.against"),
				class = "git-against",
				shrink = 0,
				mb = "$zeron.space.hair",
				text_size = "$font.size.sm",
				color = "$text.secondary",
			},
			Dropdown {
				value = value,
				items = items,
				tone = "chip",
				icon = "git-branch",
				placeholder = zeron.t("scope.base_choose"),
				search = zeron.t("branches.search"),
				label = zeron.s("scope.base_label"),
				width = 280,
				placement = { side = "bottom", align = "start", offset = 4 },
				on_open = function()
					m.load_branches()
				end,
				on_choose = function(chosen: string)
					m.set_scope("branch", chosen)
				end,
			},
		})
	end

	-- To this checkout on the Git page: its words where there's room.
	local function page_chip(m: any, roomy: State<boolean>): Node
		local function go()
			local device, cwd = m.where()
			if cwd then
				Target.open(device, cwd)
			end
		end
		return ui.presence(function(): string
			return if roomy:get() then "words" else "glyph"
		end, function(key: string): Node
			if key == "glyph" then
				return IconButton { id = "git-open-page", icon = "arrow-up-right", label = zeron.s("page.open"), tone = "quiet", tooltip_side = "bottom", on_click = go }
			end
			return Button {
				id = "git-open-page",
				tone = "ghost",
				size = "xs",
				gap = "$zeron.space.tight",
				tooltip = Tooltip { zeron.t("page.open_tip") },
				on_click = go,
				Icon { name = "arrow-up-right", size = 12 },
				zeron.t("page.open"),
			}
		end, { shrink = 0 })
	end

	return ui.component(function(props: { tab: any, view: string, panel: any? }): Node
		local data = props.tab.data or {}
		local here = zeron.context("session")
		local id = data.session or (here and here.id)
		if type(id) ~= "string" or id == "" then
			return EmptyState { icon = "git-branch", title = zeron.s("tab.no_session_title"), body = zeron.s("tab.no_session_body"), fill = true }
		end
		local m = Repo.get(id)
		local shows = ui.use_state(false)
		m.watch(shows)
		local view = props.view
		local asked = `{id}|{data.opened or ""}|{data.scope or ""}`
		if not taken[asked] then
			taken[asked] = true
			if data.scope == "working" or data.scope == "branch" or data.scope == "turn" then
				m.set_scope(data.scope, nil)
			end
		end
		local width = ui.use_state("")
		local scope_wrapped = ui.use_state(false)
		local roomy = ui.use_state(false)

		local head = ui.row {
			id = "git-head",
			w_full = true,
			min_h = 40,
			py = "$space.2",
			pr = ui.raw(git.end_inset(), "the card's edge and its head's trailing inset"),
			shrink = 0,
			gap = "$space.1",
			items = "start",
			if view == "changes"
				then ui.row {
					id = "git-scope-group",
					grow = 1,
					min_w = 0,
					flex_wrap = true,
					gap = "$space.1",
					items = "center",
					on_resize = function(size)
						local now = size.h > 30
						if scope_wrapped:peek() ~= now then
							scope_wrapped:set(now)
						end
					end,
					scope_chip(m),
					base_chip(m, scope_wrapped),
				}
				else ui.div { grow = 1 },
			ui.row {
				id = "git-head-controls",
				shrink = 0,
				gap = "$space.1",
				items = "center",
				page_chip(m, roomy),
				Head.branch_switcher(m),
				Head.more_menu(m),
			},
		}

		local function phase(): string
			local p = m.problem:get()
			if p and not m.status:get() then
				return `problem:{p.reason}:{p.code or ""}`
			end
			if not m.status:get() or width:get() == "" then
				return "asking"
			end
			return `ready:{view}:{width:get()}`
		end
		local content = ui.presence(phase, function(key: string): Node
			if key == "asking" then
				return ui.column {
					w_full = true,
					grow = 1,
					items = "center",
					justify = "center",
					gap = "$space.3",
					progress.ProgressRing { size = 20, tone = "neutral", label = zeron.s("loading") },
					ui.text { zeron.t("tab.asking"), text_size = "$font.size.sm", color = "$text.tertiary" },
				}
			end
			local problem = string.match(key, "^problem:")
			if problem then
				local p = m.problem:peek()
				local said = words(p, m.status:peek())
				return EmptyState {
					icon = if p.code == "not_a_repo" or p.code == "no_checkout"
						then "folder"
						elseif p.reason == "offline" or p.reason == "timeout" then "wifi-off"
						else "plug-circle",
					title = said.title,
					body = said.body,
					action = if said.retry
						then {
							label = zeron.s("try_again"),
							on_click = function()
								m.refresh(true)
							end,
						}
						else nil,
					fill = true,
				}
			end
			local which, layout = string.match(key, "^ready:([^:]+):(.+)$")
			local wide = layout == "wide"
			if which == "history" then
				return HistoryView { model = m, wide = wide, panel = props.panel }
			elseif which == "commit" then
				local c = data.commit
				if type(c) ~= "table" or type(c.sha) ~= "string" then
					return EmptyState { icon = "git-commit", title = zeron.s("history.pick_title"), body = zeron.s("history.pick_body"), size = "sm", fill = true }
				end
				return CommitView { model = m, c = c, wide = wide, panel = props.panel }
			end
			return ChangesView { model = m, wide = wide }
		end, { w_full = true, grow = 1, min_h = 0 })

		return ui.column {
			id = "git-tab",
			class = "git-tab",
			w_full = true,
			h_full = true,
			on_visible = function(now: boolean)
				if shows:peek() ~= now then
					shows:set(now)
				end
			end,
			px = "$space.2",
			pt = if view == "commit" then "$space.3" else nil,
			pb = "$space.2",
			gap = "$space.2",
			on_resize = function(size)
				if size.w <= 0 then
					return
				end
				if roomy:peek() ~= (size.w >= ROOMY) then
					roomy:set(size.w >= ROOMY)
				end
				local now = if size.w >= WIDE then "wide" else "narrow"
				if width:peek() ~= now then
					width:set(now)
				end
			end,
			ui.show(function(): boolean
				return view ~= "commit" and m.status:get() ~= nil
			end, head),
			content,
		}
	end)
end
