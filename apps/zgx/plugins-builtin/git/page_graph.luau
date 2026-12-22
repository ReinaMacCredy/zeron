--!strict

local git = require("@ds/git")
local Badge = require("@ds/badge")
local Button = require("@ds/button")
local ContextMenu = require("@ds/context_menu")
local Dropdown = require("@ds/dropdown")
local EmptyState = require("@ds/empty_state")
local FadeText = require("@ds/fade_text")
local Icon = require("@ds/icon")
local IconButton = require("@ds/icon_button").IconButton
local ListRow = require("@ds/list_row").ListRow
local Menu = require("@ds/menu")
local Rail = require("@ds/rail")
local SearchField = require("@ds/search_field")
local Tooltip = require("@ds/tooltip")
local banner = require("@ds/banner")
local motion = require("@ds/motion")
local progress = require("@ds/progress")
local control = require("@ds/control")
local status = require("@ds/status")
local graph = require("./graph")
local Lanes = require("./lanes")

local ROW, DETAIL_ROW, HEAD, COLUMNS = Lanes.ROW, 26, 36, 28
local SPACING, LEAST, MOST_LANES, GRAPH_SHARE = 13, 6, 16, 0.3
local DATE_W, AUTHOR_W, FACE_W, SHA_W, END = 104, 92, 26, 62, ui.raw(10, "the mockup's")
local CHIP_GAP = ui.raw(7, "the mockup's")
local MOVE_MS, EASE = 200, "cubicBezier(.2, .8, .2, 1)"
local FILES_SHOWN, NEW_MOST = 12, 20
local DRAFT = "*"

local function when(at: number): string
	local day = (string.gsub(os.date("%d", at) :: string, "^0", ""))
	local same_year = os.date("%Y", at) == os.date("%Y")
	return if same_year then `{day} {os.date("%b %H:%M", at)}` else `{day} {os.date("%b %Y", at)}`
end

