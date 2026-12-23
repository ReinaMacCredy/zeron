local locale = require("@self/locale")
local Icon = require("@self/icon")
local Tabs = require("@self/tabs")
local Markdown = require("@self/markdown")
local FadeText = require("@self/fade_text")
local DataTable = require("@self/data_table")
local Progress = require("@self/progress")
local motion = require("@self/motion")
local control = require("@self/control")

local M = {}

-- tool_detail's command box: 14 lines of 19 plus its padding. Not required from there, which requires this.
local OUT_LINE = 19
local MAX_OUTPUT_HEIGHT = 14 * OUT_LINE + 20
local ROW = 20
local INDENT = 16
local CHEVRON = 12
local OPEN_DEPTH = 2
local STRING_CHARS = 120
local PAGE = 50
local KEY_MIN_W = 88

export type Json =
	{ t: "obj", keys: { string }, vals: { Json } }
	| { t: "arr", vals: { Json } }
	| { t: "str", v: string }
	| { t: "num", v: string }
	| { t: "bool", v: boolean }
	| { t: "null" }

export type Props = {
	server: () -> string,
	tool: () -> string,
	text: () -> string,
	input: () -> any?,
	trimmed: () -> boolean,
}

local ESCAPES: { [string]: string } = { b = "\b", f = "\f", n = "\n", r = "\r", t = "\t" }

-- ui.json.decode drops nulls and key order, so it only vouches that the text is JSON; this reads it in order.
local function read(s: string): Json
	local i = 1
	local function skip()
		i = string.find(s, "[^ \t\r\n]", i) or #s + 1
	end
	local function str(): string
		local out: { string } = {}
		local j = i + 1
		while true do
			local at = string.find(s, '["\\]', j) :: number
			table.insert(out, string.sub(s, j, at - 1))
			if string.sub(s, at, at) == '"' then
				i = at + 1
				return table.concat(out)
			end
			local c = string.sub(s, at + 1, at + 1)
			if c == "u" then
				local cp = tonumber(string.sub(s, at + 2, at + 5), 16) or 0xFFFD
				j = at + 6
				if cp >= 0xD800 and cp <= 0xDBFF and string.sub(s, j, j + 1) == "\\u" then
					local lo = tonumber(string.sub(s, j + 2, j + 5), 16) or 0
					if lo >= 0xDC00 and lo <= 0xDFFF then
						cp = 0x10000 + (cp - 0xD800) * 0x400 + (lo - 0xDC00)
						j += 6
					end
				end
				if cp >= 0xD800 and cp <= 0xDFFF then
					cp = 0xFFFD
				end
				table.insert(out, utf8.char(cp))
			else
				table.insert(out, ESCAPES[c] or c)
				j = at + 2
			end
		end
	end
	local function value(): Json
		skip()
		local c = string.sub(s, i, i)
		if c == "{" or c == "[" then
			local obj = c == "{"
			local close = if obj then "}" else "]"
			local keys: { string } = {}
			local vals: { Json } = {}
			local at: { [string]: number } = {}
			i += 1
			skip()
			if string.sub(s, i, i) == close then
				i += 1
			else
				while true do
					local key: string? = nil
					if obj then
						skip()
						key = str()
						skip()
						i += 1
					end
					local v = value()
					local seen = if key then at[key] else nil
					if seen then
						vals[seen] = v
					else
						table.insert(vals, v)
						if key then
							table.insert(keys, key)
							at[key] = #vals
						end
					end
					skip()
					local d = string.sub(s, i, i)
					i += 1
					if d == close then
						break
					end
				end
			end
			return if obj then { t = "obj", keys = keys, vals = vals } else { t = "arr", vals = vals }
		elseif c == '"' then
			return { t = "str", v = str() }
		elseif c == "t" then
			i += 4
			return { t = "bool", v = true }
		elseif c == "f" then
			i += 5
			return { t = "bool", v = false }
		elseif c == "n" then
			i += 4
			return { t = "null" }
		end
		local _, last = string.find(s, "^[%-%+%.%deE]+", i)
		local raw = string.sub(s, i, last or i)
		i = (last or i) + 1
		return { t = "num", v = raw }
	end
	return value()
