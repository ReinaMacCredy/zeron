-- A link to something of Zeron's own, `[title](zeron-chat:<id>)` or `[title](zeron-task:<id>)`, opened.

local route = require("@app/screens/shell/route")
local task_card = require("@app/screens/tasks/card")
local tasks = require("@app/screens/tasks/store")
local locale = require("@ds/locale")
local toast = require("@ds/toast")

local M = {}

function M.task(target: string): string?
	return string.match(target, "^zeron%-task:([%w%-_]+)$")
end

-- False when `target` is neither. `before` runs ahead of leaving the page.
function M.open(target: string, before: (() -> ())?): boolean
	local chat, task = string.match(target, "^zeron%-chat:([%w%-_]+)$"), M.task(target)
	if not chat and not task then
		return false
	end
	if task and not tasks.parts:peek().by_id[task] then
		toast.show { title = locale.s("tasks.gone") }
		return true
	end
	if before then
		before()
	end
	if chat then
		route.open_session(chat)
	elseif task then
		route.plugin_page("zeron", "tasks")
		task_card.open(task)
	end
	return true
end

return M
