-- An edit's changes as the file opened from its row shows them (ds/activity
-- sets them as it opens the file; ds/file_viewer steps through them and
-- ds/code_editor marks them in its gutter): each run of changed lines (a stop),
-- the lines it added, and the lines a removal sits above. Kept by the
-- edit's path until an edit of the same file is opened.
local M = {}

export type Stop = { line: number, end_line: number? }
-- (`added`, `removed`: by the line's number as a string; a state's table takes no integer keys.)
export type Marks = { stops: { Stop }, added: { [string]: boolean }, removed: { [string]: boolean } }

local BY_PATH = ui.state("edit_marks", {} :: { [string]: Marks })

function M.set(path: string, marks: Marks?)
	BY_PATH:set_key(path, marks)
end

-- A file's marks, by its path in its folder or its whole path: an edit's
-- path may be either.
function M.of(path: string?, absolute: string?): Marks?
	local all = BY_PATH:get()
	if absolute and all[absolute] then
		return all[absolute]
	end
	if path and all[path] then
		return all[path]
	end
	for p, m in all do
		if path and string.sub(p, -(#path + 1)) == "/" .. path then
			return m
		end
		if absolute and string.sub(absolute, -(#p + 1)) == "/" .. p then
			return m
		end
	end
	return nil
end

return M