end

function M.parse(text: string): Json?
	local first = string.match(text, "^%s*(.)")
	if first ~= "{" and first ~= "[" then
		return nil
	end
	local ok, decoded = pcall(ui.json.decode, text)
	if not ok or type(decoded) ~= "table" then
		return nil
	end
	return read(text)
end

local function field(o: Json?, key: string): Json?
	if o and o.t == "obj" then
		for i, k in o.keys do
			if k == key then
				return o.vals[i]
			end
		end
	end
	return nil
end

local function str_of(v: Json?): string?
	return if v and v.t == "str" then v.v else nil
end

local function num_of(v: Json?): number?
	return if v and v.t == "num" then tonumber(v.v) else nil
end

local function strings_of(v: Json?): { string }
	local out: { string } = {}
	if v and v.t == "arr" then
		for _, x in v.vals do
			if x.t == "str" then
				table.insert(out, x.v)
			end
		end
	end
	return out
end

local function is_capabilities(server: string, tool: string, root: Json?): boolean
	local h = field(root, "harnesses")
	return server == "zeron" and tool == "orchestrator_capabilities" and h ~= nil and h.t == "arr"
end

function M.reads_like_prose(text: string): boolean
	local first = string.match(text, "^%s*(.)")
	if first == "{" or first == "[" or first == "<" then
		return false
	end
	local _, code = string.gsub(text, "[{};=<>\\$]", "")
	return code * 25 < #text
end

local function one_line(s: string): string
	return (string.gsub(s, "[\r\n\t]", { ["\r"] = "\\r", ["\n"] = "\\n", ["\t"] = "\\t" }))
end

local function clip(s: string, chars: number): (string, boolean)
	local n = utf8.len(s)
	if n == nil or n <= chars then
		return s, false
	end
	local at = utf8.offset(s, chars + 1) or #s + 1
	return string.sub(s, 1, at - 1) .. "…", true
end

local function divider(): Node
	return ui.div { w_full = true, h = 1, bg = "$border.subtle", shrink = 0 }
end

local function mono(text: any, color: string, props: { [string]: any }?): Node
	local node: { [any]: any } = {
		text,
		literal = true,
		font = "$font.mono",
		text_size = "$font.size.sm",
		line_height = ui.raw(ROW, "a tree row's mono line"),
		color = color,
	}
	for k, v in props or {} do
		node[k] = v
	end
	return ui.text(node)
end

local function key_label(key: string?): Node?
	if key == nil then
		return nil
	end
	return ui.rich {
		shrink = 0,
		font = "$font.mono",
		text_size = "$font.size.sm",
		line_height = ui.raw(ROW, "a tree row's mono line"),
		literal = true,
		ui.span { key, color = "$zeron.syntax.property", literal = true },
		ui.span { ":", color = "$zeron.syntax.punctuation", literal = true },
	}
end

local function count_of(v: Json): string
	local n = #(v :: any).vals
	return if v.t == "obj" then "{" .. n .. "}" else "[" .. n .. "]"
end

type Item = { path: string, key: string?, value: Json, depth: number }

local function children(v: Json, path: string, depth: number): { Item }
	local out: { Item } = {}
	local vals = (v :: any).vals :: { Json }
	for i, x in vals do
		local key = if v.t == "obj" then (v :: any).keys[i] else tostring(i - 1)
		local seg = string.gsub(string.gsub(key, "~", "~0"), "/", "~1")
		table.insert(out, { path = `{path}/{seg}`, key = key, value = x, depth = depth })
	end
	return out
end

type Opened = State<{ [string]: boolean }>

