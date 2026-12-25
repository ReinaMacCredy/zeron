--!strict

local Badge = require("@ds/badge")
local Button = require("@ds/button")
local Dialog = require("@ds/dialog").Dialog
local FadeText = require("@ds/fade_text")
local Icon = require("@ds/icon")
local IconButton = require("@ds/icon_button").IconButton
local Lightbox = require("@ds/lightbox")
local ListRow = require("@ds/list_row").ListRow
local TextArea = require("@ds/text_area")
local progress = require("@ds/progress")

local ACTION = "plugin.git.merge_queue"
local HEAD, ROW, BOX = 36, 36, "$radius.lg"
local AGAIN_MS = 2000
local PICTURE_H = 220

-- The project's merge queue on the Git page: what the engine says of it,
-- followed as it changes, and the person's own decisions about it.
return function(zeron: any)
	local M = {}

	local live: { [string]: { state: State<any>, users: number, gen: number } } = {}

	local function follow(space: string)
		local l = live[space]
		l.gen += 1
		local gen = l.gen
		local stamp: any = ui.null
		local function ask()
			if l.gen ~= gen or l.users <= 0 then
				return
			end
			ui.call(ACTION, { op = "get", space = space, seen = stamp }):after(function(r: any)
				if l.gen ~= gen then
					return
				end
				if type(r) == "table" then
					stamp = r.stamp or ui.null
					l.state:set(if type(r.queue) == "table" then r.queue else false)
				end
				ask()
			end, function(why: any)
				if l.gen ~= gen then
					return
				end
				print(`git: merge queue of {space}: {why}`)
				ui.after(AGAIN_MS, ask)
			end)
		end
		ask()
	end

	-- nil while it is asked, false when the project has none or is on another device.
	-- (The project's records can come after the page, as when Zeron starts.)
	function M.watch(space_of: () -> string?): State<any>
		local out = ui.use_state(nil :: any)
		local held = ui.use_state(nil :: string?)
		local function let_go()
			local was = held:peek()
			if was then
				local l = live[was]
				l.users -= 1
				if l.users <= 0 then
					l.gen += 1
				end
				held:set(nil)
			end
		end
		ui.effect(function()
			local space = space_of()
			if space == held:peek() then
				return
			end
			let_go()
			if not space then
				out:set(false)
				return
			end
			local l = live[space]
			if not l then
				l = { state = ui.state(`git.queue.{space}`, nil :: any), users = 0, gen = 0 }
				live[space] = l
			end
			l.users += 1
			if l.users == 1 then
				follow(space)
			end
			held:set(space)
		end)
		ui.effect(function()
			local space = held:get()
			local now = if space then live[space].state:get() else false
			if out:peek() ~= now then
				out:set(now)
			end
		end)
		ui.on_cleanup(let_go)
		return out
	end

	local function answer(space: string, q: State<any>, what: { [string]: any }, done: (() -> ())?)
		ui.call(ACTION, { op = "answer", space = space, answer = what }):after(function(page: any)
			if type(page) == "table" then
				q:set(page)
			end
			if done then
				done()
			end
		end, function(why: any)
			zeron.toast(tostring(if type(why) == "table" and why.message then why.message else why))
		end)
	end

	local function entry(q: any, id: string): any
		for _, e in q.entries or {} do
			if e.id == id then
				return e
			end
		end
		return nil
	end

	local function title_of(e: any): string
		local s = zeron.sessions()[e.chat]
		return if s and type(s.title) == "string" and s.title ~= "" then s.title else e.branch
	end

	local function names(list: { any }): string
		local out: { string } = {}
		for _, e in list do
			table.insert(out, title_of(e))
		end
		return table.concat(out, ", ")
	end

	local function in_batch(q: any): { any }
		local out: { any } = {}
		for _, id in if q.batch then q.batch.entries else {} do
			local e = entry(q, id)
			if e and e.state["is"] == "waiting" then
				table.insert(out, e)
			end
		end
		return out
	end

	local function next_up(q: any): { any }
		local taken: { [string]: boolean } = {}
		for _, id in if q.batch then q.batch.entries else {} do
			taken[id] = true
		end
		local out: { any } = {}
		for _, e in q.entries or {} do
			if e.state["is"] == "waiting" and not taken[e.id] then
				table.insert(out, e)
			end
		end
		return out
	end

	local function waiting(q: any): number
		local n = 0
		for _, e in q.entries or {} do
			if e.state["is"] == "waiting" then
				n += 1
			end
		end
		return n
	end

	local function last_landed(q: any): any
		local l = q.landed or {}
		return l[#l]
	end

	-- Branches the managing chat sent back since the last merge.
	local function returned(q: any, before: number?): { any }
		local landed = q.landed or {}
		local from = 0
		for i = #landed, 1, -1 do
			if not before or landed[i].at < before then
				from = landed[i].at
				break
			end
		end
		local out: { any } = {}
		for _, e in q.entries or {} do
			local back = e.state.at or e.at
			if e.state["is"] == "returned" and back > from and (not before or back < before) then
				table.insert(out, e)
			end
		end
		return out
	end

	local function ask_of(q: any, kind: string): any
		local asks = q.asks or {}
		for i = #asks, 1, -1 do
			if asks[i].kind and asks[i].kind["for"] == kind then
				return asks[i]
			end
		end
		return nil
	end

	-- The newest card that still asks the person about a branch at the commit it waits at.
	local function merge_ask(q: any): (any, { any })
		local asks = q.asks or {}
		for i = #asks, 1, -1 do
			local a = asks[i]
			if a.kind and a.kind["for"] == "merge" then
				local open: { any } = {}
				for _, pair in a.kind.entries or {} do
					local e = entry(q, pair[1])
					if e and e.state["is"] == "waiting" and e.commit == pair[2] and not e.approvedAt then
						table.insert(open, e)
					end
				end
				if #open > 0 then
					return a, open
				end
			end
		end
		return nil, {}
	end

	local function failing(q: any): { any }
		local out: { any } = {}
		for _, c in if q.batch then q.batch.checks or {} else {} do
			if c["is"] == "failed" then
				table.insert(out, c)
			end
		end
		return out
	end

	local function all_ran(q: any): boolean
		local list = if q.batch then q.batch.checks or {} else {}
		for _, c in list do
			if c["is"] ~= "passed" and c["is"] ~= "waived" and c["is"] ~= "skipped" then
				return false
			end
		end
		return #list > 0
	end

	-- A branch whose merge the person undid lands again only on their yes.
	local function wants_yes(q: any): boolean
		for _, e in in_batch(q) do
			if e.undone and not e.approvedAt then
				return true
			end
		end
		return false
	end

	local function waive_ask(q: any): any
		local a = ask_of(q, "waive")
		if not a then
			return nil
		end
		for _, c in failing(q) do
			if c.name == a.kind.name then
				return a
			end
		end
		return nil
	end

	-- What the queue is doing now: { glyph, row, title, lead }.
	function M.phase(q: any): any
		if q.checks == nil then
			local asked = ask_of(q, "checks")
			return {
				glyph = if asked then "ask" else "wait",
				row = zeron.s(if asked then "queue.row.checks" else "queue.row.no_checks"),
				title = zeron.s("queue.title.setup"),
				names = names(next_up(q)),
				kind = "setup",
			}
		end
		local batch = q.batch
		if batch then
			local list = in_batch(q)
			local back = returned(q)
			local n = #list
			if q.running then
				return {
					glyph = "run",
					row = zeron.s("queue.row.testing", { n = n }),
					title = if #back > 0 then zeron.s("queue.title.again", { names = names(back) }) else zeron.s("queue.title.testing", { n = n }),
					names = names(list),
					kind = "test",
				}
			end
			local a = merge_ask(q)
			if a or waive_ask(q) then
				return { glyph = "ask", row = zeron.s("queue.row.you"), title = zeron.s(if a then "queue.title.ready" else "queue.title.waive"), names = names(list), kind = "ask" }
			end
			if #failing(q) > 0 then
				return { glyph = "bad", row = zeron.s("queue.row.failed"), title = zeron.s("queue.title.failed"), names = names(list), kind = "red" }
			end
			if batch.ready then
				return { glyph = "ok", row = zeron.s("queue.row.ready"), title = zeron.s("queue.title.landing"), names = names(list), kind = "ready" }
			end
			return { glyph = "wait", row = zeron.s("queue.row.batch", { n = n }), title = zeron.s("queue.title.batch", { n = n }), names = names(list), kind = "batch" }
		end
		local last = last_landed(q)
		if last then
			local landed: { any } = {}
			for _, id in last.entries do
				local e = entry(q, id)
				if e then
					table.insert(landed, e)
				end
			end
			local n = #last.entries
			if last.undone then
				return { glyph = "back", row = zeron.s("queue.row.undone"), title = zeron.s("queue.title.undone"), names = names(landed), kind = "undone", landed = last }
			end
			return { glyph = "mrg", row = zeron.s("queue.row.merged", { n = n }), title = zeron.s("queue.row.merged", { n = n }), names = names(landed), kind = "done", landed = last }
		end
		return nil
	end

	local function glyph(kind: string): Node
		local inside: Node
		if kind == "run" then
			inside = progress.ProgressRing { size = 13, tone = "info", label = zeron.s("queue.running") }
		elseif kind == "ask" then
			inside = ui.div { w = 8, h = 8, rounded = "$radius.full", bg = "$zeron.tone.warning.ink" }
		elseif kind == "wait" then
			inside = ui.div { w = 9, h = 9, rounded = "$radius.full", border = 1.5, border_color = "$text.tertiary" }
		elseif kind == "ok" then
			inside = ui.div { color = "$success", Icon { name = "check-circle", size = 14 } }
		elseif kind == "bad" then
			inside = ui.div { color = "$zeron.tone.danger.ink", Icon { name = "close-circle", size = 14 } }
		elseif kind == "back" then
			inside = ui.div { color = "$text.tertiary", Icon { name = "lucide-undo-2", size = 14 } }
		else
			inside = ui.div { color = "$accent", Icon { name = "git-merge", size = 14 } }
		end
		return ui.row { w = 14, h = 14, shrink = 0, items = "center", justify = "center", inside }
	end

	-- What a branch was handed in with to show its change, at the commit it waits at: before, then after.
	local function pictures_of(e: any): { any }
		local out: { any } = {}
		for _, p in e.pictures or {} do
			if p.commit == e.commit then
				table.insert(out, p)
			end
		end
		return out
	end

	local function pictures_row(e: any, list: { any }): Node
		local items: { any } = {}
		for _, p in list do
			table.insert(items, { src = p.path, path = p.path, name = zeron.s(if p.kind == "before" then "queue.before" else "queue.after"), w = p.w, h = p.h, key = p.path })
		end
		local cells: { Node } = {}
		for i, p in list do
			table.insert(cells, ui.column {
				class = "git-queue-picture",
				grow = 1,
				basis = 0,
				min_w = 0,
				gap = "$space.1",
				Lightbox.Thumb {
					id = `git-queue-picture-{e.id}-{p.kind}`,
					group = `git-queue:{e.id}`,
					index = i,
					items = items,
					radius = 8,
					w_full = true,
					h = PICTURE_H,
					rounded = "$radius.md",
					border = 1,
					border_color = "$zeron.settings.edge",
					overflow = "hidden",
					ui.image { src = p.path, aria_hidden = true, w_full = true, h_full = true, fit = "contain" },
				},
				ui.text { literal = true, items[i].name, text_size = "$font.size.sm", color = "$text.secondary" },
			})
		end
		-- Alone, a picture keeps the width it has beside another.
		if #cells == 1 then
			table.insert(cells, ui.div { grow = 1, basis = 0 })
		end
		return ui.row { w_full = true, pt = "$space.2", gap = "$space.3", items = "start", table.unpack(cells) }
	end

	local function took(ms: number?): string
		if type(ms) ~= "number" then
			return ""
		end
		local s = math.floor(ms / 1000)
		if s < 60 then
			return `{s}s`
		end
		return `{s // 60}m {string.format("%02d", s % 60)}s`
	end

	local function clock(since_ms: number): string
		local s = math.max(0, os.time() - math.floor(since_ms / 1000))
		return `{s // 60}:{string.format("%02d", s % 60)}`
	end

	local function box(props: { [any]: any }): Node
		props.w_full = true
		props.rounded = BOX
		props.border = 1
		props.border_color = "$zeron.settings.edge"
		props.overflow = "hidden"
		return ui.column(props)
	end

	local function label(text: string, count: string?): Node
		return ui.row {
			pl = "$space.3",
			pb = "$space.2",
			gap = "$space.1",
			ui.text { literal = true, text, text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.tertiary" },
			if count then ui.text { literal = true, count, tabular = true, text_size = "$font.size.sm", color = "$text.tertiary" } else nil,
		}
	end

	local function rule(): Node
		return ui.div { w_full = true, h = 1, shrink = 0, bg = "$zeron.settings.rule" }
	end

	-- A row that opens under itself, as the mockup's: glyph, name, words, what is on its right.
	local Fold = ui.component(function(props: { id: string, glyph: Node?, name: string, words: (string | () -> string)?, right: Node?, open_by: State<string?>, body: () -> Node, mono: boolean? }): Node
		local function open(): boolean
			return props.open_by:get() == props.id
		end
		return ui.column {
			w_full = true,
			ListRow {
				class = "git-queue-row",
				label = props.name,
				h = ROW,
				on_click = function()
					props.open_by:set(if props.open_by:peek() == props.id then nil else props.id)
				end,
				ui.row {
					w_full = true,
					h = ROW,
					px = "$space.3",
					gap = "$space.2",
					items = "center",
					props.glyph,
					FadeText { literal = true, props.name, shrink = 0, max_w = "60%", text_size = "$font.size.md", weight = "$font.weight.medium", color = "$text.primary" },
					FadeText {
						literal = true,
						props.words or "",
						grow = 1,
						shrink = 1,
						min_w = 0,
						font = if props.mono then "$font.mono" else nil,
						text_size = "$font.size.sm",
						color = "$text.secondary",
					},
					props.right,
				},
			},
			ui.show(open, ui.column { w_full = true, props.body() }),
		}
	end)

	local function log_box(command: string?, text: string?): Node
		local said = if text and text ~= "" then text else zeron.s("queue.check.no_log")
		return ui.column {
			w_full = true,
			pl = ui.raw(38, "under the row's name"),
			pr = "$space.3",
			pt = "$space.2",
			pb = "$space.3",
			border_sides = { 1, 0, 0, 0 },
			border_color = "$zeron.settings.rule",
			ui.text {
				literal = true,
				(if command then "$ " .. command .. "\n" else "") .. said,
				font = "$font.mono",
				text_size = "$font.size.xs",
				color = "$text.secondary",
				selectable = true,
				w_full = true,
			},
		}
	end

	local function bot_line(text: string, chat: string?): Node
		return ui.row {
			w_full = true,
			gap = "$space.2",
			items = "start",
			ui.div { color = "$text.secondary", pt = ui.raw(4, "the icon on the text's first line"), shrink = 0, Icon { name = "bot", size = 17 } },
			ui.column { grow = 1, shrink = 1, min_w = 0, pt = ui.raw(3, "the first line on the button's middle"), ui.text { literal = true, wrap = true, text, w_full = true, text_size = "$font.size.md", color = "$text.primary" } },
			if chat
				then Button { zeron.s("queue.open_chat"), tone = "ghost", size = "xs", on_click = function()
					zeron.open({ session = chat })
				end }
				else nil,
		}
	end

	-- Why a device does not run the check now.
	local function held_words(held: any): string
		return zeron.s("queue.check.held." .. held["is"], { why = held.detail or "" })
	end

	local function waiting_words(list: { any }): string
		if #list == 1 then
			local one = list[1]
			return zeron.s(if one["is"] == "failed" then "queue.check.not_run_on" else "queue.check.waiting", { device = one.name, why = held_words(one) })
		end
		local out: { string } = {}
		for _, held in list do
			table.insert(out, zeron.s("queue.check.held_on", { device = held.name, why = held_words(held) }))
		end
		return zeron.s("queue.check.waiting_any", { devices = table.concat(out, "; ") })
	end

	local function check_words(c: any, target: string): string
		local is = c["is"]
		if is == "waiting" then
			return waiting_words(c.waiting or {})
		elseif is == "running" then
			return zeron.s(if c.onTarget then "queue.check.on_target" else "queue.check.running", { target = target })
		elseif is == "queued" then
			return zeron.s("queue.check.queued")
		elseif is == "passed" then
			return if c.flaky then zeron.s("queue.check.flaky") elseif c.reused then zeron.s("queue.check.reused") else ""
		elseif is == "failed" then
			local why = if c.error then c.error elseif type(c.exitCode) == "number" then zeron.s("queue.check.exit", { code = c.exitCode }) else ""
			local where = if c.passesOnTarget == true then zeron.s("queue.check.passes_on", { target = target })
				elseif c.passesOnTarget == false then zeron.s("queue.check.fails_on", { target = target })
				else ""
			return zeron.s("queue.check.failed", { why = why }) .. (if where ~= "" then " " .. where else "")
		elseif is == "waived" then
			return zeron.s("queue.check.waived")
		elseif is == "skipped" then
			return zeron.s("queue.check.skipped")
		end
		return zeron.s("queue.check.not_run")
	end

	local function with_device(words: string, device: string?): string
		if not device then
			return words
		end
		local on = zeron.s("queue.check.on", { device = device })
		return if words == "" then on else on .. " · " .. words
	end

	local function check_glyph(is: string): string
		return if is == "passed" or is == "waived" then "ok"
			elseif is == "running" then "run"
			elseif is == "failed" then "bad"
			else "wait"
	end

	local Elapsed = ui.component(function(props: { since: number }): Node
		local tick = ui.use_state(0)
		ui.every(1000, function()
			tick:set(tick:peek() + 1)
		end)
		return ui.text {
			literal = true,
			function(): string
				local _ = tick:get()
				return clock(props.since)
			end,
			tabular = true,
			text_size = "$font.size.sm",
			color = "$text.tertiary",
			shrink = 0,
		}
	end)

	local function checks_box(list: { any }, target: string, open_by: State<string?>, prefix: string): Node
		local passed, counted = 0, 0
		for _, c in list do
			if c["is"] ~= "skipped" then
				counted += 1
				if c["is"] == "passed" or c["is"] == "waived" then
					passed += 1
				end
			end
		end
		local rows: { Node } = {}
		for i, c in list do
			if i > 1 then
				table.insert(rows, rule())
			end
			table.insert(rows, Fold {
				id = prefix .. c.name,
				glyph = glyph(check_glyph(c["is"])),
				name = c.name,
				words = with_device(check_words(c, target), c.device),
				right = if c["is"] == "running" and type(c.startedAt) == "number"
					then Elapsed { since = c.startedAt }
					else ui.text { literal = true, took(c.durationMs), tabular = true, shrink = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
				open_by = open_by,
				body = function(): Node
					if c["is"] == "queued" or c["is"] == "skipped" or c["is"] == "notRun" then
						return log_box(c.command, zeron.s("queue.check.nothing_yet"))
					end
					return log_box(c.command, c.log)
				end,
			})
		end
		return ui.column {
			w_full = true,
			label(zeron.s("queue.checks"), zeron.s("queue.of", { n = passed, of = counted })),
			box { table.unpack(rows) },
		}
	end

	-- What a branch row says of itself.
	local function branch_words(q: any, e: any, landed: any): string
		local is = e.state["is"]
		if landed and not landed.undone then
			return zeron.s("queue.branch.merged")
		elseif is == "returned" then
			return zeron.s(if e.state.byPerson then "queue.branch.back_by_you" else "queue.branch.back", { why = e.state.reason })
		elseif is == "merged" then
			return zeron.s("queue.branch.merged")
		elseif e.undone and not e.approvedAt then
			return zeron.s("queue.branch.undone")
		elseif e.visible and not e.approvedAt then
			return zeron.s("queue.branch.to_see")
		elseif e.visible then
			return zeron.s("queue.branch.approved")
		end
		local taken = false
		for _, id in if q.batch then q.batch.entries else {} do
			taken = taken or id == e.id
		end
		return zeron.s(if taken then "queue.branch.in_batch" else "queue.branch.next")
	end

	local function branches_box(q: any, list: { any }, landed: any, open_by: State<string?>, on: any): Node
		local rows: { Node } = {}
		for i, e in list do
			if i > 1 then
				table.insert(rows, rule())
			end
			local is = e.state["is"]
			local g = if is == "returned" then "back" elseif (landed and not landed.undone) or is == "merged" then "mrg" else "wait"
			table.insert(rows, Fold {
				id = "b:" .. e.id,
				glyph = glyph(g),
				name = title_of(e),
				words = branch_words(q, e, landed),
				right = if type(e.added) == "number" then Badge.DiffStat { added = e.added, removed = e.removed or 0 } else nil,
				open_by = open_by,
				body = function(): Node
					return ui.column {
						w_full = true,
						pl = ui.raw(38, "under the row's name"),
						pr = "$space.3",
						pt = "$space.2",
						pb = "$space.3",
						gap = "$space.2",
						border_sides = { 1, 0, 0, 0 },
						border_color = "$zeron.settings.rule",
						if is == "returned"
							then ui.text { literal = true, e.state.reason, w_full = true, selectable = true, text_size = "$font.size.md", color = "$text.secondary" }
							else nil,
						ui.text { literal = true, zeron.s("queue.branch.asked", { asked = e.asked }), w_full = true, text_size = "$font.size.sm", color = "$text.secondary" },
						ui.row {
							gap = "$space.2",
							items = "center",
							ui.row {
								gap = "$zeron.space.tight",
								items = "center",
								px = "$space.1",
								rounded = "$radius.sm",
								bg = "$hover",
								color = "$text.secondary",
								Icon { name = "git-branch", size = 12 },
								ui.text { literal = true, e.branch, text_size = "$font.size.xs", color = "$text.secondary" },
							},
							ui.text { literal = true, string.sub(e.commit, 1, 9), font = "$font.mono", text_size = "$font.size.xs", color = "$text.tertiary" },
						},
						ui.row {
							gap = "$space.2",
							Button { zeron.s("queue.open_chat"), tone = "secondary", size = "sm", on_click = function()
								zeron.open({ session = e.chat })
							end },
							Button { zeron.s("queue.see_changes"), tone = "secondary", size = "sm", on_click = function()
								on.compare(e.branch, e.commit)
							end },
						},
					}
				end,
			})
		end
		return ui.column { w_full = true, label(zeron.s("queue.branches")), box { table.unpack(rows) } }
	end

	local function pri(text: string, icon: string?, on_click: () -> (), id: string?): Node
		return Button { id = id, tone = "primary", size = "sm", gap = "$space.1", on_click = on_click, if icon then Icon { name = icon, size = 13 } else nil, text }
	end

	local function sec(text: string, on_click: () -> (), id: string?): Node
		return Button { id = id, tone = "secondary", size = "sm", on_click = on_click, text }
	end

	local function act(...: Node?): Node
		return ui.row { gap = "$space.2", items = "center", wrap = true, ... }
	end

	local function heading(title: string, lead: string?, bar: number?): Node
		return ui.column {
			w_full = true,
			gap = ui.raw(3, "the mockup's"),
			ui.text { literal = true, title, text_size = "$font.size.lg", weight = "$font.weight.semibold", color = "$text.primary", w_full = true },
			if lead and lead ~= "" then ui.text { literal = true, lead, text_size = "$font.size.md", color = "$text.secondary", w_full = true } else nil,
			if bar
				then ui.div {
					w_full = true,
					h = 3,
					mt = "$space.3",
					rounded = "$radius.full",
					bg = "$hover",
					overflow = "hidden",
					ui.div { h_full = true, w = `{math.floor(math.clamp(bar, 0.04, 1) * 100)}%`, rounded = "$radius.full", bg = "$zeron.tone.info.ink" },
				}
				else nil,
		}
	end

	-- Where each check runs is said only when one of them may leave this device.
	local function check_list_box(checks: { any }, devices: any): Node
		local rows: { Node } = {}
		local elsewhere = false
		for _, c in checks do
			elsewhere = elsewhere or (c.devices ~= nil and #c.devices > 0)
		end
		for i, c in checks do
			if i > 1 then
				table.insert(rows, rule())
			end
			local when = if c.paths and #c.paths > 0 then zeron.s("queue.setup.when", { paths = table.concat(c.paths, ", ") }) else zeron.s("queue.setup.every")
			if elsewhere then
				local on: { string } = {}
				for _, id in c.devices or {} do
					local d = devices[id] or { name = id }
					table.insert(on, if d.shell then `{d.name} ({d.shell})` else d.name)
				end
				when = (if #on > 0 then zeron.s("queue.setup.on", { devices = table.concat(on, ", ") }) else zeron.s("queue.setup.on_this")) .. " · " .. when
			end
			table.insert(rows, ui.row {
				w_full = true,
				h = ROW,
				px = "$space.3",
				gap = "$space.2",
				items = "center",
				ui.text { literal = true, c.name, shrink = 0, text_size = "$font.size.md", weight = "$font.weight.medium", color = "$text.primary" },
				FadeText { literal = true, c.command, grow = 1, min_w = 0, font = "$font.mono", text_size = "$font.size.sm", color = "$text.secondary" },
				FadeText { literal = true, when, shrink = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
			})
		end
		return box { table.unpack(rows) }
	end

	-- The batch the queue is on, or the branches waiting for the next one, or how it is tested.
	M.View = ui.component(function(props: { q: State<any>, space: string, sel: string, back: () -> (), on: any }): Node
		local q = props.q
		local open_by = ui.use_state(nil :: string?)
		local sending = ui.use_state(nil :: any)
		local sending_open = ui.use_state(false)
		local note = ui.use_state("")
		local undo_open = ui.use_state(false)

		local function body(key: string): Node
			local now = q:peek()
			if type(now) ~= "table" then
				return ui.div {}
			end
			local target = now.target or "main"
			local manager = now.manager
			local parts: { Node } = {}
			local function add(n: Node?)
				if n then
					table.insert(parts, n)
				end
			end
			local p = M.phase(now)
			local sel = props.sel
			if sel == "checks" or (sel == "now" and p and p.kind == "setup") then
				local asked = ask_of(now, "checks")
				if now.checks ~= nil and not asked then
					add(heading(zeron.s("queue.title.checks"), zeron.s("queue.lead.checks")))
					add(if #now.checks > 0 then check_list_box(now.checks, now.devices or {}) else ui.text { literal = true, zeron.s("queue.setup.none"), text_size = "$font.size.md", color = "$text.secondary" })
					add(act(sec(zeron.s("queue.change"), function()
						if manager then
							zeron.open({ session = manager })
						end
					end)))
				else
					add(heading(zeron.s("queue.title.setup"), zeron.s(if asked then "queue.lead.setup" else "queue.lead.setup_wait")))
					if asked then
						add(bot_line(zeron.s("queue.setup.proposed"), asked.chat))
						add(check_list_box(asked.kind.checks or {}, now.devices or {}))
						add(act(
							pri(zeron.s("queue.approve_checks"), nil, function()
								answer(props.space, q, { action = "allow_checks", requestId = asked.requestId })
							end, "git-queue-allow"),
							sec(zeron.s("queue.change"), function()
								zeron.open({ session = asked.chat })
							end)
						))
					elseif manager then
						add(act(sec(zeron.s("queue.open_chat"), function()
							zeron.open({ session = manager })
						end)))
					end
				end
				return ui.column { w_full = true, gap = "$space.4", table.unpack(parts) }
			end
			if sel == "next" then
				local list = next_up(now)
				add(heading(zeron.s("queue.title.next"), zeron.s("queue.lead.next", { n = #list })))
				if #list > 0 then
					add(branches_box(now, list, nil, open_by, props.on))
				end
				return ui.column { w_full = true, gap = "$space.4", table.unpack(parts) }
			end
			if not p then
				add(heading(zeron.s("queue.title.empty"), zeron.s("queue.lead.empty")))
				return ui.column { w_full = true, gap = "$space.4", table.unpack(parts) }
			end
			local list = in_batch(now)
			local back = returned(now)
			if p.kind == "done" or p.kind == "undone" then
				local last = p.landed
				list = {}
				for _, id in last.entries do
					local e = entry(now, id)
					if e then
						table.insert(list, e)
					end
				end
				back = returned(now, last.at + 1)
				add(heading(p.title, zeron.s(if p.kind == "undone" then "queue.lead.undone" else "queue.lead.done", { target = last.target, n = #last.entries })))
				if p.kind == "done" then
					add(act(
						sec(zeron.s("queue.see_commit"), function()
							props.on.reveal(last.commit)
						end),
						Button { id = "git-queue-undo", tone = "secondary", size = "sm", gap = "$space.1", on_click = function()
							undo_open:set(true)
						end, Icon { name = "lucide-undo-2", size = 13 }, zeron.s("queue.undo") }
					))
				end
				for _, fix in last.fixes or {} do
					add(bot_line(zeron.s("queue.fix", { fix = fix }), manager))
				end
			else
				local bar: number? = nil
				if now.running and now.running.of > 0 then
					bar = now.running.done / now.running.of
				end
				local lead = if p.kind == "test" and #back > 0 then zeron.s("queue.lead.carry", { names = names(list) })
					elseif p.kind == "test" then zeron.s("queue.lead.testing", { names = names(list) })
					elseif p.kind == "ready" then zeron.s("queue.lead.ready", { target = target })
					elseif p.kind == "red" then zeron.s("queue.lead.red")
					elseif p.kind == "ask" then ""
					elseif #failing(now) == 0 and all_ran(now) and wants_yes(now) then zeron.s("queue.lead.batch_yes")
					elseif #failing(now) == 0 and all_ran(now) then zeron.s("queue.lead.batch_passed")
					else zeron.s("queue.lead.batch")
				local a, shown = merge_ask(now)
				if p.kind == "ask" and a then
					local all_passed = #failing(now) == 0
					local seen = true
					for _, e in shown do
						seen = seen and e.visible == true
					end
					lead = if not seen then zeron.s(if all_passed then "queue.lead.ask_yes" else "queue.lead.ask_yes_red", { n = #shown })
						else zeron.s(if all_passed then "queue.lead.ask" else "queue.lead.ask_red", { n = #shown })
				end
				add(heading(p.title, lead, bar))
				if a then
					for _, e in shown do
						add(box {
							p = "$space.3",
							gap = ui.raw(3, "the mockup's"),
							ui.text { literal = true, title_of(e), text_size = "$font.size.md", weight = "$font.weight.semibold", color = "$text.primary" },
							ui.text { literal = true, zeron.s("queue.you_asked", { asked = e.asked }), w_full = true, text_size = "$font.size.md", color = "$text.secondary" },
							if e.note then ui.text { literal = true, e.note, w_full = true, text_size = "$font.size.sm", color = "$text.tertiary" } else nil,
							if #pictures_of(e) > 0 then pictures_row(e, pictures_of(e)) else nil,
							ui.row {
								w_full = true,
								pt = "$space.2",
								gap = "$space.2",
								items = "center",
								ui.text { literal = true, if #pictures_of(e) > 0 then "" else zeron.s("queue.pictures"), grow = 1, min_w = 0, text_size = "$font.size.sm", color = "$text.tertiary" },
								Button { zeron.s("queue.see_changes"), tone = "ghost", size = "xs", on_click = function()
									props.on.compare(e.branch, e.commit)
								end },
							},
						})
					end
					add(act(
						pri(zeron.s("queue.approve"), "git-merge", function()
							answer(props.space, q, { action = "approve", requestId = a.requestId })
						end, "git-queue-approve"),
						sec(zeron.s("queue.send_back_button"), function()
							note:set("")
							sending:set(shown[1])
							sending_open:set(true)
						end, "git-queue-send-back")
					))
				end
				local w = waive_ask(now)
				if w then
					add(bot_line(zeron.s("queue.waive", { name = w.kind.name, target = target }), w.chat))
					add(act(
						pri(zeron.s("queue.let_through"), nil, function()
							answer(props.space, q, { action = "waive", requestId = w.requestId })
						end, "git-queue-waive")
					))
				end
				for _, e in back do
					if not e.state.byPerson then
						add(bot_line(zeron.s("queue.sent_back", { name = title_of(e), why = e.state.reason }), manager))
					end
				end
				for _, fix in if now.batch then now.batch.fixes or {} else {} do
					add(bot_line(zeron.s("queue.fix", { fix = fix }), manager))
				end
				if now.batch and now.batch.merging then
					add(bot_line(zeron.s("queue.conflict"), manager))
				end
			end
			local rows = table.clone(list)
			for _, e in back do
				table.insert(rows, e)
			end
			if #rows > 0 then
				add(branches_box(now, rows, if p.kind == "done" then p.landed else nil, open_by, props.on))
			end
			local checks = if p.kind == "done" or p.kind == "undone" then p.landed.checks else (if now.batch then now.batch.checks else nil)
			if checks and #checks > 0 then
				add(checks_box(checks, target, open_by, "c:"))
			end
			return ui.column { w_full = true, gap = "$space.4", table.unpack(parts) }
		end

		return ui.column {
			id = "git-queue-view",
			w_full = true,
			h_full = true,
			ui.row {
				w_full = true,
				h = HEAD,
				shrink = 0,
				pl = "$zeron.space.tight",
				pr = "$space.2",
				gap = "$space.2",
				items = "center",
				border_sides = { 0, 0, 1, 0 },
				border_color = "$zeron.settings.rule",
				Button { id = "git-page-back", tone = "ghost", size = "xs", gap = "$space.1", on_click = props.back, Icon { name = "alt-arrow-left", size = 12 }, zeron.t("page.graph") },
				ui.div { grow = 1 },
				IconButton { id = "git-queue-checks", icon = "settings", label = zeron.s("queue.checks"), size = "sm", tone = "quiet", on_click = function()
					props.on.select(if props.sel == "checks" then "now" else "checks")
				end },
			},
			ui.scroll {
				w_full = true,
				grow = 1,
				min_h = 0,
				ui.presence(function(): string
					local now = q:get()
					local _ = zeron.sessions()
					return ui.json.encode({ props.sel, now })
				end, function(key: string): Node
					return ui.div { w_full = true, px = ui.raw(18, "the mockup's"), pt = "$space.4", pb = ui.raw(22, "the mockup's"), body(key) }
				end, { w_full = true }),
			},
			Dialog {
				open = sending_open,
				title = function(): string
					local e = sending:get()
					return if e then zeron.s("queue.send_back.title", { name = title_of(e) }) else ""
				end,
				body = function(): string
					local e = sending:get()
					local now = q:get()
					local rest: { any } = {}
					if e and type(now) == "table" then
						for _, other in in_batch(now) do
							if other.id ~= e.id then
								table.insert(rest, other)
							end
						end
					end
					return zeron.s(if #rest > 0 then "queue.send_back.body" else "queue.send_back.body_alone", { names = names(rest), n = #rest })
				end,
				confirm = {
					label = zeron.s("queue.send_back.confirm"),
					disabled = function(): boolean
						return (string.gsub(note:get(), "%s", "")) == ""
					end,
					on_click = function()
						local e = sending:peek()
						sending_open:set(false)
						if e then
							answer(props.space, q, { action = "send_back", entryId = e.id, reason = note:peek() }, function()
								zeron.toast(zeron.s("queue.send_back.done", { name = title_of(e) }))
							end)
						end
					end,
				},
				TextArea { value = note, placeholder = zeron.t("queue.send_back.placeholder"), name = zeron.s("queue.send_back.placeholder"), rows = 3, max_rows = 8, w_full = true, autofocus = true },
			},
			Dialog {
				open = undo_open,
				tone = "danger",
				title = zeron.t("queue.undo_title"),
				body = function(): string
					local now = q:get()
					local last = type(now) == "table" and last_landed(now)
					return if last then zeron.s("queue.undo_body", { target = last.target, sha = string.sub(last.base, 1, 9) }) else ""
				end,
				confirm = {
					label = zeron.s("queue.undo"),
					on_click = function()
						undo_open:set(false)
						local now = q:peek()
						local last = type(now) == "table" and last_landed(now)
						if last then
							answer(props.space, q, { action = "undo", commit = last.commit }, function()
								zeron.toast(zeron.s("queue.undone", { target = last.target }))
							end)
						end
					end,
				},
			},
			Lightbox.Host(),
		}
	end)

	-- The queue's card above Changes: the batch now, and what waits for the next one.
	M.Section = ui.component(function(props: { q: State<any>, sel: () -> string?, select: (sel: string) -> () }): Node
		local q = props.q
		local function row(id: string, g: string, title: string, sub: string): Node
			return ListRow {
				class = "git-queue-batch",
				id = "git-queue-" .. id,
				label = title,
				selected = function(): boolean
					return props.sel() == id
				end,
				on_click = function()
					props.select(id)
				end,
				ui.column {
					w_full = true,
					px = "$space.3",
					py = "$space.2",
					gap = ui.raw(2, "the mockup's"),
					ui.row {
						w_full = true,
						gap = "$space.2",
						items = "center",
						glyph(g),
						FadeText { literal = true, title, grow = 1, min_w = 0, text_size = "$font.size.md", weight = "$font.weight.semibold", color = "$text.primary" },
					},
					if sub ~= "" then FadeText { literal = true, sub, w_full = true, pl = ui.raw(22, "under the row's name"), text_size = "$font.size.sm", color = "$text.secondary" } else nil,
				},
			}
		end
		return ui.column {
			id = "git-page-queue",
			w_full = true,
			ui.row {
				w_full = true,
				h = HEAD,
				shrink = 0,
				pl = "$space.3",
				pr = "$space.2",
				gap = "$space.1",
				items = "center",
				ui.text { literal = true, zeron.t("queue.name"), shrink = 0, text_size = "$font.size.sm", weight = "$font.weight.semibold", color = "$text.secondary" },
				ui.text {
					literal = true,
					function(): string
						local now = q:get()
						return if type(now) == "table" then tostring(waiting(now)) else ""
					end,
					tabular = true,
					text_size = "$font.size.sm",
					color = "$text.tertiary",
				},
			},
			ui.presence(function(): string
				local now = q:get()
				local _ = zeron.sessions()
				if type(now) ~= "table" then
					return ""
				end
				local p = M.phase(now)
				local up = next_up(now)
				return ui.json.encode({ p and p.glyph, p and p.row, p and p.names, names(up), now.checks == nil })
			end, function(key: string): Node
				local now = q:peek()
				if key == "" or type(now) ~= "table" then
					return ui.div {}
				end
				local p = M.phase(now)
				local up = next_up(now)
				local rows: { Node } = {}
				if p then
					table.insert(rows, row("now", p.glyph, p.row, p.names))
				end
				if #up > 0 and not (p and p.kind == "setup") then
					table.insert(rows, row("next", "wait", zeron.s("queue.row.next"), names(up)))
				end
				if #rows == 0 then
					return ui.row { w_full = true, px = "$space.3", pb = "$space.3", ui.text { literal = true, zeron.s("queue.none"), text_size = "$font.size.sm", color = "$text.tertiary" } }
				end
				return ui.column { w_full = true, table.unpack(rows) }
			end, { w_full = true }),
		}
	end)

	return M
end
