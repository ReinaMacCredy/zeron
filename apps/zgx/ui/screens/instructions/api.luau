--!strict
local M = {}

function M.draft(target: any, file: string, id: string): any
	return ui.call("instructions.draft", { target = target, file = file, id = id })
end

function M.stop(target: any, id: string): any
	return ui.call("instructions.stop_draft", { target = target, id = id })
end

return M
