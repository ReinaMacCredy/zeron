--!strict

local graph = require("./graph")
local motion = require("@ds/motion")

-- The commit graph as it is drawn, shared by a chat's History and the Git page.
local M = {}

local ROW, LANE, DOT, STROKE, MAX_LANES = 30, 12, 3, 1.5, 8
M.ROW, M.LANE, M.MAX_LANES = ROW, LANE, MAX_LANES
local FOCUS_STROKE, NODE_GROW, DIM = 2.25, 0.75, 0.24
local NODE_HIT, LINE_HIT = 8.5, 5.5

-- `left` and `right` are the room beside the lanes, `dot` a commit's size.
export type Geometry = { spacing: number, compact: boolean, rail: boolean, left: number?, right: number?, dot: number? }
export type Around = { above: number?, below: boolean }
export type Mark = "dot" | "head" | "merge" | "draft"

export type Focus = {
	path: State<number?>,
	active: State<boolean>,
	graph: (owner: string, color: number?) -> (),
	row: (owner: string, color: number?) -> (),
}
local HUES = {
	"$accent",
	"$zeron.visual.series.teal",
	"$zeron.visual.series.violet",
	"$zeron.visual.series.amber",
	"$zeron.visual.series.rose",
	"$zeron.visual.series.sky",
}
function M.hue(n: number): string
	return if n < 0 then "$text.tertiary" else HUES[(n % #HUES) + 1]
end
local hue = M.hue

function M.when_short(at: number): string
	local s = math.max(0, os.time() - at)
	if s < 60 then
		return "now"
	elseif s < 3600 then
		return `{s // 60}m`
	elseif s < 86400 then
		return `{s // 3600}h`
	elseif s < 7 * 86400 then
		return `{s // 86400}d`
	end
	local same_year = os.date("%Y", at) == os.date("%Y")
	local day = (string.gsub(os.date("%d", at) :: string, "^0", ""))
	return if same_year then `{os.date("%b", at)} {day}` else `{os.date("%b", at)} {day}, {os.date("%Y", at)}`
end
function M.when_whole(at: number): string
	local day = (string.gsub(os.date("%d", at) :: string, "^0", ""))
	return `{os.date("%a", at)}, {os.date("%b", at)} {day}, {os.date("%Y %H:%M", at)}`
end

export type Ref = { kind: string, name: string }
-- (A remote branch its own local one stands beside is left out, but for `every`.)
function M.refs_of(raw: { string }?, remotes: { string }?, every: boolean?): { Ref }
	local out: { Ref } = {}
	local remote: { [string]: boolean }? = nil
	if remotes then
		remote = {}
		for _, r in remotes do
			(remote :: { [string]: boolean })[r] = true
		end
	end
	local function is_remote(r: string): boolean
		return if remote then remote[r] == true else string.find(r, "/", 1, true) ~= nil
	end
	local locals: { [string]: boolean } = {}
	for _, r in raw or {} do
		local head = string.match(r, "^HEAD %-> (.+)$")
		if head then
			locals[head] = true
		elseif r ~= "HEAD" and not string.match(r, "^tag: ") and not is_remote(r) then
			locals[r] = true
		end
	end
	local far: { Ref } = {}
	for _, r in raw or {} do
		local head = string.match(r, "^HEAD %-> (.+)$")
		local tag = string.match(r, "^tag: (.+)$")
		if head then
			table.insert(out, 1, { kind = "head", name = head })
		elseif tag then
			table.insert(out, { kind = "tag", name = tag })
		elseif r == "HEAD" or string.match(r, "^[^/]+/HEAD$") then
			continue
		else
			local remote_of = if is_remote(r) then string.match(r, "^[^/]+/(.+)$") else nil
			if not every and remote_of and locals[remote_of] then
				continue
			end
			if is_remote(r) then
				table.insert(far, { kind = "remote", name = r })
			else
				table.insert(out, { kind = "branch", name = r })
			end
		end
	end
	return table.move(far, 1, #far, #out + 1, out)
end

function M.is_head(raw: { string }?): boolean
	for _, r in raw or {} do
		if r == "HEAD" or string.match(r, "^HEAD %-> ") then
			return true
		end
	end
	return false
end

function M.lane_x(lane: number, g: Geometry): number
	local spacing = if g.compact then LANE else g.spacing
	local at = if g.compact then 1 else lane
	return (g.left or 3) + (at - 0.5) * spacing
end
local lane_x = M.lane_x

function M.width(lanes: number, g: Geometry): number
	return if g.compact then LANE + 6 else (g.left or 3) + lanes * g.spacing + (g.right or 3)
end

local function draw_node(c: any, cx: number, cy: number, node: Mark, ink: string, dot: number)
	if node == "draft" then
		c:circle(cx, cy, dot + 0.6, "$zeron.settings.card")
		c:stroke(ui.path():arc(cx, cy, dot + 0.6, 0, 360), ink, STROKE, { dash = { 2.4, 2 } })
	elseif node == "merge" then
		c:circle(cx, cy, dot, "$zeron.settings.card")
		c:stroke(ui.path():arc(cx, cy, dot, 0, 360), ink, 1.8)
	else
		if node == "head" then
			c:circle(cx, cy, dot + 2.5, "$zeron.settings.card")
			c:stroke(ui.path():arc(cx, cy, dot + 2, 0, 360), ink, 1)
		end
		c:circle(cx, cy, dot, ink)
	end
end

local function draw_row(c: any, h: number, row: graph.Row, lanes: number, node: Mark, only: number?, stroke: number, grown: number, g: Geometry, around: Around)
	if g.compact then
		local x = lane_x(1, g)
		if g.rail and around.above ~= nil and (only == nil or around.above == only) then
			c:line(x, 0, x, h / 2, hue(around.above :: number), stroke)
		end
		if g.rail and around.below and (only == nil or row.color == only) then
			c:line(x, h / 2, x, h, hue(row.color), stroke)
		end
	else
		for _, l in row.lines do
			if l.a > lanes or l.b > lanes or (only ~= nil and l.color ~= only) then
				continue
			end
			local x1, y1, x2, y2 = lane_x(l.a, g), l.from * h, lane_x(l.b, g), l.to * h
			local ink = hue(l.color)
			local dash = if l.color < 0 then { 3, 3 } else nil
			if x1 == x2 then
				c:line(x1, y1, x2, y2, ink, stroke, if dash then { dash = dash } else nil)
			else
				local mid = (y1 + y2) / 2
				c:stroke(ui.path():move(x1, y1):cubic(x1, mid, x2, mid, x2, y2), ink, stroke, { cap = "round", dash = dash })
			end
		end
	end
	if (g.compact or row.col <= lanes) and (only == nil or row.color == only) then
		draw_node(c, lane_x(row.col, g), h / 2, node, hue(row.color), (g.dot or DOT) + grown)
	end
end

local function from_segment(px: number, py: number, x1: number, y1: number, x2: number, y2: number): number
	local dx, dy = x2 - x1, y2 - y1
	local len = dx * dx + dy * dy
	local t = if len > 0 then math.clamp(((px - x1) * dx + (py - y1) * dy) / len, 0, 1) else 0
	local qx, qy = x1 + t * dx - px, y1 + t * dy - py
	return math.sqrt(qx * qx + qy * qy)
end

function M.hit(row: graph.Row, lanes: number, x: number, y: number, h: number, g: Geometry): number?
	if g.compact then
		return if math.abs(x - lane_x(1, g)) <= LINE_HIT then row.color else nil
	end
	if row.col <= lanes then
		local dx, dy = x - lane_x(row.col, g), y - h / 2
		if dx * dx + dy * dy <= NODE_HIT * NODE_HIT then
			return row.color
		end
	end
	local best, best_d = nil :: number?, LINE_HIT
	for _, l in row.lines do
		if l.a > lanes or l.b > lanes then
			continue
		end
		local x1, y1, x2, y2 = lane_x(l.a, g), l.from * h, lane_x(l.b, g), l.to * h
		local d = math.huge
		if x1 == x2 then
			d = from_segment(x, y, x1, y1, x2, y2)
		else
			local mid = (y1 + y2) / 2
			local px, py = x1, y1
			for k = 1, 10 do
				local t = k / 10
				local u = 1 - t
				local qx = u * u * u * x1 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t * t * t * x2
				local qy = u * u * u * y1 + 3 * u * u * t * mid + 3 * u * t * t * mid + t * t * t * y2
				d = math.min(d, from_segment(x, y, px, py, qx, qy))
				px, py = qx, qy
			end
		end
		if d <= best_d then
			best, best_d = l.color, d
		end
	end
	return best
end

function M.cell(row: graph.Row, lanes: number, node: Mark, focus: Focus, owner: string, geom: State<Geometry>, around: Around): Node
	local function w(): number
		return M.width(lanes, geom:get())
	end
	return ui.div {
		class = "git-graph",
		w = w,
		h = ROW,
		shrink = 0,
		relative = true,
		aria_hidden = true,
		on_pointer_move = function(e: any)
			focus.graph(owner, M.hit(row, lanes, e.local_x, e.local_y, ROW, geom:peek()))
		end,
		on_hover = function(inside: boolean)
			if not inside then
				focus.graph(owner, nil)
			end
		end,
		ui.canvas {
			w = w,
			h = ROW,
			opacity = ui.tween(ui.computed(function(): number
				return if focus.active:get() then DIM else 1
			end), motion.hover()),
			draw = function(c, _w, h)
				draw_row(c, h, row, lanes, node, nil, STROKE, 0, geom:get(), around)
			end,
		},
		ui.canvas {
			class = "git-graph-lit",
			absolute = true,
			left = 0,
			top = 0,
			w = w,
			h = ROW,
			opacity = ui.tween(ui.computed(function(): number
				return if focus.active:get() then 1 else 0
			end), motion.hover()),
			draw = function(c, _w, h)
				local p = focus.path:get()
				if p ~= nil then
					draw_row(c, h, row, lanes, node, p, FOCUS_STROKE, NODE_GROW, geom:get(), around)
				end
			end,
		},
	}
end

-- The lane under the pointer, lit across the rows. Called as a component builds.
function M.use_focus(): Focus
	local lit = ui.use_state(nil :: number?)
	local active = ui.use_state(false)
	local on_graph: { owner: string?, color: number? } = { owner = nil, color = nil }
	local on_row: { owner: string?, color: number? } = { owner = nil, color = nil }
	local clear: (() -> ())? = nil
	local function settle()
		local p = if on_graph.color ~= nil then on_graph.color else on_row.color
		if p ~= nil then
			if clear then
				clear()
				clear = nil
			end
			if lit:peek() ~= p then
				lit:set(p)
			end
			if not active:peek() then
				active:set(true)
			end
			return
		end
		if active:peek() then
			active:set(false)
		end
		local was = lit:peek()
		if clear then
			clear()
		end
		clear = ui.after(motion.ms(motion.HOVER_MS), function()
			clear = nil
			if not active:peek() and lit:peek() == was then
				lit:set(nil)
			end
		end)
	end
	local function said(where: { owner: string?, color: number? }, owner: string, color: number?)
		if color == nil and where.owner ~= owner then
			return
		end
		if where.owner == owner and where.color == color then
			return
		end
		where.owner, where.color = if color ~= nil then owner else nil, color
		settle()
	end
	return {
		path = lit,
		active = active,
		graph = function(owner: string, color: number?)
			said(on_graph, owner, color)
		end,
		row = function(owner: string, color: number?)
			said(on_row, owner, color)
		end,
	}
end

return M
