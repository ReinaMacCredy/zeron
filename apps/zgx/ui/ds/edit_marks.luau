-- An edit's changes as the file opened from its row shows them (ds/activity
-- sets them as it opens the file; ds/file_viewer marks them in its gutter
-- through ds/code_editor and steps through them; screens/files moves the
-- line it opens at along with them). Each stop is a run of changed lines as
-- the edit left them, with the first words it added there, so a stop finds
-- its place again once later edits have moved the file's lines. They last
-- while a view shows that file: it drops them once it shows another file,
-- closes, or the reader hides them.
local M = {}

export type Stop = { line: number, end_line: number?, added: { number }, words: { string }, cut: boolean? }
export type Raw = { stops: { Stop } }
-- As the file reads now. (`added`, `removed`: by the line's number as a
-- string; a state's table takes no integer keys.)
export type Marks = { stops: { Stop }, added: { [string]: boolean }, removed: { [string]: boolean } }

-- (Made on first use: the module's pure half runs where no `ui` is.)
local by_path: State<{ [string]: Raw }>? = nil
local function store(): State<{ [string]: Raw }>
	if not by_path then
		by_path = ui.state("edit_marks", {} :: { [string]: Raw })
	end
	return by_path :: State<{ [string]: Raw }>
end
local REACH = 5000

-- (A Windows device's paths, by the `/` the file view names them with.)
local function slashed(path: string?): string?
	return if path then (string.gsub(path, "\\", "/")) else nil
end

function M.set(path: string, raw: Raw?)
	store():set_key(slashed(path) :: string, raw)
end

-- An edit's path may be a file's path in its folder or its whole path.
local function key_of(all: { [string]: Raw }, path: string?, absolute: string?): string?
	path, absolute = slashed(path), slashed(absolute)
	if absolute and all[absolute] then
		return absolute
	end
	if path and all[path] then
		return path
	end
	for p in all do
		if path and string.sub(p, -(#path + 1)) == "/" .. path then
			return p
		end
		if absolute and string.sub(absolute, -(#p + 1)) == "/" .. p then
			return p
		end
	end
	return nil
end

function M.of(path: string?, absolute: string?): Raw?
	local all = store():get()
	local k = key_of(all, path, absolute)
	return if k then all[k] else nil
end

function M.clear(path: string?, absolute: string?)
	local k = key_of(store():peek(), path, absolute)
	if k then
		store():set_key(k, nil)
	end
end

local function fits(lines: { string }, at: number, words: { string }): boolean
	for i, w in words do
		if lines[at + i - 1] ~= w then
			return false
		end
	end
	return true
end

-- Where a stop's words start in the file now: its own line while they are
-- still there, else the nearest place they are; nil once they are gone. A
-- stop of blank lines only has nothing to go by and keeps its line.
local function moved(lines: { string }, s: Stop): number?
	local words = s.words or {}
	local said = false
	for _, w in words do
		if string.find(w, "%S") then
			said = true
			break
		end
	end
	if not said or fits(lines, s.line, words) then
		return s.line
	end
	for d = 1, REACH do
		if fits(lines, s.line + d, words) then
			return s.line + d
		end
		if s.line - d >= 1 and fits(lines, s.line - d, words) then
			return s.line - d
		end
	end
	return nil
end

-- The marks as the file's `text` reads now (without it, where the edit left them).
function M.anchored(raw: Raw?, text: string?): Marks?
	if not raw or type(raw.stops) ~= "table" then
		return nil
	end
	local lines = if text then string.split(text, "\n") else nil
	local stops: { Stop } = {}
	local added: { [string]: boolean } = {}
	local removed: { [string]: boolean } = {}
	for _, s in raw.stops do
		local at = if lines then moved(lines, s) else s.line
		if at then
			local d = at - s.line
			table.insert(stops, { line = at, end_line = if s.end_line then s.end_line + d else nil, added = {}, words = s.words, cut = s.cut })
			for _, n in s.added or {} do
				added[tostring(n + d)] = true
			end
			if s.cut then
				removed[tostring(at)] = true
			end
		end
	end
	return if #stops > 0 then { stops = stops, added = added, removed = removed } else nil
end

-- A place in the file as the edit saw it (`at`: line, column, end_line),
-- moved as far as the nearest of its stops has moved since.
function M.correct(at: any, raw: Raw?, text: string?): any
	if type(at) ~= "table" or type(at.line) ~= "number" or not raw or type(raw.stops) ~= "table" or not text then
		return at
	end
	local best, gap = nil :: Stop?, math.huge
	for _, s in raw.stops do
		local last = s.end_line or s.line
		local g = if at.line < s.line then s.line - at.line elseif at.line > last then at.line - last else 0
		if g < gap then
			best, gap = s, g
		end
	end
	if not best then
		return at
	end
	local to = moved(string.split(text, "\n"), best)
	if not to or to == best.line then
		return at
	end
	local d = to - best.line
	return { line = at.line + d, column = at.column, end_line = if type(at.end_line) == "number" then at.end_line + d else nil }
end

return M
