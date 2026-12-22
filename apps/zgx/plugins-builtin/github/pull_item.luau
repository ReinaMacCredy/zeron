--!strict

local people = require("@ds/people")

export type Item = {
	number: number,
	title: string,
	url: string,
	repository: string?,
	author: { login: string?, avatarUrl: string? }?,
	isDraft: boolean?,
	reviewDecision: string?,
	mergeability: string?,
	ci: { state: string? }?,
	additions: number?,
	deletions: number?,
	headRefName: string?,
	sha: string?,
	cross: boolean?,
}

local CI: { [string]: string } = { failed = "ci_failing", pending = "ci_pending", passed = "ci_passed" }

local M = {}

function M.status(zeron: any, item: Item): string
	local out = {}
	if item.isDraft then
		table.insert(out, zeron.s("board.status.draft"))
	end
	if item.reviewDecision == "changesRequested" then
		table.insert(out, zeron.s("board.status.changes"))
	end
	if item.mergeability == "conflicting" then
		table.insert(out, zeron.s("board.status.conflicts"))
	end
	if item.reviewDecision == "approved" then
		table.insert(out, zeron.s("board.status.approved"))
	end
	local ci = CI[(item.ci and item.ci.state) or ""]
	if ci then
		table.insert(out, zeron.s(`board.status.{ci}`))
	end
	return table.concat(out, " · ")
end

function M.matches(zeron: any, item: Item, query: string): boolean
	local text = string.lower(`{item.title} {item.repository or ""} #{item.number} {M.status(zeron, item)} {(item.author and item.author.login) or ""}`)
	for word in string.gmatch(string.lower(query), "%S+") do
		if not string.find(text, word, 1, true) then
			return false
		end
	end
	return true
end

function M.who(login: string?, avatar: string?): people.Who
	local name = login or "someone"
	local own = if type(avatar) == "string" and string.match(avatar, "^https://avatars%.githubusercontent%.com/") then avatar else nil
	local src = own or (if login and #login <= 39 and string.match(login, "^%w[%w%-]*$") then `https://github.com/{login}.png?size=96` else nil)
	return {
		id = name,
		name = name,
		src = if src
			then function(): string?
				return src
			end
			else nil,
	}
end

return M
