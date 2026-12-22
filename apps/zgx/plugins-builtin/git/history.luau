--!strict

local Changes = require("@ds/git_changes")
local git = require("@ds/git")
local Badge = require("@ds/badge")
local FadeText = require("@ds/fade_text")
local IconButton = require("@ds/icon_button").IconButton
local ToggleButton = require("@ds/toggle_button")
local SearchField = require("@ds/search_field")
local EmptyState = require("@ds/empty_state")
local Button = require("@ds/button")
local Rail = require("@ds/rail")
local Tooltip = require("@ds/tooltip")
local ContextMenu = require("@ds/context_menu")
local ListRow = require("@ds/list_row").ListRow
local motion = require("@ds/motion")
local Dialog = require("@ds/dialog").Dialog
local TextField = require("@ds/text_field")
local Icon = require("@ds/icon")
local people = require("@ds/people")
local progress = require("@ds/progress")
local banner = require("@ds/banner")
local skeleton = require("@ds/skeleton")
local control = require("@ds/control")
local graph = require("./graph")
local Lanes = require("./lanes")

local ROW, LANE, MAX_LANES, ROW_DIM = Lanes.ROW, Lanes.LANE, Lanes.MAX_LANES, 0.6
local GRAPH_SHARE, COMPACT_W, COMPACT_ENTER, COMPACT_EXIT = 0.34, 48, 160, 184

local SHA_WIDTH = 520
local when_short, when_whole, refs_of = Lanes.when_short, Lanes.when_whole, Lanes.refs_of
type Ref = Lanes.Ref

