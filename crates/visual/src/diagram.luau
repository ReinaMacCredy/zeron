-- ui.diagram lowers to a canvas, whose height is fixed before its width is known: ranks and
-- wrapped labels are settled here for the narrowest reply column, and the draw only spreads
-- each rank across the width it gets.
local ui, phone_text = ...

local NARROW, MAX_HEIGHT = 320, 720
local PAD_X, PAD_Y = 12, 8
local TEXT, MORE, CHAR, CHAR_XS, LINE, NOTE_LINE, MIN_CELLS, MIN_GAP
local function size(text)
	TEXT, MORE = text, 22 * text
	CHAR, CHAR_XS = 6.6 * text, 5.9 * text
	LINE, NOTE_LINE = 18 * text, 16 * text
	MIN_CELLS, MIN_GAP = if text > 1 then 5 else 10, 20 * text
end
size(phone_text or 1)
local COL_GAP, MAX_NODES, MAX_EDGES = 20, 40, 80
local PROPS = { nodes = true, edges = true, width = true, grow = true, key = true }
local NODE = { "id", "label", "note", "color" }
local EDGE = { "from", "to", "label", "dashed" }

local function cells(text)
	local n = 0
	for _, c in utf8.codes(text) do
		if c >= 0x1100 then
			n += 2
		elseif c < 0x300 or c > 0x36F then
			n += 1
		end
	end
	return n
end

-- The bytes of the longest prefix that fits in limit cells.
local function fit(text, limit)
	local used = 0
	for at, c in utf8.codes(text) do
		used += cells(utf8.char(c))
		if used > limit then
			return at - 1
		end
	end
	return #text
end

local function clip(text, limit)
	if cells(text) <= limit then
		return text
	end
	return string.sub(text, 1, fit(text, math.max(limit - 1, 1))) .. "…"
end

local function wrap(text, limit, max_lines)
	local lines, line, used = {}, "", 0
	local function flush()
		table.insert(lines, line)
		line, used = "", 0
	end
	for word in string.gmatch(text, "%S+") do
		while cells(word) > limit do
			if used > 0 then
				flush()
			end
			local cut = math.max(fit(word, limit), 1)
			table.insert(lines, string.sub(word, 1, cut))
			word = string.sub(word, cut + 1)
		end
		local n = cells(word)
		if n > 0 then
			if used > 0 and used + 1 + n > limit then
				flush()
			end
			line = if used > 0 then line .. " " .. word else word
			used += n + (if used > 0 then 1 else 0)
		end
	end
	if used > 0 then
		flush()
	end
	if #lines > max_lines then
		lines[max_lines] = clip(lines[max_lines] .. " " .. lines[max_lines + 1], limit)
		for i = #lines, max_lines + 1, -1 do
			lines[i] = nil
		end
	end
	return lines
end

local function known(entry, keys, what)
	for key in entry do
		if type(key) ~= "number" and not table.find(keys, key) then
			local takes = table.concat(keys, ", ")
			error(`a ui.diagram {what} has no '{key}'; it takes {takes}`, 4)
		end
	end
end

