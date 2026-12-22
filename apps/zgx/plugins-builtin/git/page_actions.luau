--!strict

local Dialog = require("@ds/dialog").Dialog
local TextField = require("@ds/text_field")

type Ask = { title: string, body: string, confirm: string, danger: boolean?, run: () -> () }

local LISTED = 4

local function short(sha: string): string
	return string.sub(sha, 1, 7)
end

-- What the Git page does to a branch or a commit: its menus, and the questions the risky ones ask first.
return function(zeron: any)
	return function(m: any, on: { project: string, chats: () -> { [string]: any }, pulls: () -> any, open_pull: (pr: any) -> (), create_pull: (name: string) -> (), compare: (name: string, sha: string) -> (), only: (name: string) -> () }): any
		local A: any = {}
		local ask = ui.use_state({ title = "", body = "", confirm = "" })
		local asked: Ask? = nil
		local plain, danger = ui.use_state(false), ui.use_state(false)
		local naming = ui.use_state({ kind = "branch", sha = "" })
		local name_open = { branch = ui.use_state(false), tag = ui.use_state(false) }
		local typed = ui.use_state("")
		local conflict = ui.use_state(nil :: { kind: string, what: string, files: { string } }?)
		local conflicted = ui.use_state(false)

		local function branch(): string?
			local s = m.status:peek()
			return s and s.branch
		end
		local function here(): string
			local s = m.status:peek()
			return if s then s.branch or (s.oid and short(s.oid)) or "HEAD" else "HEAD"
		end
		local function say(q: Ask, body: string)
			ask:set({ title = q.title, body = body, confirm = q.confirm })
		end
		local function question(q: Ask)
			asked = q
			say(q, q.body);
			(if q.danger then danger else plain):set(true)
		end
		-- (Asked at once, and told what it touches when git has counted.)
		local function counted(q: Ask, args: { [string]: any }, words: (r: any) -> string)
			question(q)
			m.call("reach", args, 30):after(function(r: any)
				if asked == q then
					say(q, words(r))
				end
			end, function(why: any)
				print(`git: reach: {why}`)
			end)
		end
		local function joined(kind: string, what: string, said: string, already: string?): (value: any) -> ()
			return function(value: any)
				if type(value) == "table" and type(value.conflicts) == "table" then
					conflict:set({ kind = kind, what = what, files = value.conflicts })
					conflicted:set(true)
				elseif type(value) == "table" and value.already and already then
					zeron.toast(already)
				elseif type(value) == "table" and value.stashed then
					zeron.toast(zeron.s("page.rebase.stashed", { branch = here() }))
				else
					zeron.toast(said)
				end
			end
		end
		local function pushed(r: any): string
			return if (r.pushed or 0) > 0 then " " .. zeron.s("page.already_pushed", { n = r.pushed }) else ""
		end

		function A.merge(from: string, label: string)
			local into = here()
			question({
				title = zeron.s("page.merge.title", { from = label, branch = into }),
				body = zeron.s("page.merge.body", { branch = into }),
				confirm = zeron.s("page.merge.confirm"),
				run = function()
					m.act("merge", "merge", { from = from }, joined("merge", label, zeron.s("page.merge.done", { from = label, branch = into }), zeron.s("page.merge.already", { from = label, branch = into })))
				end,
			})
		end
		function A.rebase(sha: string)
			local name = here()
			local function body(r: any): string
				return zeron.s("page.rebase.body", { n = r.commits or 0, branch = name }) .. pushed(r)
			end
			counted({
				title = zeron.s("page.rebase.title", { branch = name, sha = short(sha) }),
				body = "",
				confirm = zeron.s("page.rebase.confirm"),
				run = function()
					m.act("rebase", "rebase", { onto = sha }, joined("rebase", short(sha), zeron.s("page.rebase.done", { branch = name, sha = short(sha) })))
				end,
			}, { sha = sha }, body)
		end
		function A.reset(sha: string)
			local name = here()
			counted({
				title = zeron.s("page.reset.title", { branch = name, sha = short(sha) }),
				body = "",
				confirm = zeron.s("page.reset.confirm"),
				danger = true,
				run = function()
					m.act("reset", "reset", { to = sha }, function()
						zeron.toast(zeron.s("page.reset.done", { branch = name, sha = short(sha) }))
					end)
				end,
			}, { sha = sha }, function(r: any): string
				return zeron.s("page.reset.body", { n = r.commits or 0, branch = name }) .. pushed(r)
			end)
		end
		function A.pick(sha: string)
			m.act("cherry_pick", "cherry_pick", { sha = sha }, joined("cherry_pick", short(sha), zeron.s("page.pick.done", { sha = short(sha), branch = here() })))
		end
		function A.revert(sha: string)
			m.act("revert", "revert", { sha = sha }, joined("revert", short(sha), zeron.s("page.revert.done", { sha = short(sha) })))
		end
		function A.detach(sha: string)
			m.act("switch", "switch", { detach = sha }, function()
				zeron.toast(zeron.s("page.checkout_done", { sha = short(sha) }))
			end)
		end
		function A.switch(name: string)
			m.act("switch", "switch", { branch = name }, function()
				m.branches:set(nil)
				zeron.toast(zeron.s("branches.checked_out", { name = name }))
			end)
		end
		function A.delete(name: string)
			local chat = on.chats()[name]
			local lead = if chat then zeron.s("page.delete.chat", { title = chat.title or "" }) .. " " else ""
			counted({
				title = zeron.s("page.delete.title", { name = name }),
				body = lead,
				confirm = zeron.s("page.delete.confirm"),
				danger = true,
				run = function()
					m.act("delete_branch", "delete_branch", { branch = name }, function()
						m.branches:set(nil)
						zeron.toast(zeron.s("page.delete.done", { name = name }))
					end)
				end,
			}, { branch = name }, function(r: any): string
				return lead .. (if (r.alone or 0) > 0 then zeron.s("page.delete.alone", { n = r.alone }) else zeron.s("page.delete.held"))
			end)
		end
		function A.name(kind: "branch" | "tag", sha: string)
			typed:set("")
			naming:set({ kind = kind, sha = sha })
			name_open[kind]:set(true)
		end
		local function name_it()
			local now = naming:peek()
			local wanted = string.match(typed:peek(), "^%s*(.-)%s*$") or ""
			if wanted == "" then
				return
			end
			name_open[now.kind]:set(false)
			if now.kind == "tag" then
				m.act("tag", "tag", { name = wanted, sha = now.sha }, function()
					zeron.toast(zeron.s("page.tag.done", { name = wanted }))
				end)
			else
				m.act("switch", "switch", { branch = wanted, create = true, start = now.sha }, function()
					m.branches:set(nil)
					zeron.toast(zeron.s("branches.created", { name = wanted }))
				end)
			end
		end

		-- `tip` is a branch of its own there, `mine` whether the branch checked out has the commit.
		function A.commit_menu(c: any, tip: string?, mine: boolean?): { any }
			local s = m.status:peek()
			local name = branch()
			local checked_out = s ~= nil and s.oid == c.sha
			local entries: { any } = {
				{ label = zeron.s("history.menu.copy_sha"), icon = "copy", on_select = function()
					ui.clipboard.write(c.sha)
				end },
				{ label = zeron.s("history.menu.copy_subject"), icon = "copy", on_select = function()
					ui.clipboard.write(c.subject)
				end },
				{ separator = true },
				{ label = zeron.s("page.menu.branch_here"), icon = "git-branch", on_select = function()
					A.name("branch", c.sha)
				end },
				{ label = zeron.s("page.menu.tag"), icon = "tag", on_select = function()
					A.name("tag", c.sha)
				end },
			}
			if not checked_out then
				table.insert(entries, { label = zeron.s("page.menu.checkout"), icon = "check", on_select = function()
					A.detach(c.sha)
				end })
			end
			if mine ~= true then
				table.insert(entries, { label = zeron.s("page.menu.pick", { branch = here() }), icon = "copy", on_select = function()
					A.pick(c.sha)
				end })
			end
			if mine ~= false then
				table.insert(entries, { label = zeron.s("page.menu.revert"), icon = "lucide-undo-2", on_select = function()
					A.revert(c.sha)
				end })
			end
			if name and not checked_out then
				table.insert(entries, { separator = true })
				if mine ~= true then
					table.insert(entries, { label = zeron.s("page.menu.merge", { branch = name }), icon = "git-merge", on_select = function()
						A.merge(tip or c.sha, tip or short(c.sha))
					end })
					table.insert(entries, { label = zeron.s("page.menu.rebase", { branch = name }), icon = "arrow-up", on_select = function()
						A.rebase(c.sha)
					end })
				end
				table.insert(entries, { label = zeron.s("page.menu.reset", { branch = name }), icon = "arrow-down", danger = true, on_select = function()
					A.reset(c.sha)
				end })
			end
			return entries
		end

		function A.branch_menu(name: string, sha: string, remote: boolean): { any }
			local s = m.status:peek()
			local current = branch()
			local own = if remote then string.match(name, "^[^/]+/(.+)$") or name else name
			local entries: { any } = {}
			local chat = if remote then nil else on.chats()[name]
			if chat then
				table.insert(entries, { label = zeron.s("page.menu.open_chat", { title = chat.title or "" }), icon = "chat-round-line", on_select = function()
					zeron.open({ session = chat.id })
				end })
				table.insert(entries, { separator = true })
			end
			if own ~= current then
				table.insert(entries, { label = zeron.s("page.menu.switch", { name = own }), icon = "git-branch", on_select = function()
					A.switch(own)
				end })
			end
			if s and s.oid and s.oid ~= sha then
				table.insert(entries, { label = zeron.s("page.menu.compare", { branch = here() }), icon = "file-diff", on_select = function()
					on.compare(name, sha)
				end })
			end
			if not remote then
				table.insert(entries, { label = zeron.s("page.menu.only"), icon = "search", on_select = function()
					on.only(name)
				end })
			end
			local pulls = on.pulls()
			local pr = pulls and pulls.branches[own]
			if pr then
				table.insert(entries, { label = pr.words, icon = "pull-request", on_select = function()
					on.open_pull(pr)
				end })
			elseif pulls and pulls.create and own ~= pulls.base then
				table.insert(entries, { label = pulls.create, icon = "pull-request", on_select = function()
					on.create_pull(own)
				end })
			end
			if current and name ~= current then
				table.insert(entries, { separator = true })
				table.insert(entries, { label = zeron.s("page.menu.merge", { branch = current }), icon = "git-merge", on_select = function()
					A.merge(name, name)
				end })
				if not remote then
					table.insert(entries, { label = zeron.s("page.menu.delete"), icon = "trash-bin-minimalistic", danger = true, on_select = function()
						A.delete(name)
					end })
				end
			end
			return entries
		end

		local function asks(open: State<boolean>, tone: any): Node
			local function of(field: string): () -> string
				return function(): string
					return (ask:get() :: any)[field]
				end
			end
			return Dialog {
				open = open,
				tone = tone,
				title = of("title"),
				body = of("body"),
				confirm = {
					label = of("confirm"),
					on_click = function()
						open:set(false)
						if asked then
							asked.run()
						end
					end,
				},
			}
		end
		local function names(kind: "branch" | "tag"): Node
			return Dialog {
				open = name_open[kind],
				title = zeron.t(if kind == "tag" then "page.tag.title" else "branches.new_title"),
				body = function(): string
					return zeron.s(if kind == "tag" then "page.tag.body" else "page.new_branch.body", { sha = short(naming:get().sha) })
				end,
				confirm = { label = zeron.s(if kind == "tag" then "page.tag.confirm" else "branches.create"), on_click = name_it },
				TextField {
					value = typed,
					name = zeron.s(if kind == "tag" then "page.tag.name" else "branches.name"),
					placeholder = zeron.t(if kind == "tag" then "page.tag.placeholder" else "branches.name_placeholder"),
					w_full = true,
					autofocus = true,
					on_commit = name_it,
				},
			}
		end
		local function listed(files: { string }): string
			local out = table.move(files, 1, math.min(#files, LISTED), 1, {})
			if #files > LISTED then
				table.insert(out, zeron.s("page.conflict.more", { n = #files - LISTED }))
			end
			return table.concat(out, "\n")
		end
		A.dialogs = {
			asks(plain, nil),
			asks(danger, "danger"),
			names("branch"),
			names("tag"),
			Dialog {
				open = conflicted,
				title = function(): string
					local c = conflict:get()
					return if c then zeron.s(`page.conflict.{c.kind}`) else ""
				end,
				body = function(): string
					local c = conflict:get()
					return if c then zeron.s("page.conflict.body", { n = #c.files, branch = here() }) .. "\n\n" .. listed(c.files) else ""
				end,
				confirm = {
					label = zeron.s("page.conflict.chat"),
					on_click = function()
						local c = conflict:peek()
						conflicted:set(false)
						if not c then
							return
						end
						local device, cwd = m.where()
						zeron.new_chat({
							prompt = zeron.s(`page.conflict.prompt.{c.kind}`, { what = c.what, branch = here(), files = table.concat(c.files, ", ") }),
							device = device,
							cwd = cwd,
							project = on.project,
						}):after(function(made: any)
							if type(made) == "table" and type(made.chat) == "string" then
								zeron.open({ session = made.chat })
							end
						end, function(why: any)
							zeron.toast(tostring(if type(why) == "table" and why.message then why.message else why))
						end)
					end,
				},
			},
		}
		return A
	end
end
