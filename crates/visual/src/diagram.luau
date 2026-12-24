-- ui.diagram lowers to a canvas, whose height is fixed before its width is known: ranks and
-- wrapped labels are settled here for the narrowest reply column, and the draw only spreads
-- each rank across the width it gets.
local ui, phone_text = ...

local WIDE, MAX_HEIGHT = 706, 720
local PAD_X, PAD_Y = 12, 8
local TEXT, MORE, CHAR, CHAR_XS, LINE, NOTE_LINE, NARROW, MIN_CELLS, MIN_GAP
local function size(text)
	TEXT, MORE = text, 22 * text
	CHAR, CHAR_XS = 6.6 * text, 5.9 * text
	LINE, NOTE_LINE = 18 * text, 16 * text
	NARROW, MIN_CELLS, MIN_GAP = if text > 1 then 300 else 320, if text > 1 then 5 else 10, 20 * text
end
size(phone_text or 1)
local COL_GAP, MAX_NODES, MAX_EDGES = 20, 40, 80
-- Boxes on two lines: between the lines, between two boxes of one line, and beside a box's words.
local STEP_GAP, STEP_COL, STEP_PAD = 12, 12, 8
-- What a box keeps free, both sides together, before its words break or end in "…".
local BESIDE = 4
local PROPS = { nodes = true, edges = true, width = true, grow = true, key = true }
local NODE = { "id", "label", "note", "color" }
local EDGE = { "from", "to", "label", "dashed" }

local function cells(text)
	local n = 0
	for _, c in utf8.codes(text) do
		if c >= 0x1100 and (c < 0x1E00 or c > 0x1FFF) then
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

