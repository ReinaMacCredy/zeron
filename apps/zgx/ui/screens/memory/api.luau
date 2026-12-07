--!strict
local M = {}

function M.count(target: any): any
	return ui.call("memory.count", { target = target })
end

function M.list(target: any, query: string?): any
	return ui.call("memory.list", { target = target, query = query })
end

function M.read(target: any, name: string): any
	return ui.call("memory.read", { target = target, name = name })
end

function M.write(target: any, name: string, body: string, hash: string): any
	return ui.call("memory.write", { target = target, name = name, body = body, hash = hash })
end

function M.delete(target: any, name: string, hash: string): any
	return ui.call("memory.delete", { target = target, name = name, hash = hash })
end

return M
