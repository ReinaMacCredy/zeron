-- What a message goes with, from the chips on its draft (screens/chat/shared's cargo), for whichever composer sends it: the chat page's, a side chat's.

local Quote = require("@ds/quote")
local Comments = require("@app/screens/chat/comments")
local Annotation = require("@ds/annotation")
local ChatLinks = require("@app/screens/chat/chat_links")
local AttachmentMentions = require("@ds/attachment_mentions")

local M = {}

export type Pack = {
	typed: string,
	attachments: { any },
	quotes: { Quote.Quote },
	picks: { { [string]: any } },
	comments: { Comments.Comment },
	chats: { { name: string, chat: string, mark: string? } },
}

M.CHATS_HEADER = "Chats attached:"

-- `words` with `chats`' block after them.
function M.with_chats(words: string, chats: { { name: string, chat: string, mark: string? } }): string
	local lines: { string } = {}
	for _, c in chats do
		local link = ChatLinks.link(c.name, c.chat)
		if link then
			table.insert(lines, `- {link}`)
		end
	end
	if #lines == 0 then
		return words
	end
	local block = `{M.CHATS_HEADER}\n{table.concat(lines, "\n")}`
	return if string.find(words, "%S") then `{words}\n\n{block}` else block
end

-- `typed`: the words taken from the draft. `text`: what the composer sent, if
-- that's nothing.
function M.pack(chips: { any }, typed: string, text: string): Pack
	local p: Pack = { typed = typed, attachments = {}, quotes = {}, picks = {}, comments = {}, chats = {} }
	for _, item in chips do
		if item.kind == "comment" then
			table.insert(p.comments, { file = item.file, line = item.line, body = item.body, to = item.to, side = item.side, snippet = item.snippet })
		elseif item.path then
			-- (A project's file: on the session's computer already.)
			-- (An Appshot goes as its picture; what it shows of the app, below.)
			-- (A picture goes up as `Image N` (its number in the draft), as
			-- the shipping app stages one: a mention of it names it so.)
			local picture = item.kind == "image" or item.kind == "appshot"
			local name = item.name
			if picture and type(item.mention) == "number" then
				local ext = string.match(item.path, "(%.[%w]+)$") or ""
				name = AttachmentMentions.image_label(item.mention) .. ext
			end
			table.insert(p.attachments, { kind = if item.kind == "appshot" then "image" else item.kind, path = item.path, name = name, rel = item.rel, on_host = item.on_host })
		elseif item.kind == "annotation" and item.quote then
			table.insert(p.quotes, { text = item.quote, who = item.name, from = item.from })
		elseif item.kind == "annotation" and item.annotation then
			table.insert(p.picks, item)
		elseif item.kind == "text" and item.text then
			p.typed = p.typed .. "\n\n" .. item.text
		elseif item.kind == "chat" and item.chat then
			table.insert(p.chats, { name = item.name, chat = item.chat, mark = item.mark })
			if p.typed == "" and text ~= "" then
				p.typed = text
			end
		end
	end
	return p
end

function M.text(words: string, p: Pack): string
	local picks: { any } = {}
	for _, item in p.picks do
		if not string.find(words, Annotation.token(item.annotation or item), 1, true) then
			table.insert(picks, item)
		end
	end
	-- (The chats' block last: the host takes it off first, src/chat.rs.)
	return M.with_chats(Comments.with_comments(Annotation.with_annotations(Quote.with_quotes(words, p.quotes), picks), p.comments), p.chats)
end

function M.label(item: any): string?
	if item.kind == "comment" then
		return Comments.place(item)
	elseif item.kind == "annotation" and item.quote then
		return Quote.where({ text = item.quote, who = item.name, from = item.from })
	elseif item.kind == "annotation" and item.annotation then
		return Annotation.label(item.annotation.index or item.index or 0)
	elseif item.kind == "text" then
		return nil
	end
	return if type(item.name) == "string" and item.name ~= "" then item.name else nil
end

function M.kind(item: any): (string, string)
	if item.kind == "comment" then
		return "comment", "chat-round-line"
	elseif item.kind == "annotation" and item.quote then
		return "quote", "cursor"
	elseif item.kind == "annotation" then
		return "annotation", "cursor"
	elseif item.kind == "chat" then
		return "chat", "side-chat"
	elseif item.kind == "appshot" then
		return "appshot", "gallery"
	elseif item.kind == "image" then
		return "image", "gallery"
	end
	return "file", "paperclip"
end

function M.mention(item: any): string?
	if item.kind == "chat" and item.chat then
		return ChatLinks.link(item.name, item.chat)
	elseif item.kind == "annotation" and item.annotation then
		return Annotation.token(item.annotation)
	elseif item.path and M.number(item) then
		local picture = item.kind == "image" or item.kind == "appshot"
		return AttachmentMentions.link(M.number(item) :: number, if picture then nil else item.name)
	end
	return nil
end

-- An attached file's number in the draft: upstream's `mention`, or our chip's own (shared's `take`).
function M.number(item: any): number?
	return if type(item.mention) == "number" then item.mention elseif type(item.number) == "number" then item.number else nil
end

-- The words as they go: a mention of an attachment no longer attached
-- leaves as its plain label (proto `demote_unattached_mentions`).
function M.settle(words: string, chips: { any }): string
	local numbers: { number } = {}
	for _, item in chips do
		if item.path and type(item.mention) == "number" then
			table.insert(numbers, item.mention)
		end
		-- (A chip in the words, ours, by its own number: shared's `take`.)
		if type(item.number) == "number" then
			table.insert(numbers, item.number)
		end
	end
	return AttachmentMentions.demote_unattached(words, numbers)
end

-- What a sent message shows of what it carries.
function M.shown(p: Pack): { any }
	local out = {}
	for _, a in p.attachments do
		table.insert(out, {
			kind = if a.kind == "image" then "image" else "file",
			name = a.name,
			src = if a.kind == "image" then a.path else nil,
		})
	end
	for _, q in p.quotes do
		table.insert(out, { kind = "file", icon = "cursor", name = Quote.where(q), meta = Quote.excerpt(q.text) })
	end
	for _, chip in Annotation.shown(p.picks) do
		table.insert(out, chip)
	end
	for _, c in p.chats do
		table.insert(out, { kind = "chat", name = c.name, chat = c.chat, mark = c.mark })
	end
	if #p.comments > 0 then
		local places: { string } = {}
		for _, c in p.comments do
			table.insert(places, Comments.place(c))
		end
		table.insert(out, {
			kind = "file",
			icon = "chat-round-line",
			name = ui.t("chat.composer.comments", { n = #p.comments }):get(),
			meta = table.concat(places, ", "),
		})
	end
	return out
end

return M