return function(zeron: any, Repo: any, words: any)
	local function chip(r: Ref, max_w: number?): Node
		if r.kind == "head" then
			return Badge.Badge { r.name, icon = "git-branch", tone = "accent", max_w = max_w, tooltip = zeron.s("history.ref_head", { name = r.name }), tooltip_delay = 350 }
		elseif r.kind == "tag" then
			return Badge.Badge { r.name, icon = "tag", tone = "warning", max_w = max_w, tooltip = zeron.s("history.ref_tag", { name = r.name }), tooltip_delay = 350 }
		elseif r.kind == "remote" then
			return Badge.Badge { r.name, icon = "cloud", tone = "info", max_w = max_w, tooltip = zeron.s("history.ref_remote", { name = r.name }), tooltip_delay = 350 }
		end
		return Badge.Badge { r.name, icon = "git-branch", max_w = max_w, tooltip = zeron.s("history.ref_branch", { name = r.name }), tooltip_delay = 350 }
	end
	local function more_badge(refs: { Ref }, hidden: number): Node
		local lines: { string } = {}
		for i = #refs - hidden + 1, #refs do
			local r = refs[i]
			local kind = if r.kind == "tag" then "tag" elseif r.kind == "remote" then "remote" else "branch"
			table.insert(lines, zeron.s(`history.ref_line.{kind}`, { name = r.name }))
		end
		return Badge.Badge {
			`+{hidden}`,
			class = "git-ref-more",
			tooltip = table.concat(lines, "\n"),
			tooltip_delay = 350,
			label = zeron.s("history.ref_more", { n = hidden }),
		}
	end

	local function chips(raw: { string }?, most: number?, remotes: { string }?): { Node }
		local refs = refs_of(raw, remotes)
		local keep = most or 2
		local out: { Node } = {}
		for i, r in refs do
			if i > keep then
				table.insert(out, more_badge(refs, #refs - keep))
				break
			end
			table.insert(out, chip(r))
		end
		return out
	end

	local function given(c: any, model: any): any
		local s = model.status:peek()
		return {
			sha = c.sha,
			subject = c.subject,
			author = c.author,
			email = c.email,
			at = c.at,
			parents = c.parents,
			refs = c.refs,
			remote_url = s and s.remote_url,
			session = model.id,
		}
	end

	local function face(c: any, size: number): Node
		return ui.div {
			class = "git-commit-face",
			provide = { git_face = size },
			relative = true,
			shrink = 0,
			w = size,
			h = size,
			tooltip = Tooltip { if c.email and c.email ~= "" then `{c.author} <{c.email}>` else c.author },
			people.face({ id = c.email or c.author, name = c.author }, size),
			ui.div { absolute = true, left = 0, top = 0, w = size, h = size, zeron.slot("commit.face", { w = size, h = size }) },
		}
	end

	local REF_RATIO, SUBJECT_MIN, REF_MAX, REF_GAP = 0.45, 80, 112, 5
	local ref_widths: { [string]: number } = {}
	local ref_widths_seen = ui.state("git.ref_widths_seen", 0)
	local function ref_key(r: Ref): string
		return `{r.kind}|{r.name}`
	end
	local function ref_width(r: Ref): number
		return ref_widths[ref_key(r)] or math.min(22 + utf8.len(r.name) :: number * 5.7, REF_MAX)
	end
	local RefChips = ui.component(function(props: { refs: { Ref }, room: () -> number }): Node
		local refs = props.refs
		local function shown(): number
			ref_widths_seen:get()
			local room = props.room()
			local n = 0
			for count = 1, #refs do
				local hidden = #refs - count
				local sum = 0
				for i = 1, count do
					sum += ref_width(refs[i])
				end
				if hidden > 0 then
					sum += 14 + #tostring(hidden) * 6
				end
				sum += (count + (if hidden > 0 then 1 else 0) - 1) * REF_GAP
				if sum <= room then
					n = count
				end
			end
			return n
		end
		local items: { Node } = {}
		for i, r in refs do
			table.insert(items, ui.show(function(): boolean
				return i <= shown()
			end, chip(r, REF_MAX)))
		end
		table.insert(items, ui.presence(function(): string
			local hidden = #refs - shown()
			return if hidden > 0 then tostring(hidden) else ""
		end, function(key: string): Node
			if key == "" then
				return ui.div {}
			end
			return more_badge(refs, tonumber(key) :: number)
		end))
		local measure: Node? = nil
		local unknown: { Node } = {}
		for _, r in refs do
			local k = ref_key(r)
			if not ref_widths[k] then
				table.insert(unknown, ui.div {
					shrink = 0,
					on_resize = function(size)
						if size.w > 0 and ref_widths[k] ~= size.w then
							ref_widths[k] = size.w
							ui.after(0, function()
								ref_widths_seen:set(ref_widths_seen:peek() + 1)
							end)
						end
					end,
					chip(r, REF_MAX),
				})
			end
		end
		if #unknown > 0 then
			measure = ui.row { absolute = true, left = 0, top = 0, opacity = 0, pointer_events = false, aria_hidden = true, gap = REF_GAP, table.unpack(unknown) }
		end
		if measure then
			table.insert(items, measure)
		end
		return ui.row { class = "git-commit-refs", shrink = 0, relative = true, gap = REF_GAP, items = "center", table.unpack(items) }
	end)

	local CommitRow = ui.component(function(props: {
		c: any,
		row: graph.Row?,
		lanes: number,
		model: any,
		wide: () -> boolean,
		on_open: () -> (),
		menu: () -> { any },
		focus: Lanes.Focus,
		geom: State<Lanes.Geometry>,
		around: Lanes.Around,
	}): Node
		local c = props.c
		local focus = props.focus
		local main_w = ui.use_state(0)
		local end_w = ui.use_state(0)
		local function room(): number
			local inner = main_w:get()
			local area = math.min(inner * REF_RATIO, math.max(inner - SUBJECT_MIN - REF_GAP, 0))
			local taken = end_w:get()
			if taken > 0 then
				area -= taken + REF_GAP
			end
			return math.max(area, 0)
		end
		local function on_path(): boolean
			local p = focus.path:get()
			return props.row ~= nil and p ~= nil and props.row.color == p
		end
		local subject = if c.subject ~= "" then c.subject else zeron.s("history.no_subject")
		local line = ui.row {
			w_full = true,
			h = ROW,
			relative = true,
			pl = if props.row then 0 else "$space.3",
			pr = "$space.3",
			gap = "$space.2",
			items = "center",
			ui.div {
				absolute = true,
				left = 0,
				top = 0,
				right = 0,
				bottom = 0,
				bg = "$hover",
				pointer_events = false,
				aria_hidden = true,
				opacity = ui.tween(ui.computed(function(): number
					return if on_path() and focus.active:get() then 0.7 else 0
				end), motion.hover()),
			},
			if props.row then Lanes.cell(props.row, props.lanes, if Lanes.is_head(c.refs) then "head" else "dot", focus, c.sha, props.geom, props.around) else nil,
			ui.row {
				class = "git-commit-words",
				grow = 1,
				min_w = 0,
				h = ROW,
				gap = "$space.2",
				items = "center",
				opacity = ui.tween(ui.computed(function(): number
					if not focus.active:get() or props.row == nil or on_path() then
						return 1
					end
					return ROW_DIM
				end), motion.hover()),
			ui.row {
				class = "git-commit-main",
				grow = 1,
				min_w = 0,
				gap = "$space.2",
				items = "center",
				on_resize = function(size)
					if math.abs(main_w:peek() - size.w) > 0.5 then
						main_w:set(size.w)
					end
				end,
				FadeText {
					subject,
					grow = 1,
					min_w = SUBJECT_MIN,
					text_size = "$font.size.md",
					color = if c.subject ~= "" then "$text.primary" else "$text.tertiary",
				},
				RefChips { refs = refs_of(c.refs, c.remotes), room = room },
				ui.row {
					class = "git-commit-end",
					shrink = 0,
					max_w = REF_MAX,
					overflow = "hidden",
					items = "center",
					on_resize = function(size)
						if math.abs(end_w:peek() - size.w) > 0.5 then
							end_w:set(size.w)
						end
					end,
					zeron.slot("commit", { direction = "row", gap = "$space.1", items = "center" }),
				},
			},
			face(c, 18),
			ui.text {
				when_short(c.at),
				shrink = 0,
				min_w = ui.raw(30, "the widest short date, so they line up"),
				align = "right",
				tabular = true,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				tooltip = Tooltip { when_whole(c.at) },
			},
			ui.show(props.wide, ui.text { string.sub(c.sha, 1, 7), shrink = 0, font = "$font.mono", text_size = "$font.size.xs", color = "$text.tertiary" }),
			},
		}
		local body = ListRow {
			class = "git-commit-row",
			provide = { git_commit = given(c, props.model) },
			h = ROW,
			label = subject,
			on_click = props.on_open,
			on_hover = function(inside: boolean)
				focus.row(c.sha, if inside and props.row then props.row.color else nil)
			end,
			line,
		}
		return ContextMenu {
			label = subject,
			ring = "$radius.sm",
			w_full = true,
			items = function()
				return props.menu()
			end,
			body,
		}
	end)

	local function sha_chip(sha: string): Node
		local copied = ui.use_state(false)
		return ui.row {
			id = "git-commit-sha",
			role = "button",
			label = zeron.s("history.copy_sha"),
			tooltip = Tooltip { zeron.t("history.copy_sha") },
			focusable = true,
			cursor = "pointer",
			shrink = 0,
			h = 20,
			px = "$space.1",
			gap = "$space.1",
			items = "center",
			rounded = "$radius.md",
			bg = "$zeron.secondary.bg",
			hover = { bg = "$hover" },
			focus = control.ring,
			on_click = function()
				ui.clipboard.write(sha)
				copied:set(true)
				ui.after(1200, function()
					copied:set(false)
				end)
			end,
			ui.text {
				function(): string
					return if copied:get() then zeron.s("history.copied") else string.sub(sha, 1, 7)
				end,
				font = "$font.mono",
				text_size = "$font.size.xs",
				color = function(): string
					return if copied:get() then "$accent" else "$text.secondary"
				end,
			},
		}
	end

	local CommitDetail = ui.component(function(props: { model: any, c: any, narrow: boolean, on_back: (() -> ())?, open_sha: (sha: string) -> () }): Node
		local model, c = props.model, props.c
		model.commit_info(c.sha)
		local id = if c.base then `{c.base}..{c.sha}` else c.sha
		local answer = ui.state(`git.commit.{id}`, nil :: any)
		local failed = ui.state(`git.commit.{id}.failed`, nil :: any)
		if not answer:peek() then
			model.commit_changes(c.sha, function(a: any)
				answer:set(a)
			end, function(p: any)
				failed:set(p)
			end, c.base)
		end
		local filter = ui.state(`git.commit.{id}.filter`, "")
		local open = ui.state(`git.commit.{id}.open`, {} :: { [string]: boolean })
		local folded = ui.state(`git.commit.{id}.folded`, {} :: { [string]: boolean })
		local whole = ui.state(`git.commit.{id}.whole`, false)
		local function info(): any
			local i = model.infos:get()[c.sha]
			return if type(i) == "table" then i else nil
		end
		local function lines_of(f: Changes.File): { any }?
			local d = model.diff_of(f, answer:get())
			return if d then d.lines else nil
		end
		local parents: { Node } = {}
		for _, p in c.parents or {} do
			table.insert(parents, ui.row {
				role = "link",
				label = zeron.s("history.open_parent", { sha = string.sub(p, 1, 7) }),
				cursor = "pointer",
				focusable = true,
				shrink = 0,
				h = 20,
				px = "$space.1",
				items = "center",
				rounded = "$radius.md",
				hover = { bg = "$hover" },
				focus = control.ring,
				on_click = function()
					props.open_sha(p)
				end,
				ui.text { string.sub(p, 1, 7), font = "$font.mono", text_size = "$font.size.xs", color = "$text.secondary" },
			})
		end
		local function by(w: any): Node
			return ui.row {
				w_full = true,
				gap = "$space.2",
				items = "center",
				flex_wrap = true,
				face(w, 20),
				ui.text { w.author, shrink = 0, text_size = "$font.size.sm", weight = "$font.weight.medium", color = "$text.primary" },
				ui.text { when_whole(w.at), shrink = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
				ui.show(function(): boolean
					local i = info()
					return i ~= nil and i.committer ~= "" and i.committer ~= w.author
				end, ui.text {
					function(): string
						local i = info()
						return if i then zeron.s("history.committed_by", { name = i.committer }) else ""
					end,
					shrink = 0,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				}),
			}
		end
		local refs_clip, refs_room = ui.ref(), ui.ref()
		local head = ui.column {
			id = "git-commit-head",
			w_full = true,
			shrink = 0,
			px = ui.raw(git.text_inset(), "the card's text inset: its edge and padding"),
			gap = "$space.2",
			provide = { git_commit = given(c, model) },
			ui.row {
				w_full = true,
				gap = "$space.2",
				items = "start",
				if props.on_back
					then IconButton { icon = "alt-arrow-left", label = zeron.s("history.back"), tone = "quiet", tooltip_side = "bottom", on_click = props.on_back }
					else nil,
				ui.text {
					if c.subject ~= "" then c.subject else zeron.s("history.no_subject"),
					grow = 1,
					min_w = 0,
					wrap = true,
					selectable = true,
					text_size = "$font.size.lg",
					weight = "$font.weight.medium",
					color = "$text.primary",
				},
			},
			ui.show(function(): boolean
				local i = info()
				return i ~= nil and i.body ~= ""
			end, ui.column {
				w_full = true,
				gap = "$space.1",
				ui.presence(function(): string
					return if whole:get() then "whole" else "cut"
				end, function(key: string): Node
					return ui.text {
						function(): string
							local i = info()
							return if i then i.body else ""
						end,
						w_full = true,
						wrap = true,
						lines = if key == "whole" then nil else 8,
						selectable = true,
						text_size = "$font.size.md",
						line_height = "$font.line.md",
						color = "$text.secondary",
					}
				end, { w_full = true }),
				ui.show(function(): boolean
					local i = info()
					local _, n = string.gsub(if i then i.body else "", "\n", "")
					return n >= 8
				end, Button {
					function(): string
						return zeron.s(if whole:get() then "history.body_less" else "history.body_more")
					end,
					tone = "ghost",
					size = "xs",
					on_click = function()
						whole:set(not whole:peek())
					end,
				}),
			}),
			if c.author then by(c) else ui.presence(function(): string
				return if info() then "known" else ""
			end, function(key: string): Node
				return if key == "" then ui.div {} else by(info())
			end, { w_full = true }),
			ui.row {
				id = "git-commit-facts",
				w_full = true,
				ml = ui.raw(-((ui.theme.get("space.1") :: number?) or 4), "the id chip's own padding"),
				gap = "$space.2",
				items = "center",
				sha_chip(c.sha),
				if #parents > 0
					then ui.row {
						shrink = 0,
						gap = "$space.1",
						items = "center",
						ui.text {
							if props.narrow then zeron.t("history.parents_n", { n = #parents }) else zeron.t("history.parents", { n = #parents }),
							text_size = "$font.size.xs",
							color = "$text.tertiary",
						},
						if props.narrow then nil else ui.row { gap = "$space.1", items = "center", table.unpack(parents) },
					}
					else nil,
				ui.row {
					ref = refs_clip,
					shrink = 1,
					min_w = 0,
					overflow = "hidden",
					fade_x = function(): { number }
						return { 0, if (refs_room.width or 0) > (refs_clip.width or 0) + 0.5 then 16 else 0 }
					end,
					items = "center",
					ui.row { ref = refs_room, shrink = 0, gap = "$space.1", items = "center", table.unpack(chips(c.refs, if props.narrow then 1 else 2, c.remotes)) },
				},
				ui.div { grow = 1 },
				ui.show(function(): boolean
					return info() ~= nil
				end, ui.row {
					shrink = 0,
					gap = "$space.2",
					items = "center",
					ui.text {
						function(): string
							local i = info()
							return if i then zeron.s("history.files", { n = i.files }) else ""
						end,
						text_size = "$font.size.xs",
						color = "$text.tertiary",
					},
					ui.presence(function(): string
						local i = info()
						return if i then `{i.adds}/{i.dels}` else ""
					end, function(): Node
						local i = info()
						return Badge.DiffStat { added = if i then i.adds else 0, removed = if i then i.dels else 0 }
					end),
				}),
				ui.row { class = "git-commit-head-end", shrink = 0, items = "center", zeron.slot("commit.head", { direction = "row", gap = "$space.1", items = "center" }) },
			},
		}
		return ui.column {
			id = "git-commit",
			w_full = true,
			grow = 1,
			min_h = 0,
			gap = "$space.3",
			head,
			ui.presence(function(): string
				return if failed:get() then "failed" elseif answer:get() then "files" else "loading"
			end, function(key: string): Node
				if key == "failed" then
					local said = words(failed:peek(), model.status:peek())
					return banner.Callout { tone = "danger", title = said.title, body = said.body }
				elseif key == "loading" then
					return ui.column { w_full = true, gap = "$space.2", p = "$space.2", skeleton.Bar { w_full = true, h = 14 }, skeleton.Bar { w = 220, h = 14 }, skeleton.Bar { w = 260, h = 14 } }
				end
				local files = Repo.to_files(answer:peek().files)
				if #files == 0 then
					return EmptyState { icon = "git-commit", title = zeron.s("history.no_files_title"), body = zeron.s("history.no_files_body"), size = "sm", fill = true }
				end
				return Changes.panel {
					id = "git-commit-files",
					files = files,
					filter = filter,
					narrow = true,
					columns = if props.narrow then 1 else 2,
					folded = folded,
					open = open,
					lines = lines_of,
				}
			end, { w_full = true, grow = 1, min_h = 0, enter = { opacity = { 0, 1 }, duration = 120 } }),
		}
	end)

	local HistoryView = ui.component(function(props: { model: any, wide: boolean, panel: any? }): Node
		local model = props.model
		local wide = props.wide
		local offset = ui.state(`git.{model.id}.history_scroll`, 0)
		local query = ui.state(`git.{model.id}.history_typed`, model.history_query:peek())
		local all = model.history_all
		local seen = ui.use_state(0)
		local width = ui.use_state(0)
		local geom = ui.use_state({ spacing = LANE, compact = false, rail = false } :: Lanes.Geometry)
		local branching = ui.use_state(false)
		local branch_from = ui.use_state("")
		local branch_name = ui.use_state("")
		local focus = Lanes.use_focus()
		if not model.history:peek() then
			model.load_history(false)
		end
		local typed_at = 0
		ui.effect(function()
			local q = query:get()
			if q == model.history_query:peek() then
				return
			end
			typed_at += 1
			local mine = typed_at
			ui.after(250, function()
				if mine == typed_at and query:peek() ~= model.history_query:peek() then
					model.history_query:set(query:peek())
					offset:set(0)
					model.load_history(false)
				end
			end)
		end)
		local searching = function(): boolean
			return model.history_query:get() ~= ""
		end
		local laid = ui.computed(function(): { rows: { graph.Row }, lanes: number, commits: { any } }
			local h = model.history:get()
			local commits = if h then h.commits else {}
			if searching() then
				return { rows = {}, lanes = 0, commits = commits }
			end
			local rows, widest = graph.layout(commits)
			return { rows = rows, lanes = math.min(widest, MAX_LANES), commits = commits }
		end)
		ui.effect(function()
			local w = width:get()
			local lanes = laid:get().lanes
			local rail = all:get()
			if w <= 0 then
				return
			end
			local columns = 18 + 30 + (if w >= SHA_WIDTH then 52 else 0) + 3 * 8 + 12
			local natural = lanes * LANE + 6
			local target = natural
			if lanes > 1 and natural > COMPACT_W then
				local content = math.max(w - columns - SUBJECT_MIN, COMPACT_W)
				local share = math.max(w * GRAPH_SHARE, COMPACT_W)
				target = math.min(natural, content, share)
				target = if target >= natural then natural else math.floor(target / 2) * 2
			end
			local spacing = if lanes > 0 then math.max(target - 6, 0) / math.max(lanes, 1) else LANE
			local was = geom:peek()
			local subject = w - columns - target
			local compact = lanes > 1
				and (if was.compact then subject < COMPACT_EXIT or spacing < 5 else subject < COMPACT_ENTER or spacing < 4)
			local now = { spacing = math.min(spacing, LANE), compact = compact, rail = rail }
			if now.spacing ~= was.spacing or now.compact ~= was.compact or now.rail ~= was.rail then
				geom:set(now)
			end
		end)
		local keys = ui.computed(function(): { string }
			local l = laid:get()
			local out: { string } = {}
			for i, c in l.commits do
				local r = l.rows[i]
				local sig: { string } = { tostring(l.lanes) }
				if r then
					table.insert(sig, tostring(r.col))
					for _, line in r.lines do
						table.insert(sig, `{line.a}{line.b}{line.from}{line.to}{line.color}`)
					end
				end
				out[i] = `{c.sha}:{table.concat(sig, ",")}`
			end
			local h = model.history:get()
			if h and h.more then
				table.insert(out, "more")
			end
			return out
		end)
		local index = ui.computed(function(): { [string]: number }
			local map: { [string]: number } = {}
			for i, k in keys:get() do
				map[k] = i
			end
			return map
		end)
		local function find(sha: string): any?
			for _, x in laid:peek().commits do
				if x.sha == sha then
					return x
				end
			end
			return nil
		end
		local panel = props.panel
		local function open_commit(sha: string)
			local c = find(sha)
			if c and panel then
				Repo.open_commit(panel, model.id, c)
			end
		end
		local function menu_of(c: any): { any }
			local entries: { any } = {
				{
					label = zeron.s("history.menu.copy_sha"),
					icon = "copy",
					on_select = function()
						ui.clipboard.write(c.sha)
					end,
				},
				{
					label = zeron.s("history.menu.copy_subject"),
					icon = "copy",
					on_select = function()
						ui.clipboard.write(c.subject)
					end,
				},
				{ separator = true },
				{
					label = zeron.s("history.menu.branch_here"),
					icon = "git-branch",
					on_select = function()
						branch_from:set(c.sha)
						branch_name:set("")
						branching:set(true)
					end,
				},
			}
			local extra = zeron.menu_entries("commit", given(c, model))
			if #extra > 0 then
				table.insert(entries, { separator = true })
				for _, e in extra do
					table.insert(entries, e)
				end
			end
			return entries
		end
		local function list(): Node
			return ui.div {
				id = "git-history",
				w_full = true,
				grow = 1,
				min_h = 0,
				relative = true,
				on_resize = function(size)
					seen:set(size.h)
					width:set(size.w)
				end,
				ui.list {
					w_full = true,
					h_full = true,
					offset = offset,
					overscan = 8,
					heights = function(): { number }
						local hs: { number } = {}
						for i = 1, #keys:get() do
							hs[i] = ROW
						end
						return hs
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
										return zeron.s(if model.history_loading_state:get() then "loading" else "history.older")
									end,
									tone = "ghost",
									size = "xs",
									on_click = function()
										model.load_history(true)
									end,
								},
							}
						end
						local i = index:peek()[key]
						local l = laid:peek()
						local c = if i then l.commits[i] else nil
						if not c then
							return ui.div { h = ROW }
						end
						return ui.div {
							w_full = true,
							CommitRow {
								c = c,
								row = l.rows[i],
								lanes = l.lanes,
								geom = geom,
								around = { above = if i > 1 and l.rows[i - 1] then l.rows[i - 1].color else nil, below = l.rows[i + 1] ~= nil },
								model = model,
								wide = function(): boolean
									return width:get() >= SHA_WIDTH
								end,
								on_open = function()
									open_commit(c.sha)
								end,
								menu = function(): { any }
									return menu_of(c)
								end,
								focus = focus,
							},
						}
					end,
					row_text = function(i: number): string
						local c = laid:peek().commits[i]
						return if c then c.subject else ""
					end,
				},
				Rail {
					id = "git-history-rail",
					offset = offset,
					extent = function(): number
						return #keys:get() * ROW
					end,
					view = seen,
				},
			}
		end
		local function base_pill(): Node
			return ui.show(function(): boolean
				local s = model.status:get()
				return s ~= nil and s.base ~= nil and ((s.base_ahead or 0) > 0 or (s.base_behind or 0) > 0)
			end, ui.row {
				id = "git-history-base",
				shrink = 0,
				h = 24,
				px = "$zeron.space.tight",
				gap = "$space.1",
				items = "center",
				rounded = "$radius.full",
				bg = "$zeron.secondary.bg",
				tooltip = Tooltip {
					function(): string
						local s = model.status:get()
						return zeron.s("history.base_tip", { base = (s and s.base) or "", ahead = (s and s.base_ahead) or 0, behind = (s and s.base_behind) or 0 })
					end,
				},
				ui.text {
					function(): string
						local s = model.status:get()
						return `↑{(s and s.base_ahead) or 0}`
					end,
					tabular = true,
					text_size = "$font.size.sm",
					color = "$accent",
				},
				ui.text {
					function(): string
						local s = model.status:get()
						return `↓{(s and s.base_behind) or 0}`
					end,
					tabular = true,
					text_size = "$font.size.sm",
					color = "$warning",
				},
			})
		end
		local function card(): Node
			return ui.column {
				w_full = true,
				grow = 1,
				min_h = 0,
				rounded = git.RADIUS,
				bg = "$zeron.settings.card",
				border = git.EDGE,
				border_color = "$zeron.settings.edge",
				overflow = "hidden",
				ui.row {
					id = "git-history-head",
					w_full = true,
					h = Changes.HEAD,
					shrink = 0,
					pl = "$space.3",
					pr = git.HEAD_END,
					gap = "$space.2",
					items = "center",
					FadeText {
						function(): string
							local h = model.history:get()
							local n = if h then #h.commits else 0
							if searching() then
								return zeron.s("history.found", { n = n, more = if h and h.more then "yes" else "no" })
							end
							local s = model.status:get()
							local branch = (s and s.branch) or ""
							if model.history_all:get() then
								return zeron.s(if h and h.more then "history.head_all_more" else "history.head_all", { n = n })
							end
							return zeron.s(if h and h.more then "history.head_more" else "history.head", { n = n, branch = branch })
						end,
						grow = 1,
						min_w = 0,
						text_size = "$font.size.sm",
						weight = "$font.weight.medium",
						color = "$text.secondary",
					},
					ui.row {
						id = "git-history-tools",
						shrink = 0,
						gap = git.HEAD_GAP,
						items = "center",
					base_pill(),
					ToggleButton {
						on = all,
						icon = "git-merge",
						label = zeron.s("history.all_branches"),
						size = "md",
						on_change = function()
							offset:set(0)
							model.load_history(false)
						end,
					},
					ui.presence(function(): string
						return if model.acting:get() == "fetch" then "fetching" else "idle"
					end, function(key: string): Node
						if key == "fetching" then
							return ui.row { w = 24, h = 24, items = "center", justify = "center", progress.ProgressRing { size = 14, tone = "neutral", label = zeron.s("history.fetching") } }
						end
						return IconButton {
							icon = "refresh",
							label = zeron.s("history.fetch"),
							size = "md",
							tone = "quiet",
							on_click = function()
								model.act("fetch", "fetch", nil, function()
									model.load_history(false)
								end)
							end,
						}
					end, { shrink = 0 }),
					},
				},
				ui.div { h = 1, w_full = true, shrink = 0, bg = "$zeron.settings.rule", aria_hidden = true },
				ui.div {
					w_full = true,
					shrink = 0,
					p = "$space.1",
					theme = { radius = { md = control.nest(git.RADIUS, git.EDGE, "$space.1") } },
					SearchField { value = query, placeholder = zeron.t("history.search"), size = "sm", quiet = true, w_full = true },
				},
				ui.div { h = 1, w_full = true, shrink = 0, bg = "$zeron.settings.rule", aria_hidden = true },
				ui.presence(function(): string
					local a = model.act_problem:get()
					return if a and a.what == "fetch" then `{a.problem.reason}:{a.problem.words}` else ""
				end, function(key: string): Node
					if key == "" then
						return ui.div {}
					end
					local a = model.act_problem:peek()
					local said = words(a.problem, model.status:peek())
					return ui.column {
						w_full = true,
						p = "$space.2",
						banner.Callout {
							tone = "danger",
							title = zeron.s("history.fetch_failed"),
							body = said.body,
							on_dismiss = function()
								model.act_problem:set(nil)
							end,
						},
					}
				end, { w_full = true, shrink = 0 }),
				ui.presence(function(): string
					local h = model.history:get()
					if model.history_problem:get() and not h then
						return "failed"
					end
					if not h then
						return "loading"
					end
					if #h.commits == 0 then
						return if searching() then "none_found" else "empty"
					end
					return "list"
				end, function(key: string): Node
					if key == "failed" then
						local said = words(model.history_problem:peek(), model.status:peek())
						return ui.column {
							w_full = true,
							p = "$space.3",
							banner.Callout {
								tone = "danger",
								title = said.title,
								body = said.body,
								action = {
									label = zeron.s("try_again"),
									on_click = function()
										model.load_history(false)
									end,
								},
							},
						}
					elseif key == "loading" then
						local rows: { Node } = {}
						for n = 1, 8 do
							table.insert(rows, ui.row {
								w_full = true,
								h = ROW,
								px = "$space.3",
								gap = "$space.3",
								items = "center",
								skeleton.Bar { w = 8, h = 8, rounded = "$radius.full" },
								skeleton.Bar { w = ui.raw(120 + (n * 37) % 140, "a subject's length, varied"), h = 10 },
								ui.div { grow = 1 },
								skeleton.Bar { w = 18, h = 18, rounded = "$radius.full" },
							})
						end
						return ui.column { id = "git-history-loading", w_full = true, pt = "$space.1", table.unpack(rows) }
					elseif key == "none_found" then
						return EmptyState {
							icon = "search",
							title = zeron.s("history.none_found_title"),
							body = function(): string
								return zeron.s("history.none_found_body", { query = model.history_query:get() })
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
		end
		local new_branch = Dialog {
			open = branching,
			title = zeron.t("branches.new_title"),
			body = function(): string
				return zeron.s("history.branch_from", { sha = string.sub(branch_from:get(), 1, 7) })
			end,
			confirm = {
				label = zeron.s("branches.create"),
				on_click = function()
					local name = string.gsub(string.gsub(branch_name:peek(), "^%s+", ""), "%s+$", "")
					if name == "" then
						return
					end
					branching:set(false)
					model.act("switch", "switch", { branch = name, create = true, start = branch_from:peek() }, function()
						model.branches:set(nil)
						model.load_history(false)
					end)
				end,
			},
			TextField {
				value = branch_name,
				name = zeron.s("branches.name"),
				placeholder = zeron.t("branches.name_placeholder"),
				autofocus = true,
			},
		}
		return ui.column {
			w_full = true,
			grow = 1,
			min_h = 0,
			card(),
			new_branch,
		}
	end)

	local CommitView = ui.component(function(props: { model: any, c: any, wide: boolean, panel: any? }): Node
		local model = props.model
		local panel = props.panel
		return CommitDetail {
			model = model,
			c = props.c,
			narrow = not props.wide,
			open_sha = function(p: string)
				if not panel then
					return
				end
				local h = model.history:peek()
				for _, x in (h and h.commits) or {} do
					if x.sha == p then
						Repo.open_commit(panel, model.id, x)
						return
					end
				end
				Repo.open_commit(panel, model.id, { sha = p, subject = "", parents = {}, refs = {} })
			end,
		}
	end)

	return HistoryView, CommitView, { Detail = CommitDetail, face = face, given = given, more_badge = more_badge, sha_chip = sha_chip }
end
