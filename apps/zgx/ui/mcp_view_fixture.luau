ui.theme.strict("warn")
local ds = require("@ds")
ds.setup()
local palettes = require("@ds/palettes")
local McpView = require("@ds/mcp_view").McpView

local sample = ui.state("test_mcp_sample", "all")
local theme = ui.state("test_mcp_theme", "dark")

ui.effect(function()
	ui.theme.follow_system(false)
	ui.theme.current:set(if theme:get() == "light" then palettes.scheme.light else palettes.scheme.dark)
end)

local CAP = [==[{"access":"full-access","depth":0,"features":{"appOwnedSubagents":true,"asyncPolling":true,"cancellation":true,"maxDepth":2,"maxRunningChildren":16},"guidance":"Pick the cheapest model whose note says it is enough, and change effort before changing model. A small model only where a mistake is cheap to spot (search, reading logs, summaries); code edits and judgment calls go to a capable model.","harnesses":[{"harness":"claude-code","name":"Claude Code","canRunChildTask":true,"models":["claude-fable-5-2","claude-fable-5-1","claude-fable-5","claude-opus-5-5"],"omittedModels":9,"quota":{"exhausted":false,"usedFraction":0.52},"reasoningLevels":["low","medium","high","xhigh","max"]},{"harness":"codex","name":"Codex","canRunChildTask":true,"models":["gpt-6.2-sol","gpt-6.3-astra","gpt-6.2-astra","gpt-6.1-terra"],"omittedModels":5,"quota":null,"reasoningLevels":["minimal","low","medium","high","xhigh","max","ultra","persistent"]},{"harness":"cursor","name":"Cursor","canRunChildTask":false,"models":[],"omittedModels":0,"quota":null,"reasoningLevels":[]},{"harness":"antigravity","name":"Antigravity","canRunChildTask":true,"models":["gemini-4-neon","claude-opus-5-5"],"quota":{"claude & gpt":"week spent, resets in 1d09h","gemini":"session 0%, resets in 5h00m; week 99%, resets in 4d21h"},"reasoningLevels":[]},{"harness":"devin","name":"Devin","canRunChildTask":true,"models":["adaptive","fusion","swe-2-1-medium","swe-2-1"],"omittedModels":70,"quota":{"exhausted":false,"usedFraction":0},"reasoningLevels":[]}],"inheritedHarness":"claude-code","inheritedModel":"claude-opus-5-5","inheritedReasoning":"high","profiles":[]}]==]

local THIRTY: { string } = {}
for i = 1, 30 do
	table.insert(THIRTY, '{"n": ' .. i .. ', "label": "item ' .. i .. '"}')
end

local LONG = string.rep("The quick brown fox jumps over the lazy dog. ", 8)

local NESTED = '{"repository": {"name": "shop", "owner": {"login": "acme", "type": "Organization", "plan": {"name": "team", "seats": 12}}, "private": false, "stars": 1250, "archived": null}, "description": "'
	.. LONG
	.. '", "items": ['
	.. table.concat(THIRTY, ", ")
	.. '], "empty": {}, "none": []}'

local PROSE = "#### Ship the shop · Checkout\n- Cart (3 items) · Total 10.50\n- Button \"Place order\" e14\n- Link \"Edit address\" e9"

local CODE = "fn main() {\n    let total = cart.items().map(|i| i.price).sum::<u32>();\n    println!(\"{total}\");\n}\n"

local ROWS: { string } = {}
for i = 1, 200 do
	table.insert(ROWS, '{"id": ' .. i .. "}")
end
local BIG = "[" .. table.concat(ROWS, ", ") .. "]"

local TRIMMED = '{"rows": [{"id": 1, "name": "alpha"}, {"id": 2, "name": "beta"}, {"id": 3, "na'

local SAMPLES = {
	{ id = "capabilities", server = "zeron", tool = "orchestrator_capabilities", text = CAP },
	{
		id = "nested",
		server = "github",
		tool = "search_repositories",
		text = NESTED,
		input = { query = "cart total", per_page = 30, filters = { labels = { "bug", "p1" }, state = "open" } },
	},
	{ id = "prose", server = "yab-browser", tool = "open", text = PROSE, input = { url = "https://example.com/shop/checkout", newTab = true } },
	{ id = "code", server = "files", tool = "read", text = CODE, input = { path = "src/main.rs" } },
	{ id = "big", server = "db", tool = "list", text = BIG },
	{ id = "trimmed", server = "db", tool = "query", text = TRIMMED, trimmed = true, input = { sql = "select id, name from rows" } },
	{ id = "empty", server = "github", tool = "create_issue", text = "", input = { repo = "acme/shop", title = "Cart total rounds down" } },
}

local function box(s: any): Node
	return ui.column {
		class = `sample-{s.id}`,
		w_full = true,
		gap = "$space.1",
		ui.text { `{s.server}.{s.tool}`, literal = true, text_size = "$font.size.xs", color = "$text.tertiary" },
		ui.column {
			w_full = true,
			rounded = "$radius.lg",
			bg = "$zeron.prose.code.bg",
			border = 1,
			border_color = "$zeron.prose.code.edge",
			overflow = "hidden",
			McpView {
				server = function(): string
					return s.server
				end,
				tool = function(): string
					return s.tool
				end,
				text = function(): string
					return s.text
				end,
				input = function(): any?
					return s.input
				end,
				trimmed = function(): boolean
					return s.trimmed == true
				end,
			},
		},
	}
end

return ui.scroll {
	w_full = true,
	h_full = true,
	ui.column {
		w_full = true,
		p = "$space.4",
		gap = "$space.4",
		ui.presence(function(): string
			return sample:get()
		end, function(which: string): Node
			local shown: { Node } = {}
			for _, s in SAMPLES do
				if which == "all" or which == s.id then
					table.insert(shown, box(s))
				end
			end
			return ui.column { w_full = true, gap = "$space.4", shown }
		end),
	},
}