return function(zeron: any, Repo: any, words: any, Parts: any)
	-- A chat's status, or the quiet dot of one at rest.
	local function chat_dot(chat: any): Node
		if status.KINDS[chat.status] then
			return status.StatusDot { kind = chat.status, size = 6 }
		end
		return ui.div { w = 6, h = 6, shrink = 0, rounded = "$radius.full", bg = "$text.tertiary" }
	end

	local function chip(r: Lanes.Ref, color: string, chat: any?, wide: () -> boolean): Node
		local tag, remote = r.kind == "tag", r.kind == "remote"
		return Badge.Badge {
			r.name,
			size = "md",
			max_w = function(): number
				return if wide() then 150 else 88
			end,
			color = if tag then "$warning" else color,
			look = if r.kind == "head" then "solid" elseif remote then "outline" else "soft",
			icon = if tag then "tag" elseif remote then "cloud" else "git-branch",
			lead = if chat then chat_dot(chat) else nil,
			tooltip = if chat
				then zeron.s("page.ref_chat", { name = r.name, title = chat.title or "" })
				else zeron.s(`history.ref_{r.kind}`, { name = r.name }),
			tooltip_delay = 350,
		}
	end

	-- A branch's chip: a press opens what can be done to it.
	local function branch_chip(r: Lanes.Ref, color: string, chat: any?, wide: () -> boolean, items: () -> { any }): Node
		local open_at: ((x: number, y: number) -> boolean)? = nil
		local box = ui.ref()
		return ui.div {
			ref = box,
			class = "git-page-ref",
			shrink = 0,
			cursor = "pointer",
			role = "button",
			label = r.name,
			on_click = function()
				local el = box:peek()
				if open_at and el then
					open_at(el.x, el.y + el.height + 4)
				end
			end,
			ContextMenu {
				label = r.name,
				items = items,
				hook = function(open: (x: number, y: number) -> boolean)
					open_at = open
				end,
				chip(r, color, chat, wide),
			},
		}
	end

	local Row = ui.component(function(props: { c: any, row: graph.Row?, lanes: number, geom: any, focus: Lanes.Focus, around: Lanes.Around, width: State<number>, model: any, on: any, open: State<string?>, draft: boolean, unpushed: boolean }): Node
		local c, m, on, focus = props.c, props.model, props.on, props.focus
		local head = Lanes.is_head(c.refs)
		local merge = #(c.parents or {}) > 1
		local color = if props.row then Lanes.hue(props.row.color) else "$text.tertiary"
		local dimmed = ui.computed(function(): boolean
			return props.row ~= nil and focus.active:get() and focus.path:get() ~= props.row.color
		end)
		local function wider(than: number): () -> boolean
			return function(): boolean
				return props.width:get() >= than
			end
		end
		local mark: Lanes.Mark = if props.draft then "draft" elseif head then "head" elseif merge then "merge" else "dot"
		local cell = if props.row then Lanes.cell(props.row, props.lanes, mark, focus, c.sha, props.geom, props.around) else ui.div { w = ui.raw(10, "the mockup's"), shrink = 0 }
		local fade = ui.tween(ui.computed(function(): number
			return if dimmed:get() then 0.5 else 1
		end), motion.hover())
		if props.draft then
			return ContextMenu {
				label = zeron.t("page.changes"),
				w_full = true,
				items = on.draft_menu,
				ListRow {
					id = "git-page-uncommitted",
					h = ROW,
					label = function(): string
						local s = m.status:get()
						return zeron.s("page.uncommitted", { n = (s and s.changes) or 0 })
					end,
					on_click = on.to_message,
					ui.row {
						w_full = true,
						h = ROW,
						pr = END,
						items = "center",
						cell,
						ui.text {
							function(): string
								local s = m.status:get()
								return zeron.s("page.uncommitted", { n = (s and s.changes) or 0 })
							end,
							grow = 1,
							min_w = 0,
							truncate = true,
							opacity = fade,
							text_size = "$font.size.md",
							weight = "$font.weight.medium",
							color = "$text.secondary",
						},
						ui.text {
							function(): string
								local n = 0
								for _, f in m.files:get() do
									if f.stage == "all" or f.stage == "some" then
										n += 1
									end
								end
								return zeron.s("page.staged", { n = n })
							end,
							shrink = 0,
							pl = "$space.2",
							opacity = fade,
							text_size = "$font.size.sm",
							color = "$text.tertiary",
						},
					},
				},
			}
		end
		local ended = ui.use_state(false)
		local refs = Lanes.refs_of(c.refs, c.remotes, true)
		local tip: string? = nil
		local chips: { Node } = {}
		local function fits(): number
			local w = props.width:get()
			return if w >= 760 then 3 elseif w >= 560 then 2 else 1
		end
		for i, r in refs do
			if (r.kind == "branch" or r.kind == "head") and not tip then
				tip = r.name
			end
			local node = if r.kind == "tag"
				then chip(r, color, nil, wider(420))
				else branch_chip(r, color, if r.kind == "remote" then nil else on.chats()[r.name], wider(420), function(): { any }
					return on.actions.branch_menu(r.name, c.sha, r.kind == "remote")
				end)
			table.insert(chips, ui.show(function(): boolean
				return i <= fits()
			end, node))
		end
		if #refs > 1 then
			table.insert(chips, ui.presence(function(): string
				return if #refs > fits() then tostring(#refs - fits()) else ""
			end, function(n: string): Node
				return if n == "" then ui.div {} else Parts.more_badge(refs, tonumber(n) :: number)
			end))
		end
		local given = Parts.given(c, m)
		local subject = if c.subject ~= "" then c.subject else zeron.s("history.no_subject")
		local first = string.match(c.author or "", "^%S+") or c.author or ""
		return ContextMenu {
			label = subject,
			w_full = true,
			items = function(): { any }
				local entries = on.actions.commit_menu(c, tip, on.mine(c.sha))
				local extra = zeron.menu_entries("commit", given)
				if #extra > 0 then
					table.insert(entries, { separator = true })
					for _, e in extra do
						table.insert(entries, e)
					end
				end
				return entries
			end,
			ListRow {
				class = "git-page-commit",
				provide = { git_commit = given },
				h = ROW,
				label = subject,
				selected = function(): boolean
					return props.open:get() == c.sha
				end,
				on_click = function()
					on.toggle(c.sha)
				end,
				ui.row {
					w_full = true,
					h = ROW,
					pr = END,
					items = "center",
					cell,
					ui.row {
						grow = 1,
						min_w = 0,
						h = ROW,
						items = "center",
						opacity = fade,
						ui.row {
							grow = 1,
							min_w = 0,
							pr = "$space.3",
							items = "center",
							if #chips > 0 then ui.row { shrink = 0, mr = CHIP_GAP, gap = "$space.1", items = "center", table.unpack(chips) } else nil,
							if tip or merge or #refs > 0
								then ui.show(wider(340), ui.row {
									class = "git-page-commit-end",
									shrink = 0,
									mr = function(): any
										return if ended:get() then CHIP_GAP else 0
									end,
									items = "center",
									on_resize = function(size)
										ended:set(size.w > 0)
									end,
									zeron.slot("commit", { direction = "row", gap = "$space.1", items = "center" }),
								})
								else nil,
							FadeText {
								subject,
								shrink = 1,
								min_w = 0,
								text_size = "$font.size.md",
								weight = if head then "$font.weight.semibold" else nil,
								color = if c.subject == "" then "$text.tertiary" elseif merge then "$text.secondary" else "$text.primary",
							},
							if props.unpushed
								then ui.div { shrink = 0, ml = CHIP_GAP, color = "$accent", tooltip = Tooltip { zeron.t("page.unpushed") }, label = zeron.t("page.unpushed"), Icon { name = "arrow-up", size = 12 } }
								else nil,
						},
						ui.show(wider(420), ui.text { when(c.at), w = DATE_W, shrink = 0, tabular = true, text_size = "$font.size.sm", color = "$text.tertiary", tooltip = Tooltip { Lanes.when_whole(c.at) } }),
						ui.row {
							w = function(): number
								return if props.width:get() >= 560 then AUTHOR_W else FACE_W
							end,
							shrink = 0,
							gap = "$zeron.space.tight",
							items = "center",
							Parts.face(c, 18),
							ui.show(wider(560), FadeText { first, grow = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.tertiary" }),
						},
						ui.show(wider(640), ui.text { string.sub(c.sha, 1, 7), w = SHA_W, shrink = 0, font = "$font.mono", text_size = "$font.size.xs", color = "$text.tertiary" }),
					},
				},
			},
		}
	end)

	-- A commit unfolded in place: its words, who, its parents, its files.
	local Detail = ui.component(function(props: { c: any, row: graph.Row?, geom: any, lanes: number, height: State<number>, model: any, on: any, measured: (h: number) -> () }): Node
		local c, m, on = props.c, props.model, props.on
		local answer = ui.use_state(nil :: any)
		local failed = ui.use_state(nil :: any)
		m.commit_info(c.sha)
		m.commit_changes(c.sha, function(a: any)
			answer:set(a)
		end, function(p: any)
			failed:set(p)
		end)
		local function left(): number
			return if props.row then Lanes.width(props.lanes, props.geom:get()) else 0
		end
		local passing: { { at: number, color: number } } = {}
		if props.row then
			for _, l in props.row.lines do
				if l.to == 1 and l.b <= props.lanes then
					table.insert(passing, { at = l.b, color = l.color })
				end
			end
		end
		local parents: { Node } = {}
		for _, p in c.parents or {} do
			table.insert(parents, ui.div {
				role = "link",
				label = zeron.s("history.open_parent", { sha = string.sub(p, 1, 7) }),
				cursor = "pointer",
				focusable = true,
				shrink = 0,
				px = "$space.1",
				rounded = "$radius.sm",
				hover = { bg = "$hover" },
				focus = control.ring,
				on_click = function()
					on.reveal(p)
				end,
				ui.text { string.sub(p, 1, 7), font = "$font.mono", text_size = "$font.size.xs", color = "$text.secondary" },
			})
		end
		local function file_row(f: any): Node
			return ui.row {
				class = "git-page-detail-file",
				role = "button",
				label = f.path,
				focusable = true,
				cursor = "pointer",
				w_full = true,
				h = DETAIL_ROW,
				px = "$zeron.space.tight",
				gap = "$space.2",
				items = "center",
				rounded = "$radius.sm",
				hover = { bg = "$hover" },
				focus = control.ring,
				on_click = function()
					on.show({ kind = "commit_file", c = c, path = f.path })
				end,
				Badge.FileStatus { status = f.status },
				FadeText { f.name, shrink = 1, min_w = 0, text_size = "$font.size.md", color = "$text.primary" },
				FadeText { f.dir, grow = 1, shrink = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
				Badge.DiffStat { added = f.add, removed = f.del },
			}
		end
		return ui.div {
			class = "git-page-detail",
			w_full = true,
			h = function(): number
				return props.height:get()
			end,
			overflow = "hidden",
			relative = true,
			bg = "$hover",
			border_sides = { 0, 0, 1, 0 },
			border_color = "$zeron.settings.rule",
			ui.canvas {
				absolute = true,
				left = 0,
				top = 0,
				w = left,
				h = function(): number
					return props.height:get()
				end,
				aria_hidden = true,
				draw = function(d: any, _w: number, h: number)
					local g = props.geom:get()
					for _, p in passing do
						local x = Lanes.lane_x(p.at, g)
						d:line(x, 0, x, h, Lanes.hue(p.color), 1.5)
					end
				end,
			},
			ui.column {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				pl = function(): number
					return left() + 4
				end,
				pr = "$space.3",
				pt = "$space.2",
				pb = "$zeron.space.snug",
				gap = "$zeron.space.tight",
				on_resize = function(size)
					props.measured(size.h + 1)
				end,
				provide = { git_commit = Parts.given(c, m) },
				ui.text { if c.subject ~= "" then c.subject else zeron.s("history.no_subject"), w_full = true, wrap = true, selectable = true, text_size = "$font.size.md", line_height = "$font.line.md", color = "$text.primary" },
				ui.show(function(): boolean
					local i = m.infos:get()[c.sha]
					return type(i) == "table" and i.body ~= ""
				end, ui.text {
					function(): string
						local i = m.infos:get()[c.sha]
						return if type(i) == "table" then i.body else ""
					end,
					w_full = true,
					wrap = true,
					lines = 8,
					selectable = true,
					text_size = "$font.size.sm",
					line_height = "$font.line.sm",
					color = "$text.secondary",
				}),
				ui.row {
					w_full = true,
					flex_wrap = true,
					gap = "$space.2",
					items = "center",
					ui.text { c.author, shrink = 0, text_size = "$font.size.sm", color = "$text.secondary" },
					ui.text { Lanes.when_whole(c.at), shrink = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
					Parts.sha_chip(c.sha),
					if #parents > 0
						then ui.row {
							shrink = 0,
							gap = "$space.1",
							items = "center",
							ui.text { zeron.t("history.parents", { n = #parents }), text_size = "$font.size.sm", color = "$text.tertiary" },
							table.unpack(parents),
						}
						else ui.text { zeron.t("page.first_commit"), text_size = "$font.size.sm", color = "$text.tertiary" },
				},
				ui.presence(function(): string
					return if failed:get() then "failed" elseif answer:get() then "files" else "loading"
				end, function(key: string): Node
					if key == "failed" then
						return ui.text { words(failed:peek(), m.status:peek(), true).title, text_size = "$font.size.sm", color = "$zeron.tone.danger.ink" }
					elseif key == "loading" then
						return ui.row { h = DETAIL_ROW, items = "center", progress.ProgressRing { size = 12, tone = "neutral", label = zeron.s("loading") } }
					end
					local files = Repo.to_files(answer:peek().files)
					local rows: { Node } = {}
					for i = 1, math.min(#files, FILES_SHOWN) do
						table.insert(rows, file_row(files[i]))
					end
					if #files > FILES_SHOWN then
						table.insert(rows, Button {
							zeron.s("page.more_files", { n = #files - FILES_SHOWN }),
							tone = "ghost",
							size = "xs",
							on_click = function()
								on.show({ kind = "commit", c = c })
							end,
						})
					elseif #files == 0 then
						table.insert(rows, ui.text { zeron.t("history.no_files_title"), text_size = "$font.size.sm", color = "$text.tertiary" })
					end
					return ui.column { w_full = true, mx = ui.raw(-6, "the rows' own padding"), items = "stretch", table.unpack(rows) }
				end, { w_full = true }),
			},
		}
	end)

	-- Which branches the graph shows: every one, or the ones ticked.
	local function branch_filter(m: any, on: any): Node
		local value = ui.use_state(nil :: string?)
		local EVERY, REMOTES = "*every", "*remotes"
		local items = ui.computed(function(): { any }
			local out: { any } = {
				{ value = EVERY, label = zeron.s("history.all_branches"), icon = "git-merge" },
				{ value = REMOTES, label = zeron.s("page.show_remote"), icon = "cloud" },
			}
			local first = true
			for _, b in m.branches:get() or {} do
				if not b.remote then
					local chat = on.chats()[b.name]
					table.insert(out, {
						value = b.name,
						label = b.name,
						icon = "git-branch",
						dot = if chat then chat.status or "rest" else nil,
						heading = if first then zeron.s("page.shown") else nil,
					})
					first = false
				end
			end
			return out
		end)
		return Dropdown {
			value = value,
			items = items,
			tone = "chip",
			icon = "git-branch",
			search = zeron.t("branches.search"),
			label = zeron.s("page.shown"),
			width = 280,
			view = 320,
			placement = { side = "bottom", align = "start", offset = 4 },
			say = function(): string
				local tips = m.tips:get()
				return if not tips then zeron.s("history.all_branches") elseif #tips == 1 then tips[1] else zeron.s("page.branches", { n = #tips })
			end,
			on_open = function()
				m.load_branches()
			end,
			take = function(v: string): boolean
				if v == EVERY then
					on.set_tips(nil)
				elseif v == REMOTES then
					m.remotes:set(not m.remotes:peek())
					on.set_tips(m.tips:peek())
				else
					local tips = table.clone(m.tips:peek() or {})
					local at = table.find(tips, v)
					if at then
						table.remove(tips, at)
					else
						table.insert(tips, v)
					end
					on.set_tips(if #tips > 0 then tips else nil)
				end
				return true
			end,
			trailing_item = function(item: any): Node
				return Menu.check(function(): boolean
					local tips = m.tips:get()
					if item.value == EVERY then
						return tips == nil
					elseif item.value == REMOTES then
						return m.remotes:get()
					end
					return tips ~= nil and table.find(tips, item.value) ~= nil
				end)
			end,
		}
	end

	return ui.component(function(props: { model: any, on: any, reveal: State<string?> }): Node
		local m = props.model
		local on = table.clone(props.on)
		local id = m.id
		local offset = ui.state(`git.{id}.page_scroll`, 0)
		local open = ui.state(`git.{id}.page_open`, nil :: string?)
		local closing = ui.use_state(nil :: string?)
		local open_h, closing_h = ui.use_state(0), ui.use_state(0)
		local searching = ui.use_state(m.history_query:peek() ~= "")
		local query = ui.use_state(m.history_query:peek())
		local seen, width = ui.use_state(0), ui.use_state(0)
		local geom = ui.use_state({ spacing = SPACING, compact = false, rail = false, left = 4.5, right = 7.5, dot = 3.6 } :: Lanes.Geometry)
		local focus = Lanes.use_focus()

		-- What came since the list was last drawn: those rows open from nothing.
		local shown = ui.use_state(nil :: any)
		local entering = ui.use_state({} :: { [string]: boolean })
		local entered = ui.use_state(1)
		local function draft_of(): boolean
			local s = m.status:get()
			return s ~= nil and (s.changes or 0) > 0
		end
		ui.effect(function()
			local h, draft = m.history:get(), draft_of()
			local was = shown:peek()
			if not h then
				return
			end
			local now = { commits = h.commits, what = h.what, more = h.more, unpushed = {} :: { [string]: boolean }, draft = draft }
			for _, sha in h.unpushed or {} do
				now.unpushed[sha] = true
			end
			local fresh: { [string]: boolean } = {}
			local n = 0
			if was and was.what == h.what and #was.commits <= #h.commits + NEW_MOST then
				local known: { [string]: boolean } = {}
				for _, c in was.commits do
					known[c.sha] = true
				end
				for i = 1, math.min(#h.commits, NEW_MOST * 2) do
					if not known[h.commits[i].sha] then
						fresh[h.commits[i].sha] = true
						n += 1
					end
				end
				if draft and not was.draft then
					fresh[DRAFT] = true
					n += 1
				end
			end
			ui.batch(function()
				if n > 0 and n <= NEW_MOST and motion.ms(MOVE_MS) > 0 then
					entering:set(fresh)
					entered:set(0)
					anime.animate(entered, { value = 1, duration = MOVE_MS, ease = EASE })
				end
				shown:set(now)
			end)
		end)

		if not m.history:peek() then
			m.load_history(false)
		end
		local typed = 0
		ui.effect(function()
			local q = query:get()
			typed += 1
			local mine = typed
			if q == m.history_query:peek() then
				return
			end
			ui.after(250, function()
				if mine == typed then
					m.history_query:set(q)
					offset:set(0)
					m.load_history(false)
				end
			end)
		end)
		local function flat(): boolean
			return m.history_query:get() ~= ""
		end
		local laid = ui.computed(function(): { rows: { graph.Row }, lanes: number, commits: { any }, unpushed: { [string]: boolean }, at: { [string]: number } }
			local h = shown:get()
			local commits: { any } = if h then h.commits else {}
			local s = m.status:get()
			local head = s and s.oid
			local at: { [string]: number } = {}
			for i, c in commits do
				at[c.sha] = i
			end
			if flat() then
				return { rows = {}, lanes = 0, commits = commits, unpushed = if h then h.unpushed else {}, at = at }
			end
			if h and h.draft and head and (at[head] or not m.tips:peek()) then
				commits = table.clone(commits)
				table.insert(commits, 1, { sha = DRAFT, parents = { head }, refs = {}, subject = "" })
				for sha, i in at do
					at[sha] = i + 1
				end
				at[DRAFT] = 1
			end
			local rows, widest = graph.layout(commits, head or "")
			return { rows = rows, lanes = math.min(widest, MOST_LANES), commits = commits, unpushed = if h then h.unpushed else {}, at = at }
		end)
		ui.effect(function()
			local w, lanes = width:get(), laid:get().lanes
			if w <= 0 or lanes == 0 then
				return
			end
			local spacing = math.clamp(math.floor(w * GRAPH_SHARE / lanes * 2) / 2, LEAST, SPACING)
			if spacing ~= geom:peek().spacing then
				geom:set({ spacing = spacing, compact = false, rail = false, left = 11 - spacing / 2, right = 14 - spacing / 2, dot = math.min(3.6, spacing * 0.4) })
			end
		end)
		local function graph_w(): number
			local l = laid:get()
			return if l.lanes == 0 then 10 else Lanes.width(l.lanes, geom:get())
		end

		local mine: { of: any, set: { [string]: boolean }? } = { of = nil, set = nil }
		-- Whether the branch checked out has a commit; nil while its own tip isn't listed.
		function on.mine(sha: string): boolean?
			local l = laid:peek()
			if mine.of ~= l then
				local s = m.status:peek()
				local head = s and s.oid
				local set: { [string]: boolean }? = nil
				if head and l.at[head] then
					local held: { [string]: boolean } = { [head] = true }
					for i = l.at[head], #l.commits do
						local c = l.commits[i]
						if held[c.sha] then
							for _, p in c.parents do
								held[p] = true
							end
						end
					end
					set = held
				end
				mine = { of = l, set = set }
			end
			return if mine.set then mine.set[sha] == true else nil
		end
		function on.set_tips(tips: { string }?)
			m.tips:set(tips)
			offset:set(0)
			m.load_history(false)
		end

		local function slide(h: State<number>, to: number, done: (() -> ())?)
			if motion.ms(MOVE_MS) == 0 then
				h:set(to)
				if done then
					done()
				end
				return
			end
			anime.animate(h, { value = to, duration = MOVE_MS, ease = EASE, onComplete = done })
		end
		function on.toggle(sha: string)
			local was = open:peek()
			ui.batch(function()
				if was then
					closing:set(was)
					closing_h:set(open_h:peek())
				end
				open_h:set(0)
				open:set(if was == sha then nil else sha)
			end)
			if was then
				slide(closing_h, 0, function()
					if closing:peek() == was then
						closing:set(nil)
					end
				end)
			end
		end
		local function measured(sha: string): (h: number) -> ()
			return function(h: number)
				if open:peek() == sha and h > 1 then
					slide(open_h, h)
				end
			end
		end
		function on.reveal(sha: string)
			local l = laid:peek()
			local i = l.at[sha]
			if not i then
				return
			end
			if open:peek() ~= sha then
				on.toggle(sha)
			end
			local top = (i - 1) * ROW
			if top < offset:peek() + ROW or top > offset:peek() + seen:peek() - 6 * ROW then
				offset:set(math.max(0, top - 3 * ROW))
			end
		end
		ui.effect(function()
			local sha = props.reveal:get()
			if sha and laid:get().at[sha] then
				ui.after(0, function()
					if props.reveal:peek() == sha then
						props.reveal:set(nil)
						on.reveal(sha)
					end
				end)
			end
		end)

		local keys = ui.computed(function(): { string }
			local l = laid:get()
			local out: { string } = {}
			for i, c in l.commits do
				local r = l.rows[i]
				local sig: { string } = { tostring(l.lanes), table.concat(c.refs or {}, " "), if l.unpushed[c.sha] then "u" else "" }
				if r then
					table.insert(sig, tostring(r.col))
					for _, line in r.lines do
						table.insert(sig, `{line.a}.{line.b}.{line.from}.{line.to}.{line.color}`)
					end
				end
				out[i] = `{c.sha}:{table.concat(sig, ",")}`
			end
			local h = shown:get()
			if h and h.more then
				table.insert(out, "more")
			end
			return out
		end)
		local heights = ui.computed(function(): { number }
			local l = laid:get()
			local hs = table.create(#keys:get(), ROW)
			for sha in entering:get() do
				if l.at[sha] then
					hs[l.at[sha]] = ROW * entered:get()
				end
			end
			for _, fold in { { open:get(), open_h:get() }, { closing:get(), closing_h:get() } } do
				local i = fold[1] and l.at[fold[1]]
				if i then
					hs[i] += fold[2]
				end
			end
			return hs
		end)

		local function commit_row(key: string): Node
			local l = laid:peek()
			local sha = string.match(key, "^([^:]+):") or ""
			local i = l.at[sha]
			local c = if i then l.commits[i] else nil
			if not c then
				return ui.div { h = ROW }
			end
			local row = Row {
				c = c,
				row = l.rows[i],
				lanes = l.lanes,
				geom = geom,
				focus = focus,
				around = { below = l.rows[i + 1] ~= nil },
				width = width,
				model = m,
				on = on,
				open = open,
				draft = sha == DRAFT,
				unpushed = l.unpushed[sha] == true,
			}
			local function coming(): boolean
				return entering:get()[sha] == true
			end
			return ui.column {
				w_full = true,
				ui.div {
					w_full = true,
					shrink = 0,
					overflow = "hidden",
					h = function(): number
						return if coming() then ROW * entered:get() else ROW
					end,
					opacity = function(): number
						return if coming() then entered:get() else 1
					end,
					row,
				},
				ui.presence(function(): string
					return if open:get() == sha then "open" elseif closing:get() == sha then "closing" else ""
				end, function(k: string): Node
					if k == "" then
						return ui.div {}
					end
					return Detail {
						c = c,
						row = l.rows[i],
						geom = geom,
						lanes = l.lanes,
						height = if k == "open" then open_h else closing_h,
						model = m,
						on = on,
						measured = if k == "open" then measured(sha) else function() end,
					}
				end, { w_full = true, shrink = 0 }),
			}
		end

		local function list(): Node
			return ui.div {
				id = "git-page-commits",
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
					overscan = 8,
					-- (The keys too: a row redrawn in other colors is as tall as it was.)
					heights = function(): { number }
						keys:get()
						return heights:get()
					end,
					key = function(i: number): string
						return keys:peek()[i] or `none:{i}`
					end,
					row = function(key: string): Node
						if key == "more" then
							return ui.row {
								w_full = true,
								h = ROW,
								justify = "center",
								items = "center",
								Button {
									function(): string
										return zeron.s(if m.history_loading_state:get() then "loading" else "history.older")
									end,
									tone = "ghost",
									size = "xs",
									on_click = function()
										m.load_history(true)
									end,
								},
							}
						end
						return commit_row(key)
					end,
					row_text = function(i: number): string
						local c = laid:peek().commits[i]
						return if c then c.subject else ""
					end,
				},
				Rail {
					offset = offset,
					extent = function(): number
						local sum = 0
						for _, h in heights:get() do
							sum += h
						end
						return sum
					end,
					view = seen,
				},
			}
		end

		local function column(word: string, w: number, least: number): Node
			return ui.show(function(): boolean
				return width:get() >= least
			end, ui.text { zeron.t(word), w = w, shrink = 0, text_size = "$font.size.sm", color = "$text.tertiary" })
		end
		local function glyph(icon: string, label: string, run: () -> (), off: (() -> boolean)?, lit: any?): Node
			return IconButton { icon = icon :: any, label = label, tone = "quiet", tooltip_side = "bottom", on_click = run, disabled = off, lit = lit }
		end
		return ui.column {
			id = "git-page-graph",
			w_full = true,
			grow = 1,
			min_h = 0,
			on_resize = function(size)
				if size.w > 0 then
					width:set(size.w)
				end
			end,
			ui.row {
				w_full = true,
				h = HEAD,
				shrink = 0,
				pl = "$space.3",
				pr = "$zeron.space.tight",
				gap = "$space.1",
				items = "center",
				ui.text { zeron.t("page.graph"), shrink = 0, pr = "$space.1", text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
				branch_filter(m, on),
				ui.div { grow = 1 },
				glyph("search", zeron.s("history.search"), function()
					local now = not searching:peek()
					searching:set(now)
					if not now then
						query:set("")
					end
				end, nil, searching),
				ui.presence(function(): string
					return if m.acting:get() == "fetch" then "fetching" else "idle"
				end, function(key: string): Node
					if key == "fetching" then
						return ui.row { w = 24, h = 24, items = "center", justify = "center", progress.ProgressRing { size = 14, tone = "neutral", label = zeron.s("history.fetching") } }
					end
					return glyph("refresh", zeron.s("history.fetch"), function()
						m.act("fetch", "fetch")
					end)
				end, { shrink = 0 }),
				glyph("arrow-down", zeron.s("more.pull"), function()
					m.act("pull", "pull")
				end, function(): boolean
					local s = m.status:get()
					return m.acting:get() ~= nil or not (s and s.upstream)
				end),
			},
			ui.show(function(): boolean
				return searching:get()
			end, ui.div {
				w_full = true,
				shrink = 0,
				px = "$space.2",
				pb = "$zeron.space.tight",
				SearchField {
					value = query,
					placeholder = zeron.t("history.search"),
					size = "sm",
					w_full = true,
					autofocus = true,
					on_key = function(e: any): boolean?
						if e.key == "Escape" then
							searching:set(false)
							query:set("")
							return true
						end
						return nil
					end,
				},
			}),
			ui.row {
				w_full = true,
				h = COLUMNS,
				shrink = 0,
				pr = END,
				items = "center",
				border_sides = { 1, 0, 1, 0 },
				border_color = "$zeron.settings.rule",
				ui.text {
					function(): string
						return if graph_w() >= 48 then zeron.s("page.graph") else ""
					end,
					w = graph_w,
					pl = "$space.2",
					shrink = 0,
					truncate = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
				ui.text { zeron.t("page.description"), grow = 1, min_w = 0, truncate = true, text_size = "$font.size.sm", color = "$text.tertiary" },
				column("page.date", DATE_W, 420),
				column("page.author", AUTHOR_W, 560),
				ui.show(function(): boolean
					return width:get() < 560
				end, ui.div { w = FACE_W, shrink = 0 }),
				column("page.commit", SHA_W, 640),
			},
			ui.presence(function(): string
				local h = shown:get()
				if m.history_problem:get() and not h then
					return "failed"
				elseif not h then
					return "loading"
				elseif #laid:get().commits == 0 then
					return if flat() then "none_found" else "empty"
				end
				return "list"
			end, function(key: string): Node
				if key == "failed" then
					local said = words(m.history_problem:peek(), m.status:peek(), true)
					return ui.column {
						w_full = true,
						p = "$space.3",
						banner.Callout { tone = "danger", title = said.title, body = said.body, action = { label = zeron.s("try_again"), on_click = function()
							m.load_history(false)
						end } },
					}
				elseif key == "loading" then
					return ui.column { w_full = true, grow = 1, items = "center", justify = "center", progress.ProgressRing { size = 18, tone = "neutral", label = zeron.s("loading") } }
				elseif key == "none_found" then
					return EmptyState {
						icon = "search",
						title = zeron.s("history.none_found_title"),
						body = function(): string
							return zeron.s("history.none_found_body", { query = m.history_query:get() })
						end,
						size = "sm",
						fill = true,
					}
				elseif key == "empty" then
					return EmptyState { icon = "git-commit", title = zeron.s("history.empty_title"), body = zeron.s("history.empty_body"), size = "sm", fill = true }
				end
				return list()
			end, { w_full = true, grow = 1, min_h = 0 }),
		}
	end), chat_dot
end
