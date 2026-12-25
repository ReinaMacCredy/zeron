--!strict

local git = require("@ds/git")
local Changes = require("@ds/git_changes")
local Badge = require("@ds/badge")
local Button = require("@ds/button")
local Checkbox = require("@ds/checkbox")
local ContextMenu = require("@ds/context_menu")
local Dropdown = require("@ds/dropdown")
local EmptyState = require("@ds/empty_state")
local FadeText = require("@ds/fade_text")
local Icon = require("@ds/icon")
local IconButton = require("@ds/icon_button").IconButton
local ListRow = require("@ds/list_row").ListRow
local Rail = require("@ds/rail")
local SplitButton = require("@ds/split_button")
local TextArea = require("@ds/text_area")
local Tooltip = require("@ds/tooltip")
local banner = require("@ds/banner")
local material = require("@ds/material")
local motion = require("@ds/motion")
local progress = require("@ds/progress")

local LEFT_W, HEAD, BAR, ROW, GRIP = 304, 36, 44, 30, 9
local SPLIT, SPLIT_LEAST, SPLIT_MOST = 392, 170, 540
local MOVE_MS, EASE, FADE_MS = 200, "cubicBezier(.2, .8, .2, 1)", 130
-- How long the projects may take to be told before the page says there are none.
local PATIENCE = 600

type View = { kind: string, path: string?, c: any?, name: string?, sha: string?, base: string?, sel: string? }

