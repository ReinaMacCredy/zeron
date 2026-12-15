-- Compare in a chat: the card under the person's message (ds/compare_card),
-- its columns the chat's children that answer that compare, in the order
-- they were asked; Open shows one in the right pane, and Keep, Undo and
-- Retry go to the engine.

local ds = require("@ds")
local CompareCard = require("@ds/compare_card")
local Threads = require("@ds/transcript_threads")
local sessions = require("@account/sessions")

local M = {}

export type Context = {
	owner: () -> string?,
	threads: any,
	open: (chat: string, title: string) -> (),
}

local function words(err: any): string
	return if type(err) == "table" and err.message then tostring(err.message) else tostring(err)
end

ds.toast.action("compare.keep_without_merging", function(chat: any)
	sessions.keep_compare(chat, true):after(function() end, function(err: any)
		ds.toast.show { title = words(err), tone = "danger" }
	end)
end)

local function state_of(delegation: string?): CompareCard.State
	if delegation == "completed" then
		return "done"
	elseif delegation == nil or delegation == "running" then
		return "working"
	end
	return "failed"
end

M.Card = ui.component(function(props: { compare: string, ctx: Context }): Node
	local ctx = props.ctx
	local note = ui.use_state(nil :: string?)
	local answers = ui.use_state({} :: { [string]: string })
	local asked: { [string]: boolean } = {}
	local function rows(): { any }
		local out: { any } = {}
		for _, c in ctx.threads.children() do
			if c.compare and c.compare.id == props.compare then
				table.insert(out, c)
			end
		end
		table.sort(out, function(a: any, b: any): boolean
			return (a.compare.order or 0) < (b.compare.order or 0)
		end)
		return out
	end
	local function name_of(c: any): string
		return c.harness_name or Threads.harness_name(c.harness)
	end
	local function columns(): { CompareCard.Column }
		local out: { CompareCard.Column } = {}
		for _, c in rows() do
			local model = if c.model and ctx.threads.model_label then ctx.threads.model_label(c.harness, c.model) or c.model else c.model
			table.insert(out, {
				chat = c.id,
				mark = c.mark or c.agent,
				name = name_of(c),
				model = model,
				state = state_of(c.delegation),
				stopped = c.delegation == "interrupted" or c.delegation == "cancelled",
				took = if c.delegated_at and c.delegated_end then c.delegated_end - c.delegated_at else nil,
				summary = c.compare.summary,
				files = c.compare.files,
				kept = c.compare.kept,
				merged = c.compare.merged,
			})
		end
		return out
	end
	local function open_chat(): string?
		for _, c in rows() do
			if ctx.threads.is_open and ctx.threads.is_open(c.id) then
				return c.id
			end
		end
		return nil
	end
	local function column(chat: string): any
		for _, c in rows() do
			if c.id == chat then
				return c
			end
		end
		return nil
	end
	return CompareCard.Card {
		compare = props.compare,
		columns = columns,
		open_chat = open_chat,
		split = function(): boolean
			return open_chat() ~= nil
		end,
		note = function(): string?
			return note:get()
		end,
		answer = function(chat: string): string?
			local owner = ctx.owner()
			if not asked[chat] and owner then
				asked[chat] = true
				sessions.compare_answer(owner, chat):after(function(text: any)
					if type(text) == "string" then
						answers:set_key({ chat }, text)
					end
				end, function()
					asked[chat] = nil
				end)
			end
			return answers:get()[chat]
		end,
		on_open = function(chat: string)
			local c = column(chat)
			ctx.open(chat, if c then c.title else "")
		end,
		on_keep = function(chat: string)
			local c = column(chat)
			note:set(nil)
			sessions.keep_compare(chat, false):after(function(r: any)
				if r.status == "kept" then
					ds.toast.show { title = ui.t("chat.compare.kept", { name = if c then name_of(c) else "" }):get(), tone = "success" }
				elseif r.status == "dirty" then
					ds.toast.show {
						title = ui.t("chat.compare.dirty"):get(),
						tone = "warning",
						action = { label = ui.t("chat.compare.keep_without_merging"):get(), run = "compare.keep_without_merging", value = chat },
					}
				elseif r.status == "conflict" then
					note:set(ui.t("chat.compare.conflict", { files = table.concat(r.files or {}, ", ") }):get())
				else
					note:set(ui.t("chat.compare.not_merged", { why = r.message or "" }):get())
					ds.toast.show {
						title = ui.t("chat.compare.not_merged", { why = r.message or "" }):get(),
						tone = "warning",
						action = { label = ui.t("chat.compare.keep_without_merging"):get(), run = "compare.keep_without_merging", value = chat },
					}
				end
			end, function(err: any)
				note:set(words(err))
			end)
		end,
		on_undo = function(chat: string)
			note:set(nil)
			sessions.undo_keep(chat):after(function(r: any)
				if r.merge_stays then
					ds.toast.show { title = ui.t("chat.compare.merge_stays"):get(), tone = "warning" }
				end
			end, function(err: any)
				note:set(words(err))
			end)
		end,
		on_retry = function(chat: string)
			note:set(nil)
			sessions.retry_compare(chat):after(function() end, function(err: any)
				note:set(words(err))
			end)
		end,
	}
end)

return M
