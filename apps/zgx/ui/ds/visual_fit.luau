-- How narrow a visual's nodes still read. What stands side by side breaks into fewer columns where
-- one would get less, as on the phones (crates/mobile/src/visual/layout.rs, `least`).
local look = require("@self/look")

local M = {}

M.CHART = 160
-- A table's cell padding where its columns are pressed for room.
M.TIGHT = 5
local FIGURE, PROSE, WORD, OTHER = 100, 110, 150, 96
local WEIGHT = { regular = 400, medium = 500, semibold = 600, bold = 700 }
local SIZES = { xs = 11, sm = 12, body = 14, lg = 15, xl = 16, xxl = 19 }

-- A slider's drag asks for the same words again at every step.
local KEPT = 4000
local kept: { [string]: number }, count = {}, 0

local function wide(text: string, size: string, weight: number, mono: boolean?): number
	local token = ui.theme.get(`zeron.visual.text.{size}.size`)
	local points = if type(token) == "number" then token else SIZES[size]
	local font = if mono then look.code_family() else look.interface_family()
	local key = `{points} {weight} {font} {text}`
	local width = kept[key]
	if not width then
		if count >= KEPT then
			kept, count = {}, 0
		end
		width = ui.measure_text(text, { size = points, weight = weight, font = font }).w
		kept[key] = width
		count += 1
	end
	return width
end

local function longest(text: string, size: string, weight: number, mono: boolean?): number
	local most = 0
	for word in string.gmatch(text, "%S+") do
		most = math.max(most, wide(word, size, weight, mono))
	end
	return math.min(most, WORD)
end

-- No broken word, and four lines or lines of a few words.
local function reads(text: string, size: string, weight: number): number
	return math.max(longest(text, size, weight), math.min(wide(text, size, weight) / 4, PROSE))
end

local function widest(list: { any }?): number
	local most = 0
	for _, one in list or {} do
		most = math.max(most, M.least(one))
	end
	return most
end

local function own(n: any): number
	local k = n.k
	if k == "text" then
		local all, most = 0, 0
		for _, s in n.spans or {} do
			local weight = WEIGHT[s.weight or n.weight] or WEIGHT.regular
			all += wide(s.t or "", n.size, weight, s.mono or n.mono)
			most = math.max(most, longest(s.t or "", n.size, weight, s.mono or n.mono))
		end
		local least = math.max(most, math.min(all / 4, PROSE))
		return if n.truncate then math.min(least, OTHER) else least
	elseif k == "stat" then
		return math.max(wide(n.value or "", "xxl", WEIGHT.semibold), reads(n.label or "", "sm", WEIGHT.regular))
	elseif k == "table" then
		local sum = 0
		for _, w in M.table(n) do
			sum += w + 2 * M.TIGHT
		end
		return sum
	elseif k == "chart" or k == "quiz" or k == "input" then
		return M.CHART
	elseif k == "canvas" or k == "scene" or k == "shader" then
		return math.max(FIGURE, n.least or 0)
	elseif k == "toggle" then
		return 48 + reads(n.label or "", "body", WEIGHT.regular)
	elseif k == "button" or k == "link" then
		return math.min(wide(n.label or "", "body", WEIGHT.medium) + 28, WORD)
	elseif k == "tabs" or k == "select" or k == "slider" then
		return OTHER
	elseif k == "space" then
		return n.size or 0
	end
	return widest(n.children)
end

function M.least(n: any): number
	local least = own(n)
	return if n.w then math.min(n.w, least) else least
end

-- The narrowest each column of a table reads in, without its padding.
function M.table(n: any): { number }
	local count = #(n.columns or {})
	for _, row in n.rows or {} do
		count = math.max(count, #row)
	end
	local out = {}
	for c = 1, count do
		local column = (n.columns or {})[c]
		local least = if column and column.label then reads(column.label, "sm", WEIGHT.medium) else 0
		for _, row in n.rows or {} do
			if row[c] then
				least = math.max(least, M.least(row[c]))
			end
		end
		out[c] = 1 + math.ceil(if column and column.w then math.min(column.w, least) else least)
	end
	return out
end

-- How many side by side read well, at most `most`: a last row of one is made fuller.
function M.columns(children: { any }, gap: number, width: number, most: number): number
	local least = widest(children)
	local function fits(n: number): boolean
		return (width - gap * (n - 1)) / n + 0.5 >= least
	end
	if width <= 0 or fits(most) then
		return most
	end
	for n = most - 1, 2, -1 do
		if fits(n) and (n == 2 or #children % n ~= 1) then
			return n
		end
	end
	return 1
end

-- The same for a row's children: 0 where the row holds them all.
function M.row(children: { any }, gap: number, width: number): number
	local sum = gap * (#children - 1)
	for _, one in children do
		sum += M.least(one)
	end
	if #children < 2 or width <= 0 or sum <= width + 0.5 then
		return 0
	end
	return M.columns(children, gap, width, #children)
end

return M