local function lay_out(props)
	if type(props) ~= "table" then
		error("ui.diagram takes a table: ui.diagram { nodes = { ... }, edges = { ... } }", 3)
	end
	for key in props do
		if not PROPS[key] then
			error(
				`ui.diagram has no '{key}'; it takes nodes and edges, and is always drawn top to bottom`,
				3
			)
		end
	end
	if type(props.nodes or {}) ~= "table" or type(props.edges or {}) ~= "table" then
		error("ui.diagram takes nodes = { ... } and edges = { ... }", 3)
	end

	local nodes, by_id = {}, {}
	local function node(id)
		id = tostring(id)
		local n = by_id[id]
		if not n then
			if #nodes >= MAX_NODES then
				error(`ui.diagram draws at most {MAX_NODES} nodes; group some of them`, 4)
			end
			n = { label = id, out = {}, up = {}, down = {} }
			by_id[id] = n
			table.insert(nodes, n)
		end
		return n
	end
	for _, entry in ipairs(props.nodes or {}) do
		if type(entry) == "table" then
			known(entry, NODE, "node")
			local id = entry.id or entry[1] or entry.label
			if id == nil then
				error(
					'a ui.diagram node is "id" or { id = "a", label = "A", note = "small print", color = "accent" }',
					3
				)
			end
			local n = node(id)
			n.label = tostring(entry.label or entry[2] or id)
			n.note = if entry.note ~= nil then tostring(entry.note) else nil
			n.color = entry.color
		else
			node(entry)
		end
	end

	local edges, loops, labelled = {}, {}, false
	for _, entry in ipairs(props.edges or {}) do
		if type(entry) ~= "table" then
			error('a ui.diagram edge is { "from", "to" } or { "from", "to", "label" }', 3)
		end
		known(entry, EDGE, "edge")
		local from, to = entry.from or entry[1], entry.to or entry[2]
		if from == nil or to == nil then
			error('a ui.diagram edge is { "from", "to" } or { "from", "to", "label" }', 3)
		end
		if #edges + #loops >= MAX_EDGES then
			error(`ui.diagram draws at most {MAX_EDGES} edges`, 3)
		end
		local label = entry.label or entry[3]
		local edge = {
			from = node(from),
			to = node(to),
			label = if label ~= nil and label ~= "" then tostring(label) else nil,
			dash = if entry.dashed then 4 else nil,
		}
		labelled = labelled or edge.label ~= nil
		if edge.from == edge.to then
			table.insert(loops, edge)
		else
			table.insert(edges, edge)
			table.insert(edge.from.out, edge)
			edge.from.linked, edge.to.linked = true, true
		end
	end
	if #nodes == 0 then
		error("ui.diagram needs nodes = { ... } or edges = { ... }", 3)
	end

	-- An edge that closes a cycle is laid out reversed and keeps its arrow.
	local seen = {}
	local function visit(n)
		seen[n] = 1
		for _, edge in n.out do
			if seen[edge.to] == 1 then
				edge.back = true
			elseif not seen[edge.to] then
				visit(edge.to)
			end
		end
		seen[n] = 2
	end
	for _, n in nodes do
		if not seen[n] then
			visit(n)
		end
	end
	for _, n in nodes do
		n.into = {}
	end
	-- A label sits by the arrow's end. When several labelled arrows end on one box and this one is
	-- the only labelled arrow leaving its own, it sits by the start instead, clear of the others.
	local ending, leaving = {}, {}
	for _, edge in edges do
		edge.a = if edge.back then edge.to else edge.from
		edge.b = if edge.back then edge.from else edge.to
		table.insert(edge.b.into, edge)
		if edge.label then
			ending[edge.b] = (ending[edge.b] or 0) + 1
			leaving[edge.a] = (leaving[edge.a] or 0) + 1
		end
	end
	for _, edge in edges do
		edge.by_start = edge.label ~= nil and ending[edge.b] > 1 and leaving[edge.a] == 1
	end
	local function rank_of(n)
		if not n.rank then
			n.rank = 1
			for _, edge in n.into do
				n.rank = math.max(n.rank, rank_of(edge.a) + 1)
			end
		end
		return n.rank
	end
	-- A box no arrow touches goes under the one declared before it, so a diagram still being
	-- written grows downward instead of as one wide row.
	for i, n in nodes do
		if not n.linked then
			n.rank = if i > 1 then rank_of(nodes[i - 1]) + 1 else 1
		end
	end
	local ranks = {}
	for _, n in nodes do
		local r = rank_of(n)
		for i = #ranks + 1, r do
			ranks[i] = { items = {} }
		end
	end
	for _, n in nodes do
		table.insert(ranks[n.rank].items, n)
	end

	-- An edge across several ranks takes a slot in each rank it crosses.
	for _, edge in edges do
		edge.path = { edge.a }
		for r = edge.a.rank + 1, edge.b.rank - 1 do
			local slot = { pass = true, rank = r, up = {}, down = {} }
			table.insert(ranks[r].items, slot)
			table.insert(edge.path, slot)
		end
		table.insert(edge.path, edge.b)
		for i = 2, #edge.path do
			table.insert(edge.path[i - 1].down, edge.path[i])
			table.insert(edge.path[i].up, edge.path[i - 1])
		end
	end

	local function place(rank)
		for i, item in rank.items do
			item.at = (i - 0.5) / #rank.items
		end
	end
	local function order(rank, side)
		for i, item in rank.items do
			local sum = 0
			for _, other in item[side] do
				sum += other.at
			end
			item.pull = if #item[side] > 0 then sum / #item[side] else item.at
			item.was = i
		end
		table.sort(rank.items, function(p, q)
			if p.pull ~= q.pull then
				return p.pull < q.pull
			end
			return p.was < q.was
		end)
		place(rank)
	end
	for _, rank in ranks do
		place(rank)
	end
	for _ = 1, 4 do
		for r = 2, #ranks do
			order(ranks[r], "up")
		end
		for r = #ranks - 1, 1, -1 do
			order(ranks[r], "down")
		end
	end

	local widest = 0
	for _, rank in ranks do
		local n = #rank.items
		local room = (NARROW + COL_GAP) / n - COL_GAP - 2 * PAD_X
		local limit = math.clamp(math.floor(room / CHAR), MIN_CELLS, 30)
		rank.h = 0
		for _, item in rank.items do
			if not item.pass then
				item.lines = wrap(item.label, limit, 3)
				item.notes = if item.note then wrap(item.note, math.floor(limit * CHAR / CHAR_XS), 2) else {}
				local w = 0
				for _, line in item.lines do
					w = math.max(w, cells(line) * CHAR)
				end
				for _, line in item.notes do
					w = math.max(w, cells(line) * CHAR_XS)
				end
				item.w = math.max(w + 2 * PAD_X, 56)
				widest = math.max(widest, item.w)
				rank.h = math.max(rank.h, #item.lines * LINE + #item.notes * NOTE_LINE)
			end
		end
	end

	-- Taller than a canvas may be: tighten the gaps, then the boxes, then leave the last ranks out
	-- and say how many boxes that hides. A diagram in a reply's text has no second try.
	local natural = if labelled then 44 * TEXT else 32
	local gap, pad, count, more = natural, PAD_Y, #ranks, 0
	local function height()
		local text = 0
		for r = 1, count do
			text += ranks[r].h
		end
		return text + count * 2 * pad + (count - 1) * gap + 2 + (if more > 0 then MORE else 0)
	end
	if count > 1 and height() > MAX_HEIGHT then
		gap = MIN_GAP
		if height() > MAX_HEIGHT then
			pad = 4
		else
			gap = math.min(natural, MIN_GAP + math.floor((MAX_HEIGHT - height()) / (count - 1)))
		end
	end
	while count > 1 and height() > MAX_HEIGHT do
		for _, item in ranks[count].items do
			more += if item.pass then 0 else 1
		end
		ranks[count] = nil
		count -= 1
	end
	if more > 0 then
		local function shown(list)
			local out = {}
			for _, edge in list do
				if edge.from.rank <= count and edge.to.rank <= count then
					table.insert(out, edge)
				end
			end
			return out
		end
		edges, loops = shown(edges), shown(loops)
	end
	local total = height()
	local y = 1
	for _, rank in ranks do
		rank.h += 2 * pad
		rank.top = y
		y += rank.h + gap
	end

	local line_color = ui.color("muted", 0.9)
	local function head(g, x, y, dy)
		g:polygon({ x - 4.5, y - dy * 7, x + 4.5, y - dy * 7, x, y }, { fill = "muted" })
	end
	local function draw(g, w)
		for _, rank in ranks do
			local n = #rank.items
			rank.pitch = math.min((w - 2 + COL_GAP) / n, widest + 2 * COL_GAP)
			for i, item in rank.items do
				item.x = w / 2 + (i - (n + 1) / 2) * rank.pitch
				item.slot = i
				item.bw = if item.pass then 0 else math.min(rank.pitch - COL_GAP, item.w)
			end
		end
		local labels = {}
		for _, edge in edges do
			local a, b = edge.a, edge.b
			local pts = { a.x, ranks[a.rank].top + ranks[a.rank].h }
			local label_y
			local turns_right = edge.path[2].x > a.x + 0.5
			for i = 2, #edge.path do
				local p, q = edge.path[i - 1], edge.path[i]
				local from_y = ranks[p.rank].top + ranks[p.rank].h
				local to_y = ranks[q.rank].top
				label_y = (from_y + to_y) / 2
				if math.abs(p.x - q.x) > 0.5 then
					local turn = from_y + gap * (0.3 + 0.12 * ((p.slot - 1) % 3))
					table.insert(pts, p.x)
					table.insert(pts, turn)
					table.insert(pts, q.x)
					table.insert(pts, turn)
					label_y = (turn + to_y) / 2
				end
				table.insert(pts, q.x)
				table.insert(pts, if q.pass then to_y + ranks[q.rank].h else to_y)
			end
			g:polyline(pts, { color = line_color, dash = edge.dash })
			if edge.back then
				head(g, pts[1], pts[2], -1)
			else
				head(g, pts[#pts - 1], pts[#pts], 1)
			end
			if edge.label then
				if edge.by_start then
					table.insert(labels, { edge.label, a.x, pts[2] + 9 * TEXT, ranks[a.rank].pitch, not turns_right, a })
				else
					table.insert(labels, { edge.label, b.x, label_y, ranks[b.rank].pitch, not edge.back, b })
				end
			end
		end
		for _, edge in loops do
			local n = edge.from
			local x, cy = n.x + n.bw / 2, ranks[n.rank].top + ranks[n.rank].h / 2
			local loop = { x, cy - 6, x + 12, cy - 6, x + 12, cy + 6, x + 7, cy + 6 }
			g:polyline(loop, { color = line_color, dash = edge.dash })
			g:polygon({ x + 7, cy + 1.5, x + 7, cy + 10.5, x, cy + 6 }, { fill = "muted" })
			if edge.label then
				table.insert(labels, { edge.label, x + 8, cy, ranks[n.rank].pitch, true, edge })
			end
		end
		for _, rank in ranks do
			for _, item in rank.items do
				if not item.pass then
					g:rect(item.x - item.bw / 2, rank.top, item.bw, rank.h, {
						stroke = ui.color(item.color or "muted", 0.6),
						fill = if item.color then ui.color(item.color, 0.1) else nil,
						radius = 8,
					})
					local room = math.max(math.floor((item.bw - PAD_X) / CHAR), 3)
					local ty = rank.top + (rank.h - #item.lines * LINE - #item.notes * NOTE_LINE) / 2
					for _, line in item.lines do
						g:text(item.x, ty + LINE / 2, clip(line, room), {
							size = "sm",
							weight = 500,
							color = item.color or "text",
							align = "center",
							baseline = "middle",
						})
						ty += LINE
					end
					for _, line in item.notes do
						g:text(item.x, ty + NOTE_LINE / 2, clip(line, math.floor(room * CHAR / CHAR_XS)), {
							size = "xs",
							color = "muted",
							align = "center",
							baseline = "middle",
						})
						ty += NOTE_LINE
					end
				end
			end
		end
		-- Arrows that carry the same word to the same box say it once.
		local said = {}
		local taken = {}
		local function free(x0, x1, y)
			for _, t in taken do
				if x0 < t[2] and x1 > t[1] and math.abs(y - t[3]) < NOTE_LINE - 2 then
					return false
				end
			end
			return x0 >= 0 and x1 <= w
		end
		for _, label in labels do
			local text, x, ly, pitch, where = label[1], label[2], label[3], label[4], label[6]
			said[where] = said[where] or {}
			if not said[where][text] then
				said[where][text] = true
				local room = math.max(math.floor((pitch - 16) / CHAR_XS), 4)
				text = clip(text, room)
				local span = 8 + cells(text) * CHAR_XS
				local right = if label[5] then x + span <= w else x - span < 0
				if phone_text then
					local function clear(side, y)
						return free(if side then x + 8 else x - span, if side then x + span else x - 8, y)
					end
					for _, try in { { right, 0 }, { not right, 0 }, { right, -NOTE_LINE }, { not right, -NOTE_LINE } } do
						if clear(try[1], ly + try[2]) then
							right, ly = try[1], ly + try[2]
							break
						end
					end
					table.insert(taken, { if right then x + 8 else x - span, if right then x + span else x - 8, ly })
				end
				g:text(if right then x + 8 else x - 8, ly, text, {
					size = "xs",
					color = "muted",
					align = if right then "start" else "end",
					baseline = "middle",
				})
			end
		end
		if more > 0 then
			g:text(w / 2, total - MORE / 2, `+{more} more`, {
				size = "xs",
				color = "muted",
				align = "center",
				baseline = "middle",
			})
		end
	end

	return ui.canvas {
		height = total,
		draw = draw,
		width = props.width,
		grow = props.grow,
		key = props.key,
	}
end

if not phone_text then
	return lay_out
end

-- A phone's text changes size while the script runs, and the script may hold a diagram it made
-- before that: each is laid out again in place.
local made = setmetatable({}, { __mode = "k" })
return function(props)
	local node = lay_out(props)
	made[node] = props
	return node
end, function(text)
	size(text)
	for node, props in made do
		pcall(function()
			for key, value in lay_out(props) do
				node[key] = value
			end
		end)
	end
end