return function(zeron: any, Repo: any, words: any, Target: any)
	local Head = require("./head")(zeron)
	local Desk = require("./commit")(zeron)
	local Diffs = require("./diffs")(zeron, words)
	local Actions = require("./page_actions")(zeron)
	local _, _, Parts = require("./history")(zeron, Repo, words)
	local Graph = require("./page_graph")(zeron, Repo, words, Parts)
	local Queue = require("./queue")(zeron)
	local layout = zeron.store("page_layout", nil)

	local function loading(): Node
		return ui.column { w_full = true, grow = 1, items = "center", justify = "center", progress.ProgressRing { size = 18, tone = "neutral", label = zeron.s("loading") } }
	end

	local function device_name(device: string?): string?
		for _, d in zeron.devices():get() do
			if d.id == device then
				return d.name
			end
		end
		return nil
	end

	local function project_chip(): Node
		local value = ui.use_state(nil :: string?)
		ui.effect(function()
			local p = Target.now()
			local now = p and p.id
			if value:peek() ~= now then
				value:set(now)
			end
		end)
		return Dropdown {
			value = value,
			items = ui.computed(function(): { any }
				local out: { any } = {}
				for _, p in Target.projects:get() do
					table.insert(out, { value = p.id, label = p.name, icon = "folder" })
				end
				return out
			end),
			tone = "chip",
			icon = "folder",
			search = zeron.t("page.find_project"),
			label = zeron.s("page.project"),
			width = 280,
			placement = { side = "bottom", align = "start", offset = 4 },
			on_choose = function(id: string)
				for _, p in Target.projects:peek() do
					if p.id == id and p.checkouts[1] then
						Target.choose(p.checkouts[1].device, p.checkouts[1].cwd)
					end
				end
			end,
		}
	end

	local function checkout_chip(): Node
		local value = ui.use_state(nil :: string?)
		ui.effect(function()
			local _, c = Target.now()
			local now = c and c.key
			if value:peek() ~= now then
				value:set(now)
			end
		end)
		local items = ui.computed(function(): { any }
			local p = Target.now()
			local out: { any } = {}
			if not p then
				return out
			end
			local several = false
			for _, c in p.checkouts do
				several = several or c.device ~= p.checkouts[1].device
			end
			local sessions = zeron.sessions()
			local headed = false
			for _, c in p.checkouts do
				local on = if several then device_name(c.device) else nil
				if c.main then
					table.insert(out, { value = c.key, label = zeron.s("page.main"), icon = "laptop", tag = on })
				else
					local s = sessions[c.chat] or {}
					local branch = s.branch or ""
					table.insert(out, {
						value = c.key,
						label = if s.title and s.title ~= "" then s.title else branch,
						icon = "git-branch",
						dot = s.status or "rest",
						description = if on then `{branch} · {on}` else branch,
						heading = if headed then nil else zeron.s("page.worktrees"),
					})
					headed = true
				end
			end
			return out
		end)
		return Dropdown {
			value = value,
			items = items,
			tone = "chip",
			icon = "laptop",
			search = zeron.t("page.find_chat"),
			label = zeron.s("page.checkout"),
			width = 320,
			placement = { side = "bottom", align = "start", offset = 4 },
			on_choose = function(key: string)
				local p = Target.now()
				for _, c in if p then p.checkouts else {} do
					if c.key == key then
						Target.choose(c.device, c.cwd)
					end
				end
			end,
		}
	end

	local function card(props: { [any]: any }): Node
		props.rounded = git.RADIUS
		props.border = git.EDGE
		props.border_color = "$zeron.settings.edge"
		props.bg = material.pick("$zeron.settings.tint", "$zeron.settings.card")
		props.overflow = "hidden"
		return ui.column(props)
	end

	-- Changes, over the commit message and its buttons.
	local ChangesCard = ui.component(function(props: { model: any, desk: any, view: State<View>, folded: () -> boolean, fold: () -> (), chat: () -> string?, to_message: State<number> }): Node
		local m, desk, view = props.model, props.desk, props.view
		local offset, seen = ui.state(`git.{m.id}.page_files`, 0), ui.use_state(0)
		local totals = ui.computed(function(): any
			return Changes.totals(m.files:get())
		end)
		local function all_staged(): boolean
			local n = #m.files:get()
			return n > 0 and desk.staged() == n
		end

		local FileRow = ui.component(function(row: { path: string }): Node
			local path = row.path
			local over = ui.use_state(false)
			local f = m.by_path:peek()[path]
			if not f then
				return ui.div { h = ROW }
			end
			local function now(): any
				return m.by_path:get()[path] or f
			end
			local function open()
				local v = view:peek()
				view:set(if v.kind == "file" and v.path == path then { kind = "graph" } else { kind = "file", path = path })
			end
			return ContextMenu {
				label = path,
				w_full = true,
				items = function(): { any }
					local staged = (now().stage or "none") ~= "none"
					if f.status == "conflict" then
						return {}
					end
					return {
						{ label = zeron.s(if staged then "file.unstage" else "file.stage"), icon = if staged then "minus" else "plus", on_select = function()
							m.stage({ path }, not staged)
						end },
						{ separator = true },
						{ label = zeron.s("file.discard"), icon = "lucide-undo-2", danger = true, on_select = function()
							desk.ask_discard({ path })
						end },
					}
				end,
				ListRow {
					class = "git-page-file",
					h = ROW,
					label = path,
					selected = function(): boolean
						local v = view:get()
						return v.kind == "file" and v.path == path
					end,
					on_click = open,
					on_hover = function(inside: boolean)
						over:set(inside)
					end,
					ui.row {
						w_full = true,
						h = ROW,
						pl = "$space.3",
						pr = "$space.2",
						gap = "$space.2",
						items = "center",
						if f.status == "conflict"
							then ui.div { w = 16, h = 16, shrink = 0 }
							else Checkbox {
								value = function(): boolean
									return now().stage == "all"
								end,
								mixed = function(): boolean
									return now().stage == "some"
								end,
								on_change = function(on: boolean)
									m.stage({ path }, on)
								end,
								name = path,
							},
						Badge.FileStatus { status = f.status },
						FadeText { f.name, shrink = 1, min_w = 0, text_size = "$font.size.md", color = if f.status == "deleted" then "$text.tertiary" else "$text.primary" },
						FadeText { f.dir, grow = 1, shrink = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
						ui.show(function(): boolean
							return not over:get() or f.status == "conflict"
						end, ui.presence(function(): string
							local n = now()
							return `{n.add}:{n.del}`
						end, function(): Node
							local n = m.by_path:peek()[path] or f
							return Badge.DiffStat { added = n.add, removed = n.del }
						end, { shrink = 0 })),
						ui.show(function(): boolean
							return over:get() and f.status ~= "conflict"
						end, IconButton {
							icon = "lucide-undo-2",
							label = zeron.s("file.discard"),
							size = "sm",
							tone = "quiet",
							on_click = function()
								desk.ask_discard({ path })
							end,
						}),
					},
				},
			}
		end)

		local keys = ui.computed(function(): { string }
			local out: { string } = {}
			for i, f in m.files:get() do
				out[i] = `{f.status}:{f.path}`
			end
			return out
		end)
		local function files(): Node
			return ui.div {
				w_full = true,
				grow = 1,
				min_h = 0,
				relative = true,
				on_resize = function(size)
					seen:set(size.h)
				end,
				ui.list {
					w_full = true,
					h_full = true,
					offset = offset,
					overscan = 6,
					heights = function(): { number }
						return table.create(#keys:get(), ROW)
					end,
					key = function(i: number): string
						return keys:peek()[i] or `none:{i}`
					end,
					row = function(key: string): Node
						return FileRow { path = string.match(key, "^[^:]*:(.*)$") or "" }
					end,
					row_text = function(i: number): string
						local f = m.files:peek()[i]
						return if f then f.path else ""
					end,
				},
				Rail {
					offset = offset,
					extent = function(): number
						return #keys:get() * ROW
					end,
					view = seen,
				},
			}
		end

		local function upstream(): string
			local s = m.status:get()
			return if s and s.upstream then s.upstream else `{(s and s.remote) or "origin"}/{(s and s.branch) or ""}`
		end
		local function sync(): Node
			return ui.presence(function(): string
				local s = m.status:get()
				if m.acting:get() == "push" or m.acting:get() == "pull" then
					return "busy"
				elseif not s or not s.oid or not s.branch then
					return ""
				elseif s.upstream and (s.behind or 0) > 0 then
					return "pull"
				elseif (s.upstream == nil and s.remote ~= nil) then
					return "publish"
				end
				return if (s.ahead or 0) > 0 then "push" else ""
			end, function(key: string): Node
				if key == "" then
					return ui.div {}
				elseif key == "busy" then
					return ui.row { pl = "$space.2", w = 36, h = 28, items = "center", justify = "center", progress.ProgressRing { size = 14, tone = "neutral", label = zeron.s("loading") } }
				end
				local pull = key == "pull"
				return ui.div { pl = "$space.2", Button {
					id = if pull then "git-page-pull" else "git-page-push",
					tone = "secondary",
					size = "sm",
					gap = "$space.1",
					disabled = function(): boolean
						return m.acting:get() ~= nil
					end,
					tooltip = Tooltip { zeron.s(if pull then "page.pull_tip" else "page.push_tip", { where = upstream() }) },
					on_click = function()
						if pull then
							m.act("pull", "pull")
						else
							m.act("push", "push")
						end
					end,
					Icon { name = if pull then "arrow-down" else "arrow-up", size = 13 },
					function(): string
						local s = m.status:get()
						if key == "publish" then
							return zeron.s("push.publish")
						end
						return zeron.s(if pull then "pull.button" else "push.button", { n = if s then (if pull then s.behind else s.ahead) or 0 else 0 })
					end,
				} }
			end, { shrink = 0 })
		end

		return ui.column {
			w_full = true,
			h_full = true,
			ui.row {
				w_full = true,
				h = HEAD - 1,
				shrink = 0,
				pr = "$space.2",
				gap = "$space.2",
				items = "center",
				ui.row {
					role = "button",
					label = zeron.t("page.changes"),
					focusable = true,
					cursor = "pointer",
					h_full = true,
					pl = "$space.2",
					gap = "$space.1",
					grow = 1,
					min_w = 0,
					items = "center",
					on_click = props.fold,
					git.chevron(function(): number
						return if props.folded() then 90 else 0
					end),
					ui.text { zeron.t("page.changes"), shrink = 0, text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
					ui.text {
						function(): string
							return tostring(#m.files:get())
						end,
						text_size = "$font.size.sm",
						tabular = true,
						color = "$text.tertiary",
					},
				},
				ui.presence(function(): string
					local t = totals:get()
					return if t.files > 0 then `{t.add}:{t.del}` else ""
				end, function(key: string): Node
					if key == "" then
						return ui.div {}
					end
					local add, del = string.match(key, "^(%d+):(%d+)$")
					return Badge.DiffStat { added = tonumber(add) or 0, removed = tonumber(del) or 0 }
				end, { shrink = 0 }),
				ui.show(function(): boolean
					return #m.files:get() > 0
				end, Button {
					function(): string
						return zeron.s(if all_staged() then "page.unstage_all" else "stage_all")
					end,
					id = "git-page-stage-all",
					tone = "ghost",
					size = "xs",
					on_click = function()
						m.stage_all(not all_staged())
					end,
				}),
			},
			ui.column {
				w_full = true,
				shrink = 0,
				px = "$space.2",
				pb = "$space.2",
				gap = "$space.2",
				TextArea {
					value = m.message,
					placeholder = zeron.t("commit.placeholder"),
					name = zeron.s("commit.message"),
					rows = 1,
					max_rows = 6,
					w_full = true,
					take_focus = props.to_message,
					on_submit = function()
						if not desk.cannot() then
							desk.commit(false, false)
						end
					end,
					trail = ui.show(function(): boolean
						return props.chat() ~= nil
					end, ui.presence(function(): string
						return if desk.writing() then "writing" else "write"
					end, function(key: string): Node
						if key == "writing" then
							return ui.row { w = 24, h = 24, items = "center", justify = "center", progress.ProgressRing { size = 13, tone = "neutral", label = zeron.s("commit.writing") } }
						end
						return IconButton {
							id = "git-page-write",
							icon = "magic-stick",
							label = desk.write_label(),
							size = "sm",
							tone = "quiet",
							disabled = desk.cannot_write,
							on_click = desk.write,
						}
					end)),
				},
				ui.row {
					w_full = true,
					items = "center",
					ui.div {
						id = "git-page-commit",
						grow = 1,
						min_w = 0,
						SplitButton {
							desk.label,
							size = "sm",
							w_full = true,
							disabled = desk.cannot,
							items = desk.more,
							on_click = function()
								desk.commit(false, false)
							end,
						},
					},
					sync(),
				},
			},
			ui.presence(function(): string
				if m.changes_problem:get() and not m.changes:get() then
					return "failed"
				elseif not m.changes:get() then
					return "loading"
				end
				return if #m.files:get() == 0 then "empty" else "files"
			end, function(key: string): Node
				if key == "files" then
					return files()
				elseif key == "loading" then
					return loading()
				elseif key == "failed" then
					local said = words(m.changes_problem:peek(), m.status:peek(), true)
					return ui.column {
						w_full = true,
						p = "$space.2",
						banner.Callout { tone = "danger", title = said.title, body = said.body, action = { label = zeron.s("try_again"), on_click = function()
							m.changes_problem:set(nil)
							m.load_changes()
						end } },
					}
				end
				return ui.column {
					w_full = true,
					grow = 1,
					items = "center",
					justify = "center",
					ui.text { zeron.t("page.nothing"), text_size = "$font.size.sm", color = "$text.tertiary" },
				}
			end, { w_full = true, grow = 1, min_h = 0 }),
		}
	end)

	-- What the last action, or a merge left halfway, has to say.
	local function notices(m: any): Node
		local callout = ui.presence(function(): string
			local a = m.act_problem:get()
			return if a then `{a.what}:{a.problem.code or a.problem.reason}:{a.problem.words}` else ""
		end, function(key: string): Node
			if key == "" then
				return ui.div {}
			end
			local a = m.act_problem:peek()
			local said = words(a.problem, m.status:peek(), true)
			local actions: { any } = {}
			if a.what == "push" and a.problem.code == "rejected" then
				table.insert(actions, { label = zeron.s("push.pull_then_push"), primary = true, on_click = function()
					m.act("pull", "pull", nil, function()
						ui.after(0, function()
							m.act("push", "push")
						end)
					end)
				end })
			elseif said.retry and (a.what == "push" or a.what == "pull" or a.what == "fetch") then
				table.insert(actions, { label = zeron.s("try_again"), on_click = function()
					m.act_problem:set(nil)
					m.act(a.what, a.what)
				end })
			end
			return ui.div {
				w_full = true,
				pb = "$space.2",
				banner.Callout { tone = "danger", title = said.title, body = said.body, actions = actions, on_dismiss = function()
					m.act_problem:set(nil)
				end },
			}
		end, { w_full = true, shrink = 0 })
		return ui.column {
			w_full = true,
			shrink = 0,
			ui.show(function(): boolean
				local s = m.status:get()
				return s ~= nil and (s.state ~= nil or (s.conflicts or 0) > 0)
			end, ui.div {
				w_full = true,
				pb = "$space.2",
				banner.Callout {
					tone = "warning",
					title = function(): string
						local s = m.status:get()
						if s and (s.conflicts or 0) > 0 then
							return zeron.s("conflicts.title", { n = s.conflicts })
						end
						return if s then zeron.s(`state.{s.state or "merge"}`) else ""
					end,
					body = function(): string
						local s = m.status:get()
						return if s and (s.conflicts or 0) > 0 then zeron.s("conflicts.body") else zeron.s("state.commit_to_finish")
					end,
				},
			}),
			callout,
		}
	end

	local function back_bar(back: () -> (), ...: Node): Node
		return ui.row {
			w_full = true,
			h = HEAD,
			shrink = 0,
			pl = "$zeron.space.tight",
			pr = "$space.2",
			gap = "$space.2",
			items = "center",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$zeron.settings.rule",
			Button { id = "git-page-back", tone = "ghost", size = "xs", gap = "$space.1", on_click = back, Icon { name = "alt-arrow-left", size = 12 }, zeron.t("page.graph") },
			...,
		}
	end

	local function file_view(m: any, back: () -> (), f: any, of: (() -> any)?): Node
		local diffs = Diffs(m, of)
		return ui.column {
			w_full = true,
			h_full = true,
			back_bar(back, Badge.FileStatus { status = f.status }, FadeText { f.path, grow = 1, min_w = 0, text_size = "$font.size.md", color = "$text.primary" }, Badge.DiffStat { added = f.add, removed = f.del }),
			Changes.list {
				id = "git-page-diff",
				files = { f },
				bare = true,
				columns = 2,
				ranges = true,
				lines = diffs.lines,
				foot = diffs.foot,
				foot_when = diffs.foot_when,
				offset = ui.use_state(0),
			},
		}
	end

	-- Files of a commit, or of a branch against the one checked out.
	local Compared = ui.component(function(props: { model: any, sha: string, base: string?, name: string?, path: string?, back: () -> () }): Node
		local m = props.model
		local answer, failed = ui.use_state(nil :: any), ui.use_state(nil :: any)
		m.commit_changes(props.sha, function(a: any)
			answer:set(a)
		end, function(p: any)
			failed:set(p)
		end, props.base, props.base ~= nil)
		local filter = ui.use_state("")
		local open, folded = ui.use_state({} :: { [string]: boolean }), ui.use_state({} :: { [string]: boolean })
		local function of(): any
			return answer:get()
		end
		return ui.presence(function(): string
			return if failed:get() then "failed" elseif answer:get() then "files" else "loading"
		end, function(key: string): Node
			if key == "files" then
				local list = Repo.to_files(answer:peek().files)
				if props.path then
					for _, f in list do
						if f.path == props.path then
							return file_view(m, props.back, f, of)
						end
					end
				end
				local diffs = Diffs(m, of)
				local s = m.status:peek()
				return ui.column {
					w_full = true,
					h_full = true,
					back_bar(props.back, FadeText {
						zeron.s("page.compare", { from = props.name or "", base = (s and s.branch) or "HEAD" }),
						grow = 1,
						min_w = 0,
						text_size = "$font.size.md",
						color = "$text.primary",
					}),
					if #list == 0
						then EmptyState { icon = "file-diff", title = zeron.s("history.no_files_title"), size = "sm", fill = true }
						else ui.div {
							w_full = true,
							grow = 1,
							min_h = 0,
							p = "$space.2",
							Changes.panel {
								id = "git-page-compare",
								files = list,
								filter = filter,
								narrow = true,
								columns = 2,
								open = open,
								folded = folded,
								lines = diffs.lines,
								foot = diffs.foot,
								foot_when = diffs.foot_when,
							},
						},
				}
			end
			local said = if key == "failed" then words(failed:peek(), m.status:peek(), true) else nil
			return ui.column {
				w_full = true,
				h_full = true,
				back_bar(props.back),
				if said then ui.div { w_full = true, p = "$space.3", banner.Callout { tone = "danger", title = said.title, body = said.body } } else loading(),
			}
		end, { w_full = true, h_full = true })
	end)

	local Checkout = ui.component(function(props: { project: string, device: string?, cwd: string }): Node
		local m = Repo.at(props.device, props.cwd)
		local shows = ui.use_state(false)
		m.watch(shows)
		local function writer(): string?
			return Target.chat_in(props.device, props.cwd)
		end
		local desk = Desk(m, writer)
		local view: State<View> = ui.state(`git.{m.id}.page_view`, { kind = "graph" })
		local reveal = ui.use_state(nil :: string?)
		local to_message = ui.use_state(0)
		local function back()
			view:set({ kind = "graph" })
		end

		-- A merge queue lives on its project's device: this one's shows here.
		local function space_of(): string?
			local here = zeron.projects()[props.project]
			return if here and here.here == true then props.project else nil
		end
		local queue = Queue.watch(space_of)
		local function has_queue(): boolean
			return type(queue:get()) == "table"
		end
		ui.effect(function()
			if view:get().kind == "queue" and queue:get() == false then
				back()
			end
		end)
		local function pick(sel: string)
			view:set({ kind = "queue", sel = sel })
		end

		-- What the GitHub plugin is given and gives back.
		local repo = ui.use_state(nil :: any)
		local pulls = ui.use_state(nil :: any)
		local pull = ui.use_state(nil :: any)
		local ask = ui.use_state(nil :: any)
		local pulls_folded = ui.use_state(false)
		ui.effect(function()
			local s = m.status:get()
			local now = if s
				then { device = props.device, cwd = props.cwd, project = props.project, remotes = s.remotes or {}, branch = s.branch, head = s.oid, base = s.base and (string.match(s.base, "^[^/]+/(.+)$") or s.base) }
				else nil
			if ui.json.encode(repo:peek()) ~= ui.json.encode(now) then
				repo:set(now)
			end
		end)
		ui.effect(function()
			if pull:get() then
				if view:peek().kind ~= "pull" then
					view:set({ kind = "pull" })
				end
			elseif view:peek().kind == "pull" then
				back()
			end
		end)
		ui.effect(function()
			if view:get().kind ~= "pull" and pull:peek() then
				pull:set(nil)
			end
		end)
		ui.effect(function()
			local a = ask:get()
			if a and a.op == "fetch" then
				ask:set(nil)
				m.act("fetch", "fetch")
			end
		end)
		-- (A file committed or discarded has no diff left to show.)
		ui.effect(function()
			local v = view:get()
			if v.kind == "file" and m.changes:get() and not m.by_path:get()[v.path] then
				back()
			end
		end)

		local chats = ui.computed(function(): { [string]: any }
			local out: { [string]: any } = {}
			local sessions = zeron.sessions()
			for _, p in Target.projects:get() do
				if p.id == props.project then
					for _, c in p.checkouts do
						local s = c.chat and sessions[c.chat]
						if s and s.worktree and s.branch and not out[s.branch] then
							out[s.branch] = { id = c.chat, title = s.title, status = s.status }
						end
					end
				end
			end
			return out
		end)
		local on: any = {
			project = props.project,
			chats = function(): { [string]: any }
				return chats:get()
			end,
			pulls = function(): any
				return pulls:peek()
			end,
			open_pull = function(pr: any)
				pull:set(pr)
			end,
			create_pull = function(name: string)
				local at = pulls:peek()
				if at and at.new then
					local s = repo:peek()
					local function plain(x: string): string
						return (string.gsub(x, "[^%w%-%._~/]", function(c: string): string
							return string.format("%%%02X", string.byte(c))
						end))
					end
					zeron.open_url(`{at.new}{if s and s.base then plain(s.base) .. "..." else ""}{plain(name)}?expand=1`)
				end
			end,
			compare = function(name: string, sha: string)
				local s = m.status:peek()
				view:set({ kind = "compare", name = name, sha = sha, base = s and s.oid })
			end,
			only = function(name: string)
				m.tips:set({ name })
				m.load_history(false)
			end,
			show = function(v: View)
				view:set(v)
			end,
			to_message = function()
				to_message:set(to_message:peek() + 1)
			end,
			draft_menu = function(): { any }
				return {
					{ label = zeron.s("stage_all"), icon = "plus", on_select = function()
						m.stage_all(true)
					end },
					{ separator = true },
					{ label = zeron.s("page.menu.discard_all"), icon = "lucide-undo-2", danger = true, on_select = function()
						m.discard_ask:set(os.clock())
					end },
				}
			end,
		}
		local actions = Actions(m, on)
		on.actions = actions

		-- The two sections share the column: Changes' height is the one that moves.
		local kept = layout:peek()
		local split = ui.use_state(if type(kept) == "table" and tonumber(kept.split) then kept.split else SPLIT)
		local changes_folded = ui.use_state(type(kept) == "table" and kept.changes == true)
		pulls_folded:set(type(kept) == "table" and kept.pulls == true and not changes_folded:peek())
		local room, dragging, h = ui.use_state(0), ui.use_state(false), ui.use_state(0)
		local function keep()
			layout:set({ split = split:peek(), changes = changes_folded:peek(), pulls = pulls_folded:peek() })
		end
		local function has_pulls(): boolean
			return pulls:get() ~= nil
		end
		local function wanted(): number
			local all = room:get()
			if not has_pulls() then
				return if changes_folded:get() then HEAD else all
			elseif changes_folded:get() then
				return HEAD
			elseif pulls_folded:get() then
				return math.max(HEAD, all - HEAD - GRIP)
			end
			return math.clamp(split:get(), SPLIT_LEAST, math.max(SPLIT_LEAST, math.min(SPLIT_MOST, all - GRIP - 120)))
		end
		local last_room, last_split, last_pulls = -1, -1, nil :: boolean?
		ui.effect(function()
			local to = wanted()
			local at_once = room:peek() ~= last_room or split:peek() ~= last_split or has_pulls() ~= last_pulls
			last_room, last_split, last_pulls = room:peek(), split:peek(), has_pulls()
			if room:peek() <= 0 then
				return
			end
			if at_once or motion.ms(MOVE_MS) == 0 then
				h:set(to)
			else
				anime.animate(h, { value = to, duration = MOVE_MS, ease = EASE })
			end
		end)
		ui.effect(function()
			if pulls_folded:get() and changes_folded:peek() then
				changes_folded:set(false)
			end
			ui.after(0, keep)
		end)
		local function fold_changes()
			local now = not changes_folded:peek()
			ui.batch(function()
				changes_folded:set(now)
				if now then
					pulls_folded:set(false)
				end
			end)
			keep()
		end
		local from_y, from_h = 0, 0
		local over = ui.use_state(false)
		local grip = ui.div {
			id = "git-page-grip",
			w_full = true,
			h = function(): number
				return if has_pulls() then GRIP else 0
			end,
			shrink = 0,
			items = "center",
			justify = "center",
			label = zeron.t("page.resize"),
			cursor = "row_resize",
			on_hover = function(inside: boolean)
				over:set(inside)
			end,
			on_press = function(e: any)
				if changes_folded:peek() or pulls_folded:peek() then
					return
				end
				from_y, from_h = e.y, h:peek()
				dragging:set(true)
			end,
			on_pointer_move = function(e: any)
				if dragging:peek() then
					split:set(math.clamp(from_h + e.y - from_y, SPLIT_LEAST, math.max(SPLIT_LEAST, math.min(SPLIT_MOST, room:peek() - GRIP - 120))))
				end
			end,
			on_release = function()
				if dragging:peek() then
					dragging:set(false)
					keep()
				end
			end,
			on_double_click = function()
				split:set(SPLIT)
				keep()
			end,
			ui.div {
				w = 28,
				h = 3,
				rounded = "$radius.full",
				bg = "$zeron.faint",
				opacity = ui.tween(ui.computed(function(): number
					return if dragging:get() or over:get() then 1 else 0.5
				end), motion.hover()),
			},
		}
		local left = ui.column {
			w = ui.raw(LEFT_W, "the mockup's"),
			shrink = 0,
			h_full = true,
			min_h = 0,
			notices(m),
			ui.show(has_queue, ui.column {
				w_full = true,
				shrink = 0,
				pb = "$space.2",
				card {
					id = "git-page-queue-card",
					w_full = true,
					shrink = 0,
					Queue.Section {
						q = queue,
						sel = function(): string?
							local v = view:get()
							return if v.kind == "queue" then v.sel or "now" else nil
						end,
						select = function(sel: string)
							local v = view:peek()
							if v.kind == "queue" and (v.sel or "now") == sel then
								back()
							else
								pick(sel)
							end
						end,
					},
				},
			}),
			ui.column {
				w_full = true,
				grow = 1,
				min_h = 0,
				on_resize = function(size)
					room:set(size.h)
				end,
				card {
					id = "git-page-changes",
					w_full = true,
					shrink = 0,
					h = function(): number
						return h:get()
					end,
					ChangesCard { model = m, desk = desk, view = view, folded = function(): boolean
						return changes_folded:get()
					end, fold = fold_changes, chat = writer, to_message = to_message },
				},
				grip,
				ui.column {
					w_full = true,
					min_h = 0,
					grow = function(): number
						return if has_pulls() then 1 else 0
					end,
					h = function(): any
						return if has_pulls() then nil else 0
					end,
					overflow = "hidden",
					card {
						id = "git-page-pulls",
						w_full = true,
						grow = 1,
						min_h = 0,
						zeron.slot("page.pulls", { w_full = true, h_full = true }),
					},
				},
			},
		}

		local function shown(): string
			local v = view:get()
			return if v.kind == "graph" or v.kind == "pull" then v.kind else ui.json.encode({ k = v.kind, p = v.path, s = v.sha or (v.c and v.c.sha), b = v.base, n = v.name, q = v.sel })
		end
		local right = card {
			id = "git-page-main",
			grow = 1,
			min_w = 0,
			h_full = true,
			ui.presence(shown, function(): Node
				local v = view:peek()
				if v.kind == "file" then
					local f = m.by_path:peek()[v.path]
					return if f then file_view(m, back, f) else loading()
				elseif v.kind == "queue" and space_of() then
					return Queue.View {
						q = queue,
						space = space_of() :: string,
						sel = v.sel or "now",
						back = back,
						on = {
							compare = on.compare,
							select = pick,
							reveal = function(sha: string)
								reveal:set(sha)
								back()
							end,
						},
					}
				elseif v.kind == "commit_file" then
					return Compared { model = m, sha = v.c.sha, path = v.path, back = back }
				elseif v.kind == "compare" then
					return Compared { model = m, sha = v.sha :: string, base = v.base, name = v.name, back = back }
				elseif v.kind == "commit" then
					return ui.div {
						w_full = true,
						h_full = true,
						p = "$space.3",
						Parts.Detail { model = m, c = v.c, narrow = false, on_back = back, open_sha = function(sha: string)
							reveal:set(sha)
							back()
						end },
					}
				elseif v.kind == "pull" then
					local pr = pull:peek()
					return ui.column {
						w_full = true,
						h_full = true,
						back_bar(back, ui.div { grow = 1 }, if pr and pr.sha and not pr.cross
							then ui.row {
								shrink = 0,
								gap = "$space.1",
								items = "center",
								Button { Icon { name = "git-commit", size = 12 }, zeron.t("page.show_in_graph"), id = "git-page-pull-graph", tone = "ghost", size = "xs", gap = "$zeron.space.tight", on_click = function()
									reveal:set(pr.sha)
									back()
								end },
								Button { Icon { name = "git-branch", size = 12 }, zeron.t("page.check_out"), id = "git-page-pull-checkout", tone = "ghost", size = "xs", gap = "$zeron.space.tight", on_click = function()
									actions.switch(pr.headRefName)
								end },
							}
							else nil),
						ui.div { w_full = true, grow = 1, min_h = 0, zeron.slot("page.pull", { w_full = true, h_full = true }) },
					}
				end
				return Graph { model = m, on = on, reveal = reveal }
			end, { w_full = true, h_full = true, enter = { opacity = { 0, 1 }, duration = FADE_MS } }),
		}

		return ui.column {
			id = "git-page",
			w_full = true,
			h_full = true,
			provide = { git_page = repo, git_page_pulls = pulls, git_page_open = pull, git_page_ask = ask, git_page_fold = pulls_folded },
			on_visible = function(now: boolean)
				if shows:peek() ~= now then
					shows:set(now)
				end
			end,
			on_key = function(e: any): boolean?
				if e.key == "Escape" and view:peek().kind ~= "graph" then
					back()
					return true
				end
				return nil
			end,
			ui.row {
				w_full = true,
				h = BAR,
				shrink = 0,
				px = "$space.2",
				gap = "$space.1",
				items = "center",
				project_chip(),
				checkout_chip(),
				ui.div { grow = 1 },
				Head.branch_switcher(m),
				Head.more_menu(m),
			},
			ui.presence(function(): string
				local p = m.problem:get()
				return if p and not m.status:get() then `{p.code or p.reason}` else ""
			end, function(key: string): Node
				if key ~= "" then
					local said = words(m.problem:peek(), m.status:peek(), true)
					return EmptyState {
						icon = "git-branch",
						title = said.title,
						body = said.body,
						action = if said.retry then { label = zeron.s("try_again"), on_click = function()
							m.refresh(true)
						end } else nil,
						fill = true,
					}
				end
				return ui.row { w_full = true, h_full = true, px = "$space.2", pb = "$space.2", gap = "$space.2", items = "stretch", left, right }
			end, { w_full = true, grow = 1, min_h = 0 }),
			desk.dialog,
			table.unpack(actions.dialogs),
		}
	end)

	return ui.component(function(_props: any): Node
		local waited = ui.use_state(false)
		ui.after(PATIENCE, function()
			waited:set(true)
		end)
		return ui.presence(function(): string
			local p, c = Target.now()
			if p and c then
				return `{p.id}\n{c.key}`
			end
			return if waited:get() then "none" else ""
		end, function(key: string): Node
			local p, c = Target.now()
			if key == "" then
				return ui.div {}
			elseif not p or not c then
				return EmptyState { icon = "git-branch", title = zeron.s("page.no_project_title"), body = zeron.s("page.no_project_body"), fill = true }
			end
			return Checkout { project = p.id, device = c.device, cwd = c.cwd }
		end, { w_full = true, h_full = true, enter = { opacity = { 0, 1 }, duration = FADE_MS } })
	end)
end