local Leaf = ui.component(function(props: { item: Item }): Node
	local item = props.item
	local v = item.value
	local body: Node
	if v.t == "str" then
		local whole = one_line(v.v)
		local short, cut = clip(whole, STRING_CHARS)
		if cut then
			local all = ui.use_state(false)
			body = ui.button {
				label = function(): string
					return if all:get() then locale.s("ds.mcp_view.show_less") else locale.s("ds.mcp_view.show_all")
				end,
				class = "mcp-tree-more",
				grow = 1,
				min_w = 0,
				p = 0,
				items = "start",
				justify = "start",
				rounded = "$radius.sm",
				bg = "#00000000",
				hover = { bg = "$hover" },
				focus = control.ring,
				cursor = "pointer",
				on_click = function()
					all:set(not all:peek())
				end,
				ui.presence(function(): string
					return if all:get() then "all" else "short"
				end, function(mode: string): Node
					if mode == "all" then
						return mono(`"{whole}"`, "$zeron.syntax.string", { wrap = true, grow = 1, min_w = 0 })
					end
					return mono(`"{short}"`, "$zeron.syntax.string", { truncate = true, grow = 1, min_w = 0 })
				end),
			}
		else
			body = FadeText {
				`"{whole}"`,
				grow = 1,
				font = "$font.mono",
				text_size = "$font.size.sm",
				line_height = ui.raw(ROW, "a tree row's mono line"),
				color = "$zeron.syntax.string",
			}
		end
	else
		local text, color
		if v.t == "num" then
			text, color = v.v, "$zeron.syntax.number"
		elseif v.t == "bool" then
			text, color = tostring(v.v), "$zeron.syntax.keyword"
		elseif v.t == "null" then
			text, color = "null", "$zeron.syntax.comment"
		else
			text, color = if v.t == "obj" then "{}" else "[]", "$zeron.syntax.punctuation"
		end
		body = mono(text, color, { shrink = 0 })
	end
	return ui.row {
		class = "mcp-tree-leaf",
		w_full = true,
		min_h = ROW,
		px = "$zeron.space.tight",
		gap = "$zeron.space.tight",
		items = "start",
		ui.div { w = CHEVRON, h = ROW, shrink = 0 },
		key_label(item.key),
		body,
	}
end)

local Branch: (props: { item: Item, opened: Opened }) -> Node