local function wrap(text, limit, max_lines, longest)
	local lines, line, used = {}, "", 0
	local function flush()
		table.insert(lines, line)
		line, used = "", 0
	end
	for word in string.gmatch(text, "%S+") do
		while cells(word) > (longest or limit + 1) do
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
			edge.lines = { edge.label }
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

	-- Too many boxes for a phone's width stand on two lines, every other one lower: each has twice the
	-- room, and an arrow to or from the far line runs between two boxes of the near one.
	local function stepped(n, w)
		return (2 * w - STEP_COL * (n - 1)) / (n + 1)
	end
	for _, rank in ranks do
		local n = #rank.items
		local room = (NARROW + COL_GAP) / n - COL_GAP - 2 * PAD_X
		rank.steps = if phone_text and n > 2 and room < 10 * CHAR then 2 else 1
		rank.pad = if rank.steps == 2 then STEP_PAD else PAD_X
		if rank.steps == 2 then
			room = stepped(n, NARROW) - 2 * STEP_PAD
		end
		local least = if rank.steps == 2 then 5 else MIN_CELLS
		if not phone_text then
			-- A row too crowded for a narrow pane is settled for the full column: whole words, and no wider than its boxes.
			local word = MIN_CELLS
			for _, item in rank.items do
				for part in string.gmatch(item.label or "", "%S+") do
					word = math.max(word, cells(part))
				end
			end
			least = math.clamp(math.floor(((WIDE + COL_GAP) / n - COL_GAP - 2 * PAD_X) / CHAR), 5, math.min(word, 30))
		end
		rank.limit = math.clamp(math.floor(room / CHAR), least, 30)
		rank.longest = math.max(math.floor((room + 2 * rank.pad - BESIDE) / CHAR), rank.limit + 1)
		for i, item in rank.items do
			item.step = if rank.steps == 2 and i % 2 == 0 then 2 else 1
		end
	end
	local widest, least
	local function write(note_lines)
		widest, least = 0, 0
		for _, rank in ranks do
			local limit = rank.limit
			rank.heights, rank.widest = { 0, 0 }, 0
			for _, item in rank.items do
				if not item.pass then
					item.lines = wrap(item.label, limit, if rank.steps == 2 then 8 elseif note_lines > 2 then 4 else 3, rank.longest)
					item.notes = if item.note
						then wrap(item.note, math.floor(limit * CHAR / CHAR_XS), note_lines * rank.steps)
						else {}
					local w = 0
					for _, line in item.lines do
						w = math.max(w, cells(line) * CHAR)
					end
					for _, line in item.notes do
						w = math.max(w, cells(line) * CHAR_XS)
					end
					item.w = math.max(w + 2 * rank.pad, 56)
					rank.widest = math.max(rank.widest, item.w)
					rank.heights[item.step] = math.max(rank.heights[item.step], #item.lines * LINE + #item.notes * NOTE_LINE)
				end
			end
			widest = math.max(widest, rank.widest)
			least = math.max(least, if rank.steps == 2 then NARROW else #rank.items * (rank.widest + COL_GAP) - COL_GAP)
		end
	end
	write(4)

	-- What an arrow says may take two lines on a phone, and its gap grows by what that needs.
	local natural = if labelled then 44 * TEXT else 32
	local extra, at_end = {}, {}
	for _, edge in edges do
		if edge.label then
			local r = if edge.by_start then edge.a.rank else edge.b.rank - 1
			local beside = math.max(#ranks[r].items, #ranks[r + 1].items, 2)
			local limit = math.max(math.floor((NARROW / beside - 12) / CHAR_XS), 8)
			edge.lines = if phone_text then wrap(edge.label, limit, 2) else { edge.label }
			local tall = #edge.lines * NOTE_LINE
			if edge.by_start then
				edge.a.says = #edge.lines
				tall += 12
			else
				at_end[edge.b] = (at_end[edge.b] or natural * 0.42) + tall
				tall = at_end[edge.b]
			end
			extra[r] = math.max(extra[r] or 0, tall + 2 - natural)
		end
	end

	-- Taller than a canvas may be: tighten the gaps, the boxes, then the notes, then leave the last ranks
	-- out and say how many boxes that hides. A diagram in a reply's text has no second try.
	local gap, pad, count, more = natural, PAD_Y, #ranks, 0
	local function height()
		local text = 0
		for r = 1, count do
			local rank = ranks[r]
			text += rank.heights[1] + 2 * pad
			if rank.steps == 2 then
				text += rank.heights[2] + 2 * pad + STEP_GAP
			end
			text += if r < count then extra[r] or 0 else 0
		end
		return text + (count - 1) * gap + 2 + (if more > 0 then MORE else 0)
	end
	if height() > MAX_HEIGHT then
		extra = {}
	end
	if count > 1 and height() > MAX_HEIGHT then
		gap = MIN_GAP
		if height() > MAX_HEIGHT then
			pad = 4
			if height() > MAX_HEIGHT then
				write(2)
			end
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
	for r, rank in ranks do
		local first, second = rank.heights[1] + 2 * pad, rank.heights[2] + 2 * pad
		rank.top = y
		rank.h = first + (if rank.steps == 2 then second + STEP_GAP else 0)
		for _, item in rank.items do
			item.top = y + (if item.step == 2 then first + STEP_GAP else 0)
			item.h = if item.pass then rank.h elseif item.step == 2 then second else first
			if item.pass then
				item.top = y
			end
		end
		y += rank.h + gap + (extra[r] or 0)
	end
	local function under(item)
		return item.top + item.h
	end
	local function past(item)
		local rank = ranks[item.rank]
		return rank.top + rank.h
	end

	local line_color = ui.color("muted", 0.9)
	local function head(g, x, y, dy)
		g:polygon({ x - 4.5, y - dy * 7, x + 4.5, y - dy * 7, x, y }, { fill = "muted" })
	end
	local function draw(g, w)
		for _, rank in ranks do
			local n = #rank.items
			local most
			if rank.steps == 2 then
				most = math.min(stepped(n, w - 2), rank.widest)
				rank.pitch = math.min((w - 2 - most) / (n - 1), widest + 2 * COL_GAP)
			else
				rank.pitch = math.min((w - 2 + COL_GAP) / n, widest + 2 * COL_GAP)
				most = rank.pitch - COL_GAP
			end
			for i, item in rank.items do
				item.x = w / 2 + (i - (n + 1) / 2) * rank.pitch
				item.slot = i
				item.bw = if item.pass then 0 else math.min(most, item.w)
			end
		end
		-- What the words of an arrow keep clear of: { left, top, right, bottom } of every box, line and word.
		local taken, labels, by_box = {}, {}, {}
		local function say(edge, box, x, y, right)
			local list = by_box[box]
			if not list then
				list = {}
				by_box[box] = list
				table.insert(labels, list)
			end
			-- Arrows that carry the same word to the same box say it once.
			for _, other in list do
				if other.edge.label == edge.label then
					return
				end
			end
			table.insert(list, { edge = edge, x = x, y = y, right = right })
		end
		for _, edge in edges do
			local a, b = edge.a, edge.b
			local pts = { a.x, under(a) }
			local label_y
			local turns_right = edge.path[2].x > a.x + 0.5
			for i = 2, #edge.path do
				local p, q = edge.path[i - 1], edge.path[i]
				local from_y = past(p)
				local to_y = ranks[q.rank].top
				label_y = (from_y + to_y) / 2
				if math.abs(p.x - q.x) > 0.5 then
					local turn = from_y + gap * (0.3 + 0.12 * ((p.slot - 1) % 3))
					if p.says then
						turn = math.max(turn, math.min(from_y + p.says * NOTE_LINE + 3, to_y - 12))
					end
					table.insert(pts, p.x)
					table.insert(pts, turn)
					table.insert(pts, q.x)
					table.insert(pts, turn)
					label_y = (turn + to_y) / 2
				end
				table.insert(pts, q.x)
				table.insert(pts, if q.pass then under(q) else q.top)
			end
			g:polyline(pts, { color = line_color, dash = edge.dash })
			if edge.back then
				head(g, pts[1], pts[2], -1)
			else
				head(g, pts[#pts - 1], pts[#pts], 1)
			end
			if edge.label then
				if edge.by_start then
					say(edge, a, a.x, past(a) + 1 + NOTE_LINE / 2, not turns_right)
				else
					say(edge, b, b.x, label_y, not edge.back)
				end
			end
			for i = 1, #pts - 3, 2 do
				local x0, y0, x1, y1 = pts[i], pts[i + 1], pts[i + 2], pts[i + 3]
				table.insert(taken, { math.min(x0, x1), math.min(y0, y1), math.max(x0, x1), math.max(y0, y1) })
			end
		end
		for _, edge in loops do
			local n = edge.from
			local x, cy = n.x + n.bw / 2, n.top + n.h / 2
			local loop = { x, cy - 6, x + 12, cy - 6, x + 12, cy + 6, x + 7, cy + 6 }
			g:polyline(loop, { color = line_color, dash = edge.dash })
			g:polygon({ x + 7, cy + 1.5, x + 7, cy + 10.5, x, cy + 6 }, { fill = "muted" })
			if edge.label then
				say(edge, edge, x + 8, cy, true)
			end
		end
		for _, rank in ranks do
			for _, item in rank.items do
				if not item.pass then
					table.insert(taken, { item.x - item.bw / 2, item.top, item.x + item.bw / 2, item.top + item.h })
					g:rect(item.x - item.bw / 2, item.top, item.bw, item.h, {
						stroke = ui.color(item.color or "muted", 0.6),
						fill = if item.color then ui.color(item.color, 0.1) else nil,
						radius = 8,
					})
					local room = math.max(math.floor((item.bw - BESIDE) / CHAR), 3)
					local ty = item.top + (item.h - #item.lines * LINE - #item.notes * NOTE_LINE) / 2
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
		-- How far words this tall can run from an arrow at x before they meet something.
		local function reach(x, right, y, tall)
			local room = if right then w - x else x
			for _, t in taken do
				if t[2] < y + tall / 2 and t[4] > y - tall / 2 then
					if right and t[3] > x + 2 then
						room = math.min(room, t[1] - x)
					elseif not right and t[1] < x - 2 then
						room = math.min(room, x - t[3])
					end
				end
			end
			return room - 12
		end
		local function place(label, off)
			local text, best = label.edge.label, nil
			for count = 1, 2 do
				local tall = count * NOTE_LINE - 4 * TEXT
				for _, step in { 0, -0.5, 0.5, -1, 1 } do
					local y = label.y + (off + step) * NOTE_LINE
					for _, right in { label.right, not label.right } do
						local limit = math.floor(reach(label.x, right, y, tall) / CHAR_XS)
						if limit >= 4 or not best then
							local lines, shown, wide = { clip(text, math.max(limit, 4)) }, 0, 0
							if count == 2 then
								lines = wrap(text, limit, 2)
							end
							for _, line in lines do
								shown += cells(line)
								wide = math.max(wide, cells(line) * CHAR_XS)
							end
							local fits = limit >= 4 and table.concat(lines, " ") == text
							if fits or not best or shown > best.shown then
								best = { lines = lines, right = right, y = y, tall = tall, wide = wide, shown = shown, fits = fits }
							end
							if fits then
								return best
							end
						end
					end
				end
			end
			return best
		end
		-- Words by one arrow's end stand beside it, and one under another where a side is too narrow.
		local function put(list, stacked)
			local held, off = #taken, 0
			for _, label in list do
				off -= #label.edge.lines / 2
			end
			for _, label in list do
				local own = #label.edge.lines / 2
				off += own
				local at = place(label, if stacked then off else 0)
				off += own
				if #list > 1 and not stacked and not (at.fits and at.y == label.y) then
					for i = #taken, held + 1, -1 do
						taken[i] = nil
					end
					return put(list, true)
				end
				label.at = at
				local far = label.x + (if at.right then 1 else -1) * (8 + at.wide)
				table.insert(taken, { math.min(label.x, far), at.y - at.tall / 2, math.max(label.x, far), at.y + at.tall / 2 })
			end
		end
		for _, list in labels do
			put(list, false)
			for _, label in list do
				local at = label.at
				for i, line in at.lines do
					g:text(
						label.x + (if at.right then 8 else -8),
						at.y + (i - (#at.lines + 1) / 2) * NOTE_LINE,
						line,
						{
							size = "xs",
							color = "muted",
							align = if at.right then "start" else "end",
							baseline = "middle",
						}
					)
				end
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
		least = math.min(least, NARROW),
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
