--!strict

local git = require("@ds/git")
local Badge = require("@ds/badge")
local Button = require("@ds/button")
local FadeText = require("@ds/fade_text")
local Icon = require("@ds/icon")
local IconButton = require("@ds/icon_button").IconButton
local ListRow = require("@ds/list_row").ListRow
local SearchField = require("@ds/search_field")
local Tabs = require("@ds/tabs")
local banner = require("@ds/banner")
local people = require("@ds/people")
local progress = require("@ds/progress")
local pull_item = require("./pull_item")

local HEAD, EVERY = 35, 300 * 1000
local FILTERS = { "authored", "reviewing", "all" }
local SAID: { [string]: string } = { authored = "git_page.mine", reviewing = "git_page.to_review", all = "git_page.all" }

type Lists = { [string]: { items: { pull_item.Item }, total: number } }

local function encoded(s: string): string
	return (string.gsub(s, "[^%w%-%._~/]", function(c: string): string
		return string.format("%%%02X", string.byte(c))
	end))
end

-- The Git page's pull requests: their section under Changes, and the one opened beside them.
return function(zeron: any, pulls: any, Viewer: any, commits: any)
	local M = {}
	local loaded: { [string]: State<Lists?> } = {}
	local function lists_of(repo: string): State<Lists?>
		loaded[repo] = loaded[repo] or ui.state(`github.git_page.{repo}`, nil :: Lists?)
		return loaded[repo]
	end

	local moved = ui.state("github.git_page.moved", 0)

	local Section = ui.component(function(): Node
		local at = ui.use_context("git_page", nil) :: any
		local told = ui.use_context("git_page_pulls", nil) :: any
		local open = ui.use_context("git_page_open", nil) :: any
		local fold = ui.use_context("git_page_fold", nil) :: any
		if not at or not told then
			return ui.div {}
		end
		local kept = zeron.store("git_page", { filter = "authored" })
		local first = kept:peek()
		local filter = ui.use_state(if type(first) == "table" and SAID[first.filter] then first.filter else "authored")
		local query, searching = ui.use_state(""), ui.use_state(false)
		local failed = ui.use_state(nil :: string?)
		local loading = ui.use_state(false)
		local tick = ui.use_state(0)
		local offset = ui.use_state(0)
		local asked = 0

		local repo = ui.computed(function(): string?
			local v = at:get()
			return if v then pulls.preferred(v.remotes) else nil
		end)
		local function lists(): Lists?
			local r = repo:get()
			return if r then lists_of(r):get() else nil
		end

		ui.effect(function()
			local r = repo:get()
			local v = at:get()
			local _ = moved:get() + tick:get() + (if v and v.head then #v.head else 0)
			if not r then
				return
			end
			asked += 1
			local mine = asked
			ui.after(0, function()
				loading:set(true)
				local got: Lists, waiting = {}, #FILTERS
				for _, f in FILTERS do
					pulls.list(r, { filter = f }):after(function(page: any)
						if mine ~= asked then
							return
						end
						got[f] = { items = page.items, total = page.totalCount or #page.items }
						waiting -= 1
						if waiting == 0 then
							ui.batch(function()
								loading:set(false)
								failed:set(nil)
								lists_of(r):set(got)
							end)
						end
					end, function(why: any)
						if mine == asked then
							asked += 1
							loading:set(false)
							failed:set(if type(why) == "table" and why.message then tostring(why.message) else tostring(why))
						end
					end)
				end
			end)
		end)
		ui.every(EVERY, function()
			if zeron.window(true).shown then
				tick:set(tick:peek() + 1)
			end
		end)

		ui.effect(function()
			local r = repo:get()
			if not r then
				told:set(nil)
				return
			end
			local l = lists()
			local v = at:peek()
			local branches: { [string]: any } = {}
			for _, item in if l then l.all.items else {} do
				if item.headRefName and not item.cross and not branches[item.headRefName] then
					branches[item.headRefName] = {
						url = item.url,
						number = item.number,
						title = item.title,
						headRefName = item.headRefName,
						sha = item.sha,
						words = zeron.s("git_page.open_pr", { number = item.number }),
					}
				end
			end
			told:set({ branches = branches, base = v and v.base, create = zeron.s("git_page.create_pr"), new = `https://github.com/{r}/compare/` })
		end)
		ui.on_cleanup(function()
			told:set(nil)
		end)

		local function create()
			local r, v = repo:peek(), at:peek()
			if not r then
				return
			end
			local own = v and v.branch
			local base = v and v.base
			zeron.open_url(
				if own and base and own ~= base
					then `https://github.com/{r}/compare/{encoded(base)}...{encoded(own)}?expand=1`
					else `https://github.com/{r}/compare`
			)
		end

		local function row(item: pull_item.Item): Node
			local login = item.author and item.author.login
			local said = pull_item.status(zeron, item)
			local ci = item.ci and item.ci.state
			return ListRow {
				class = "github-git-page-pull",
				label = `#{item.number} {item.title}`,
				selected = function(): boolean
					local v = open and open:get()
					return v ~= nil and v.url == item.url
				end,
				on_click = function()
					if not open then
						return
					end
					local v = open:peek()
					open:set(if v and v.url == item.url
						then nil
						else { url = item.url, number = item.number, title = item.title, headRefName = item.headRefName, sha = item.sha, cross = item.cross })
				end,
				ui.column {
					w_full = true,
					px = "$space.3",
					py = "$space.2",
					gap = "$space.1",
					ui.row {
						w_full = true,
						gap = "$space.2",
						items = "center",
						FadeText { item.title, grow = 1, min_w = 0, text_size = "$font.size.md", color = "$text.primary" },
						Badge.PullRequest { state = (if item.isDraft then "draft" else "open") :: any, number = item.number, size = "sm" },
					},
					ui.row {
						w_full = true,
						gap = "$zeron.space.tight",
						items = "center",
						people.face(pull_item.who(login, item.author and item.author.avatarUrl), 14),
						FadeText { if said ~= "" then said else (login or ""), grow = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
						if ci == "passed"
							then ui.div { shrink = 0, color = "$success", Icon { name = "check-circle", size = 13 } }
							elseif ci == "failed" then ui.div { shrink = 0, color = "$zeron.tone.danger.ink", Icon { name = "close-circle", size = 13 } }
							else nil,
					},
				},
			}
		end

		local options: { any } = {}
		for _, f in FILTERS do
			table.insert(options, { value = f, label = zeron.s(SAID[f]), count = function(): any
				local l = lists()
				return if l then l[f].total else ""
			end })
		end
		local function folded(): boolean
			return fold ~= nil and fold:get()
		end
		return ui.column {
			id = "github-git-page",
			w_full = true,
			h_full = true,
			ui.row {
				w_full = true,
				h = HEAD,
				shrink = 0,
				pr = "$space.2",
				gap = "$space.1",
				items = "center",
				ui.row {
					role = "button",
					label = zeron.s("page.pulls"),
					focusable = true,
					cursor = "pointer",
					grow = 1,
					min_w = 0,
					h_full = true,
					pl = "$space.2",
					gap = "$space.1",
					items = "center",
					on_click = function()
						if fold then
							fold:set(not fold:peek())
						end
					end,
					git.chevron(function(): number
						return if folded() then 90 else 0
					end),
					ui.text { zeron.t("page.pulls"), shrink = 0, text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
					ui.text {
						function(): string
							local l = lists()
							return if l then tostring(l.all.total) else ""
						end,
						tabular = true,
						text_size = "$font.size.sm",
						color = "$text.tertiary",
					},
				},
				IconButton { icon = "search", label = zeron.s("board.search"), size = "sm", tone = "quiet", lit = searching, on_click = function()
					local now = not searching:peek()
					searching:set(now)
					if not now then
						query:set("")
					end
				end },
				IconButton { icon = "plus", label = zeron.s("git_page.new"), size = "sm", tone = "quiet", on_click = create },
			},
			ui.show(function(): boolean
				return searching:get()
			end, ui.div { w_full = true, shrink = 0, px = "$space.2", pb = "$zeron.space.tight", SearchField { value = query, placeholder = zeron.t("board.search"), size = "sm", w_full = true, autofocus = true } }),
			ui.div {
				w_full = true,
				shrink = 0,
				px = "$space.2",
				pb = "$zeron.space.tight",
				Tabs { options = options, value = filter, size = "sm", look = "pill", on_change = function(f: string)
					filter:set(f)
					offset:set(0)
					kept:set({ filter = f })
				end },
			},
			ui.presence(function(): string
				local l = lists()
				if not l then
					return if failed:get() then "failed" else "loading"
				end
				local shown: { string } = {}
				for _, item in l[filter:get()].items do
					if pull_item.matches(zeron, item, query:get()) then
						table.insert(shown, ui.json.encode({ item.number, item.title, pull_item.status(zeron, item) }))
					end
				end
				return `{filter:get()}|{query:get()}|{table.concat(shown, ",")}`
			end, function(key: string): Node
				if key == "loading" then
					return ui.row { w_full = true, grow = 1, items = "center", justify = "center", progress.ProgressRing { size = 16, tone = "neutral", label = zeron.s("page.pulls") } }
				elseif key == "failed" then
					return ui.div {
						w_full = true,
						p = "$space.2",
						banner.Callout { tone = "danger", title = zeron.s("board.failed_title"), body = failed:peek() or "", action = { label = zeron.s("viewer.try_again"), on_click = function()
							failed:set(nil)
							tick:set(tick:peek() + 1)
						end } },
					}
				end
				local l = lists() :: Lists
				local list = l[filter:peek()]
				local rows: { Node } = {}
				for _, item in list.items do
					if pull_item.matches(zeron, item, query:peek()) then
						table.insert(rows, row(item))
					end
				end
				if #rows == 0 then
					return ui.row {
						w_full = true,
						grow = 1,
						px = "$space.3",
						items = "center",
						justify = "center",
						ui.text {
							if query:peek() ~= ""
								then zeron.s("board.empty.nomatch_title", { q = query:peek() })
								else zeron.s(if filter:peek() == "reviewing" then "git_page.none_to_review" else "git_page.none"),
							text_align = "center",
							text_size = "$font.size.sm",
							color = "$text.tertiary",
						},
					}
				end
				if list.total > #list.items and query:peek() == "" then
					table.insert(rows, ui.row {
						w_full = true,
						py = "$space.1",
						justify = "center",
						Button { zeron.s("git_page.more", { n = list.total - #list.items }), tone = "ghost", size = "xs", on_click = function()
							zeron.open_url(`https://github.com/{repo:peek() or ""}/pulls`)
						end },
					})
				end
				return ui.scroll { w_full = true, h_full = true, offset = offset, ui.column { w_full = true, table.unpack(rows) } }
			end, { w_full = true, grow = 1, min_h = 0 }),
		}
	end)

	function M.section(): Node
		return Section {}
	end

	function M.pull(): Node
		local open = ui.use_context("git_page_open", nil) :: any
		local ask = ui.use_context("git_page_ask", nil) :: any
		if not open then
			return ui.div {}
		end
		return ui.presence(function(): string
			local v = open:get()
			return if v then v.url else ""
		end, function(url: string): Node
			if url == "" then
				return ui.div {}
			end
			local v = open:peek()
			return Viewer {
				tab = { data = { url = url, number = v and v.number } },
				on_acted = function(what: string)
					moved:set(moved:peek() + 1)
					local owner, name, number = pulls.parse(url)
					if owner and name and number then
						commits.refresh(`{owner}/{name}`, number)
					end
					if what == "merge" and ask then
						ask:set({ op = "fetch" })
					end
				end,
			}
		end, { w_full = true, h_full = true })
	end

	return M
end