-- Past a page, rows come a page at a time: ui.each builds every row it is given.
local Rows = ui.component(function(props: { items: { Item }, opened: Opened }): Node
	local items, opened = props.items, props.opened
	local limit = ui.use_state(PAGE)
	return ui.column {
		w_full = true,
		ui.presence(function(): number
			return math.min(limit:get(), #items)
		end, function(n: number): Node
			return ui.column {
				w_full = true,
				ui.each(if n < #items then table.move(items, 1, n, 1, {}) else items, function(item: Item): Node
					local v = item.value
					if (v.t == "obj" or v.t == "arr") and #(v :: any).vals > 0 then
						return Branch { item = item, opened = opened }
					end
					return Leaf { item = item }
				end, {
					key = function(item: Item): string
						return item.path
					end,
				}),
			}
		end),
		ui.show(function(): boolean
			return #items > limit:get()
		end, function(): Node
			local function label(): string
				local rest = #items - limit:get()
				return locale.s("ds.mcp_view.more_items", { n = math.min(PAGE, rest), rest = rest })
			end
			return ui.button {
				label = label,
				class = "mcp-tree-rest",
				h = ROW,
				px = "$zeron.space.tight",
				items = "center",
				self = "start",
				rounded = "$radius.sm",
				bg = "#00000000",
				color = "$text.secondary",
				hover = { bg = "$hover", color = "$text.primary" },
				focus = control.ring,
				cursor = "pointer",
				selectable = false,
				on_click = function()
					limit:set(limit:peek() + PAGE)
				end,
				ui.text { label, text_size = "$font.size.xs", weight = "$font.weight.medium" },
			}
		end),
	}
end)

local function rows(items: { Item }, opened: Opened): Node
	return Rows { items = items, opened = opened }
end

Branch = ui.component(function(props: { item: Item, opened: Opened }): Node
	local item, opened = props.item, props.opened
	local open = ui.computed(function(): boolean
		local set = opened:get()[item.path]
		if set == nil then
			return item.depth <= OPEN_DEPTH and #(item.value :: any).vals <= PAGE
		end
		return set
	end)
	return ui.column {
		w_full = true,
		ui.button {
			label = item.key or "",
			expanded = function(): boolean
				return open:get()
			end,
			class = "mcp-tree-node",
			w_full = true,
			h = ROW,
			px = "$zeron.space.tight",
			gap = "$zeron.space.tight",
			items = "center",
			rounded = "$radius.sm",
			bg = "#00000000",
			hover = { bg = "$hover" },
			active = { bg = "$pressed" },
			focus = control.ring,
			cursor = "pointer",
			selectable = false,
			on_click = function()
				opened:set_key(item.path, not open:peek())
			end,
			ui.div {
				w = CHEVRON,
				h = CHEVRON,
				shrink = 0,
				items = "center",
				justify = "center",
				color = "$text.tertiary",
				rotate = motion.spring(open, { from = 0, to = 90, stiffness = 380, damping = 30 }),
				Icon { name = "alt-arrow-right", size = 12 },
			},
			key_label(item.key),
			ui.show(function(): boolean
				return not open:get()
			end, function(): Node
				return mono(count_of(item.value), "$text.tertiary", { class = "mcp-tree-count", shrink = 0 })
			end),
		},
		ui.show(function(): boolean
			return open:get()
		end, function(): Node
			return ui.column {
				w_full = true,
				pl = ui.raw(INDENT, "one level of the tree"),
				rows(children(item.value, item.path, item.depth + 1), opened),
			}
		end),
	}
end)

local Tree = ui.component(function(props: { root: Json }): Node
	local opened: Opened = ui.use_state({} :: { [string]: boolean })
	local root = props.root
	local items = if (root.t == "obj" or root.t == "arr") and #(root :: any).vals > 0
		then children(root, "$", 1)
		else { { path = "$", key = nil, value = root, depth = 1 } :: Item }
	return ui.column {
		class = "mcp-tree",
		w_full = true,
		px = "$space.2",
		py = "$zeron.space.snug",
		rows(items, opened),
	}
end)

local function fact(label: string, value: string): Node
	return ui.row {
		gap = "$zeron.space.tight",
		items = "baseline",
		shrink = 0,
		ui.text { locale.t(label), text_size = "$font.size.xs", color = "$text.secondary" },
		ui.text { value, literal = true, text_size = "$font.size.xs", weight = "$font.weight.medium", color = "$text.primary" },
	}
end

local function capabilities(root: Json): Node
	local harnesses = (field(root, "harnesses") :: any).vals :: { Json }
	local features = field(root, "features")
	local inherited: { string } = {}
	for _, k in { "inheritedHarness", "inheritedModel", "inheritedReasoning" } do
		local s = str_of(field(root, k))
		if s and s ~= "" then
			table.insert(inherited, s)
		end
	end
	local facts: { Node } = {}
	if #inherited > 0 then
		table.insert(facts, fact("ds.mcp_view.inherits", table.concat(inherited, " · ")))
	end
	local access = str_of(field(root, "access"))
	if access then
		table.insert(facts, fact("ds.mcp_view.access", access))
	end
	local children_max, depth_max = num_of(field(features, "maxRunningChildren")), num_of(field(features, "maxDepth"))
	if children_max and depth_max then
		table.insert(
			facts,
			fact("ds.mcp_view.limits", locale.s("ds.mcp_view.limits_value", { children = children_max, depth = depth_max }))
		)
	end
	local function cell(r: number, c: number): Node
		local h = harnesses[r]
		if c == 1 then
			local runs = field(h, "canRunChildTask")
			local name = str_of(field(h, "name")) or str_of(field(h, "harness")) or ""
			return ui.row {
				class = "mcp-harness",
				gap = "$space.2",
				items = "center",
				min_w = 0,
				ui.div {
					w = 7,
					h = 7,
					shrink = 0,
					rounded = "$radius.full",
					bg = if runs and runs.t == "bool" and runs.v then "$success" else "$text.tertiary",
				},
				FadeText { name, grow = 1, text_size = "$font.size.sm", color = "$text.primary" },
			}
		elseif c == 2 then
			local models = strings_of(field(h, "models"))
			local more = math.max(#models - 1, 0) + math.max(num_of(field(h, "omittedModels")) or 0, 0)
			if #models == 0 then
				return ui.text { locale.t("ds.mcp_view.none"), text_size = "$font.size.sm", color = "$text.tertiary" }
			end
			return ui.row {
				gap = "$zeron.space.tight",
				items = "baseline",
				min_w = 0,
				FadeText { models[1], shrink = 1, font = "$font.mono", text_size = "$font.size.sm", color = "$text.primary" },
				if more > 0
					then ui.text {
						locale.t("ds.mcp_view.more", { n = more }),
						shrink = 0,
						text_size = "$font.size.xs",
						tabular = true,
						color = "$text.tertiary",
					}
					else nil,
			}
		elseif c == 3 then
			local quota = field(h, "quota")
			local used = num_of(field(quota, "usedFraction"))
			if used == nil and quota and quota.t == "obj" and #quota.keys > 0 then
				local lines: { Node } = {}
				for i, group in quota.keys do
					local line = str_of(quota.vals[i])
					if line then
						table.insert(
							lines,
							ui.text {
								if #quota.keys > 1 then `{group}: {line}` else line,
								literal = true,
								wrap = true,
								min_w = 0,
								text_size = "$font.size.xs",
								tabular = true,
								color = "$text.secondary",
							}
						)
					end
				end
				return ui.column { min_w = 0, gap = "$zeron.space.tight", lines }
			end
			if used == nil then
				return ui.text { locale.t("ds.mcp_view.none"), text_size = "$font.size.sm", color = "$text.tertiary" }
			end
			local fraction = math.clamp(used, 0, 1)
			return ui.row {
				gap = "$space.2",
				items = "center",
				Progress.ProgressBar {
					value = function(): number
						return fraction
					end,
					size = "regular",
					w = 56,
				},
				ui.text {
					locale.t("ds.mcp_view.used", { n = math.round(fraction * 100) }),
					shrink = 0,
					text_size = "$font.size.xs",
					tabular = true,
					color = "$text.secondary",
				},
			}
		end
		return ui.text {
			table.concat(strings_of(field(h, "reasoningLevels")), " · "),
			literal = true,
			wrap = true,
			min_w = 0,
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		}
	end
	return ui.column {
		class = "mcp-capabilities",
		w_full = true,
		px = "$space.3",
		py = "$space.2",
		gap = "$space.2",
		if #facts > 0 then ui.row { w_full = true, wrap = true, gap_x = "$space.4", gap_y = "$zeron.space.tight", facts } else nil,
		DataTable {
			columns = {
				{ label = locale.s("ds.mcp_view.harness"), w = 128 },
				{ label = locale.s("ds.mcp_view.model") },
				{ label = locale.s("ds.mcp_view.quota"), w = 200 },
				{ label = locale.s("ds.mcp_view.effort") },
			},
			rows = #harnesses,
			cell = cell,
			hover = false,
		},
	}
end

local Bounded = ui.component(function(props: { content: Node }): Node
	local inner = ui.ref()
	return ui.scroll {
		w_full = true,
		h = function(): number
			return math.min(inner.height or 0, MAX_OUTPUT_HEIGHT)
		end,
		fade = { 14, 14 },
		fade_overflow = true,
		ui.column { ref = inner, w_full = true, props.content },
	}
end)

local function bounded(content: Node): Node
	return Bounded { content = content }
end

local CapabilitiesView = ui.component(function(props: { root: Json }): Node
	local tab = ui.use_state("summary")
	return ui.column {
		w_full = true,
		ui.row {
			class = "mcp-tabs",
			w_full = true,
			px = "$space.2",
			pt = "$space.2",
			Tabs {
				value = tab,
				options = {
					{ value = "summary", label = locale.t("ds.mcp_view.summary") },
					{ value = "json", label = locale.t("ds.mcp_view.json") },
				},
				look = "pill",
				size = "sm",
			},
		},
		ui.presence(function(): string
			return tab:get()
		end, function(which: string): Node
			if which == "json" then
				return bounded(Tree { root = props.root })
			end
			return bounded(capabilities(props.root))
		end),
	}
end)

local function text_view(text: string): Node
	if M.reads_like_prose(text) then
		return bounded(ui.column {
			class = "mcp-prose",
			provide = { code_hold = 8 },
			w_full = true,
			px = "$space.3",
			py = "$space.2",
			Markdown { text = text, small = true },
		})
	end
	return bounded(ui.scroll_x {
		w_full = true,
		fade_x = { 16, 32 },
		fade_overflow = true,
		ui.text {
			(string.gsub(text, "%s+$", "")),
			literal = true,
			class = "mcp-text",
			px = "$space.3",
			py = "$zeron.space.snug",
			font = "$font.mono",
			text_size = "$font.size.sm",
			line_height = ui.raw(OUT_LINE, "comfortable mono leading"),
			color = "$zeron.title",
		},
	})
end

local function scalar_text(v: any): string
	if type(v) == "string" then
		return one_line(v)
	elseif type(v) == "table" then
		local ok, s = pcall(ui.json.encode, v)
		return if ok then s else tostring(v)
	end
	return tostring(v)
end

local function input_table(input: { [any]: any }): Node
	local keys: { any } = {}
	for k in input do
		table.insert(keys, k)
	end
	table.sort(keys, function(a: any, b: any): boolean
		return tostring(a) < tostring(b)
	end)
	local rows: { Node } = {}
	for _, k in keys do
		table.insert(rows, ui.row {
			class = "mcp-input-row",
			w_full = true,
			gap = "$space.3",
			items = "baseline",
			FadeText {
				tostring(k),
				shrink = 0,
				min_w = ui.raw(KEY_MIN_W, "the input table's key column"),
				max_w = ui.raw(KEY_MIN_W * 2, "the input table's key column"),
				text_size = "$font.size.sm",
				line_height = ui.raw(OUT_LINE, "the input table's row"),
				color = "$text.secondary",
			},
			FadeText {
				scalar_text(input[k]),
				grow = 1,
				font = "$font.mono",
				text_size = "$font.size.sm",
				line_height = ui.raw(OUT_LINE, "the input table's row"),
				color = "$zeron.title",
			},
		})
	end
	return ui.column {
		class = "mcp-input",
		role = "group",
		label = locale.t("ds.mcp_view.input"),
		w_full = true,
		px = "$space.3",
		py = "$zeron.space.snug",
		rows,
	}
end

local parsed_text: string? = nil
local parsed_root: Json? = nil
local function parsed(text: string): Json?
	if text ~= parsed_text then
		parsed_text, parsed_root = text, M.parse(text)
	end
	return parsed_root
end

M.McpView = ui.component(function(props: Props): Node
	local has_input = ui.computed(function(): boolean
		local i = props.input()
		return type(i) == "table" and next(i) ~= nil
	end)
	local shape = ui.computed(function(): string
		local text = props.text()
		if string.match(text, "^%s*$") then
			return "none"
		end
		if props.trimmed() then
			return "text"
		end
		local root = parsed(text)
		if root == nil then
			return "text"
		end
		return if is_capabilities(props.server(), props.tool(), root) then "capabilities" else "tree"
	end)
	return ui.column {
		class = "mcp-view",
		w_full = true,
		min_w = 0,
		ui.presence(function(): string
			return if has_input:get() then ui.json.encode(props.input()) else ""
		end, function(key: string): Node
			if key == "" then
				return ui.div {}
			end
			return input_table(props.input() :: any)
		end),
		ui.show(function(): boolean
			return has_input:get() and shape:get() ~= "none"
		end, divider),
		ui.presence(function(): string
			return `{shape:get()}:{props.text()}`
		end, function(): Node
			local kind, text = shape:peek(), props.text()
			if kind == "none" then
				return ui.div {}
			elseif kind == "text" then
				return text_view(text)
			end
			local root = parsed(text) :: Json
			if kind == "capabilities" then
				return CapabilitiesView { root = root }
			end
			return bounded(Tree { root = root })
		end),
	}
end)

return M
