--!strict

local Dialog = require("@ds/dialog").Dialog

-- Committing and discarding on a checkout, shared by a chat's Changes and the Git page.
return function(zeron: any)
	return function(m: any, writer: () -> string?): any
		local id = m.id
		local D: any = {}
		local writing = ui.state(`git.{id}.writing`, false)
		local written = ui.state(`git.{id}.written`, false)
		local discard_open = ui.use_state(false)
		local discard_paths = ui.use_state({} :: { string })

		function D.staged(): number
			local n = 0
			for _, f in m.files:get() do
				if f.stage == "all" or f.stage == "some" then
					n += 1
				end
			end
			return n
		end
		function D.conflicts(): boolean
			local s = m.status:get()
			return s ~= nil and (s.conflicts or 0) > 0
		end
		function D.cannot(): boolean
			return D.conflicts() or D.staged() == 0 or m.message:get() == "" or m.acting:get() ~= nil
		end
		function D.label(): string
			local n = D.staged()
			return if n == 0 then zeron.s("commit.button") else zeron.s("commit.files", { n = n })
		end
		function D.commit(push: boolean, amend: boolean)
			m.act("commit", "commit", { message = m.message:peek(), amend = amend }, function(value: any)
				m.message:set("")
				written:set(false)
				local sha = if type(value) == "table" and type(value.sha) == "string" then string.sub(value.sha, 1, 7) else ""
				local s = m.status:peek()
				local branch = s and s.branch
				zeron.toast(if branch and branch ~= "" then zeron.s("commit.done_on", { sha = sha, branch = branch }) else zeron.s("commit.done", { sha = sha }))
				if push then
					ui.after(0, function()
						m.act("push", "push")
					end)
				end
			end)
		end
		D.more = {
			{
				label = zeron.s("commit.and_push"),
				icon = "arrow-up",
				on_click = function()
					D.commit(true, false)
				end,
			},
			{
				label = zeron.s("commit.amend"),
				icon = "pen",
				on_click = function()
					D.commit(false, true)
				end,
			},
		}

		function D.cannot_write(): boolean
			return writing:get() or D.staged() == 0 or m.acting:get() ~= nil
		end
		function D.write_label(): string
			return zeron.s(if writing:get() then "commit.writing" elseif written:get() then "commit.rewrite" else "commit.write")
		end
		function D.writing(): boolean
			return writing:get()
		end
		function D.write()
			local chat = writer()
			if not chat then
				return
			end
			writing:set(true)
			zeron.commit_message(chat):after(function(v: any)
				writing:set(false)
				if type(v) == "table" and type(v.message) == "string" then
					m.message:set(v.message)
					written:set(true)
				end
			end, function(e: any)
				writing:set(false)
				zeron.toast(zeron.s("commit.write_failed", { why = if type(e) == "table" and e.message then tostring(e.message) else tostring(e) }))
			end)
		end

		function D.ask_discard(paths: { string })
			discard_paths:set(paths)
			discard_open:set(true)
		end
		ui.effect(function()
			if not m.discard_ask:get() then
				return
			end
			ui.after(0, function()
				m.discard_ask:set(nil)
				local paths: { string } = {}
				for _, f in m.files:peek() do
					if f.status ~= "conflict" then
						table.insert(paths, f.path)
					end
				end
				if #paths > 0 then
					D.ask_discard(paths)
				end
			end)
		end)
		-- (One file git doesn't track yet: deleted, not discarded, as gpui says.)
		local function untracked_one(): boolean
			local paths = discard_paths:get()
			local f = if #paths == 1 then m.by_path:get()[paths[1]] else nil
			return f ~= nil and f.status == "added" and (f.stage or "none") == "none"
		end
		D.dialog = Dialog {
			open = discard_open,
			tone = "danger",
			title = function(): string
				local paths = discard_paths:get()
				if #paths == 1 then
					return zeron.s(if untracked_one() then "discard.title_untracked" else "discard.title_one", { name = string.match(paths[1], "([^/]+)$") or paths[1] })
				end
				return zeron.s("discard.title_many", { n = #paths })
			end,
			body = function(): string
				return zeron.s(if untracked_one() then "discard.body_untracked" else "discard.body")
			end,
			confirm = {
				label = function(): string
					return zeron.s(if untracked_one() then "discard.delete" else "discard.confirm")
				end,
				on_click = function()
					local paths = discard_paths:peek()
					discard_open:set(false)
					m.act("discard", "discard", { paths = paths })
				end,
			},
		}
		return D
	end
end
