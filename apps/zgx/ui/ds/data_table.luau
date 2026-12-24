local look = require("@self/look")
local Fit = require("@self/visual_fit")

export type Column = { label: string?, align: ("start" | "center" | "end")?, w: number? }
export type Props = {
	columns: { Column },
	rows: number,
	count: number?,
	cell: (row: number, column: number) -> Node,
	hover: boolean?,
	label: string?,
	-- The narrowest each column's words read in: with less room than that, each row stands as a record.
	least: (() -> { number })?,
}

local JUSTIFY = { start = "start", center = "center", ["end"] = "end" }

return function(props: Props): Node
	local columns = props.columns
	local count = math.max(props.count or 0, #columns)
	local hover = props.hover ~= false
	local space = ui.theme.get("space.3")
	local pad = if type(space) == "number" then space else 12
	local least = props.least and ui.computed(props.least)
	local cell_pad = pad
	local function side(): any
		return if cell_pad == pad then "$space.3" else ui.raw(cell_pad, "its padding where the columns are pressed for room")
	end
	local function cell(c: number, content: Node): Node
		local col = columns[c] or {}
		local around = 2 * cell_pad
		return ui.row {
			min_w = if least
				then function(): number
					return (least:get()[c] or 0) + around
				end
				else 0,
			grow = if col.w then 0 else 1,
			basis = if col.w then nil else 0,
			shrink = if col.w then 0 else 1,
			w = if col.w then ui.raw(col.w, "the column's width, as the data asks") else nil,
			px = side(),
			py = "$space.2",
			items = "start",
			justify = JUSTIFY[col.align or "start"],
			overflow = "hidden",
			content,
		}
	end
	local labelled = false
	for _, col in columns do
		if col.label and col.label ~= "" then
			labelled = true
		end
	end
	local function head_text(c: number, line: string): Node
		return ui.text {
			(columns[c] or {}).label or "",
			literal = true,
			wrap = true,
			min_w = 0,
			text_size = "$zeron.visual.text.sm.size",
			line_height = line,
			weight = "$font.weight.medium",
			color = "$text.secondary",
		}
	end
	local function rows(): { Node }
		local out: { Node } = {}
		if labelled then
			local head: { Node } = {}
			for c = 1, count do
				table.insert(head, cell(c, head_text(c, "$zeron.visual.text.sm.line")))
			end
			table.insert(out, ui.row { class = "data-table-head", w_full = true, head })
		end
		for r = 1, props.rows do
			if r > 1 or labelled then
				table.insert(out, ui.div {
					h = 1,
					shrink = 0,
					mx = side(),
					bg = if r == 1 then "$border" else "$border.subtle",
				})
			end
			local cells: { Node } = {}
			for c = 1, count do
				table.insert(cells, cell(c, props.cell(r, c)))
			end
			table.insert(out, ui.row {
				class = "data-table-row",
				w_full = true,
				rounded = "$radius.md",
				hover = if hover then { bg = "$hover" } else nil,
				cells,
			})
		end
		return out
	end
	local function records(): { Node }
		local out: { Node } = {}
		local label_w = 0
		for c = 2, count do
			local size = ui.theme.get("zeron.visual.text.sm.size")
			local w = ui.measure_text((columns[c] or {}).label or "", { size = if type(size) == "number" then size else 12, weight = 500, font = look.interface_family() }).w
			label_w = math.max(label_w, math.ceil(w) + 1)
		end
		for r = 1, props.rows do
			if r > 1 then
				table.insert(out, ui.div { h = 1, shrink = 0, mx = "$space.3", bg = "$border.subtle" })
			end
			local lines: { Node } = {}
			for c = 2, count do
				table.insert(lines, ui.row {
					w_full = true,
					min_w = 0,
					gap = "$space.3",
					items = "start",
					if labelled
						then ui.div { w = ui.raw(label_w, "the widest label's"), max_w = "40%", shrink = 0, head_text(c, "$zeron.visual.text.body.line") }
						else nil,
					ui.row { grow = 1, basis = 0, min_w = 0, props.cell(r, c) },
				})
			end
			table.insert(out, ui.column {
				class = "data-table-record",
				w_full = true,
				px = "$space.3",
				py = "$space.2",
				gap = "$zeron.space.hair",
				props.cell(r, 1),
				lines,
			})
		end
		return out
	end
	if least then
		local box = ui.ref()
		local edge = pad - Fit.TIGHT
		local all = ui.computed(function(): number
			local sum = 0
			for _, w in least:get() do
				sum += w
			end
			return sum
		end)
		return ui.column {
			ref = box,
			class = "data-table",
			role = "group",
			label = props.label,
			mx = ui.raw(-pad, "a cell's padding: the first column's text on the words' edge"),
			self = "stretch",
			ui.presence(function(): string
				local w = box.width or 0
				if w <= 0 or w >= all:get() + 2 * pad * count then
					return "rows"
				end
				return if count > 2 and w - 2 * edge < all:get() + 2 * Fit.TIGHT * count then "records" else "tight"
			end, function(key: string): Node
				cell_pad = if key == "tight" then Fit.TIGHT else pad
				return ui.column {
					w_full = true,
					min_w = 0,
					px = if key == "tight" then ui.raw(edge, "its words on the edge of those around it") else nil,
					if key == "records" then records() else rows(),
				}
			end, { w_full = true, min_w = 0 }),
		}
	end
	return ui.column {
		class = "data-table",
		role = "group",
		label = props.label,
		mx = ui.raw(-pad, "a cell's padding: the first column's text on the words' edge"),
		self = "stretch",
		rows(),
	}
end
