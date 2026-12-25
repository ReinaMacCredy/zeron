local RollText = require("@self/roll_text")
local Scene = require("@self/scene")
local status = require("@self/status")
local locale = require("@self/locale")

export type Props = {
	since: number | () -> number,
	seed: number?,
	sending: (() -> boolean)?,
	says: ((sending: boolean) -> string?)?,
	-- What the agent is at: the tool under way (its kind), "text" as it writes its reply, nil while it thinks.
	doing: (() -> string?)?,
	rate: (() -> number?)?,
	-- The turn's output so far ("1.2K"), read on the clock's tick: it adds no frame of its own.
	tokens: (() -> string?)?,
}

local SAYS: { [string]: string } = {
	starting = "ds.working.starting_cloud",
	waking = "ds.working.waking_cloud",
	consulting = "ds.working.consulting",
}

local WORDS = {
	"ds.working.words.zeroning",
	"ds.working.words.thinking",
	"ds.working.words.pondering",
	"ds.working.words.scheming",
	"ds.working.words.brewing",
	"ds.working.words.weaving",
	"ds.working.words.tinkering",
	"ds.working.words.musing",
	"ds.working.words.composing",
	"ds.working.words.sifting",
	"ds.working.words.untangling",
	"ds.working.words.distilling",
	"ds.working.words.sketching",
	"ds.working.words.plotting",
	"ds.working.words.riffing",
	"ds.working.words.combobulating",
	"ds.working.words.percolating",
	"ds.working.words.marinating",
	"ds.working.words.noodling",
	"ds.working.words.puzzling",
	"ds.working.words.conjuring",
}
local ROTATE = 7

-- The scene and the word of what it's at.
type Doing = { scene: Scene.Name, word: string? }
local THINKING: Doing = { scene = "thinking" }
local RUNNING: Doing = { scene = "building", word = "ds.working.doing.running" }
local READING: Doing = { scene = "analyzing", word = "ds.working.doing.reading" }
local SEARCHING: Doing = { scene = "searching", word = "ds.working.doing.searching" }
local EDITING: Doing = { scene = "writing", word = "ds.working.doing.editing" }
local DELEGATING: Doing = { scene = "planning", word = "ds.working.doing.delegating" }
local DOING: { [string]: Doing } = {
	text = { scene = "generating", word = "ds.working.doing.writing" },
	exec = RUNNING,
	git = RUNNING,
	cloud = RUNNING,
	script = RUNNING,
	read = READING,
	skill = READING,
	mcp = { scene = "analyzing", word = "ds.working.doing.calling" },
	search = SEARCHING,
	glob = SEARCHING,
	web = SEARCHING,
	edit = EDITING,
	write = EDITING,
	todo = { scene = "planning", word = "ds.working.doing.planning" },
	agent = DELEGATING,
	delegate = DELEGATING,
	thread = DELEGATING,
	wait = { scene = "thinking", word = "ds.working.doing.waiting" },
}
-- How long one stands at the least: calls of a few milliseconds would flick past.
local STAND_MS = 1000

return ui.component(function(props: Props): Node
	local now = ui.use_state(ui.now() / 1000)
	local shown = true
	ui.every(1000, function()
		if shown then
			now:set(ui.now() / 1000)
		end
	end)
	local seed = props.seed or 0
	local function since(): number
		local given: any = props.since
		if type(given) == "function" then
			local call: () -> number = given
			return call()
		end
		return given
	end
	local function sending(): boolean
		return props.sending ~= nil and props.sending()
	end
	local function seconds(): number
		return math.max(0, math.floor(now:get() - since()))
	end
	local function said(): string?
		return if props.says then props.says(sending()) else nil
	end
	local function rate(): number?
		return if props.rate and not sending() then props.rate() else nil
	end
	local function tokens(): string?
		now:get()
		return if props.tokens and not sending() then props.tokens() else nil
	end
	local function wanted(): Doing
		local kind = if said() == "waiting" then "wait" elseif props.doing and not sending() then props.doing() else nil
		return if kind then DOING[kind] or THINKING else THINKING
	end
	local doing = ui.use_state(wanted())
	local stood = ui.now()
	local function stand(next_doing: Doing)
		stood = ui.now()
		doing:set(next_doing)
	end
	ui.effect(function()
		local next_doing = wanted()
		if next_doing == doing:peek() then
			return
		end
		local left = STAND_MS - (ui.now() - stood)
		if left <= 0 then
			stand(next_doing)
		else
			-- (Goes when what it's at changes again: the next run waits out the rest.)
			ui.after(left, function()
				stand(next_doing)
			end)
		end
	end)
	return ui.row {
		h = 26,
		gap = "$space.2",
		items = "center",
		selectable = false,
		label = locale.t("ds.working.label"),
		on_visible = function(visible: boolean)
			local was = shown
			shown = visible
			if visible and not was then
				now:set(ui.now() / 1000)
			end
		end,
		-- (Reaching past its slot, which lines its words up with a call's.)
		ui.div {
			w = 16,
			h = 16,
			shrink = 0,
			ui.presence(function(): string
				return doing:get().scene
			end, function(scene: string): Node
				return ui.div { m = ui.raw(-3, "reaching past its slot"), Scene.Scene { name = scene :: Scene.Name } }
			end),
		},
		RollText {
			function(): string
				local say = said()
				if say == "queued" then
					return locale.s("ds.working.queued")
				elseif say and SAYS[say] then
					return locale.s("ds.working.word", { word = locale.s(SAYS[say]) })
				elseif sending() then
					return locale.s("ds.working.sending")
				end
				local word = doing:get().word or WORDS[(seed + seconds() // ROTATE) % #WORDS + 1]
				return locale.s("ds.working.word", { word = locale.s(word) })
			end,
			rolls = function(): boolean
				return shown
			end,
			glide = false,
			text_size = "$font.size.sm",
			color = function(): string
				return if said() == "queued" then "$warning" else "$text.secondary"
			end,
		},
		ui.show(function(): boolean
			return not sending()
		end, ui.div {
			id = "working-clock",
			RollText {
				function(): string
					return status.elapsed(seconds())
				end,
				tabular = true,
				text_size = "$font.size.xs",
				color = "$text.tertiary",
			},
		}),
		ui.show(function(): boolean
			return rate() ~= nil
		end, ui.text {
			function(): string
				return locale.s("ds.working.rate", { n = string.format("%d", rate() or 0) })
			end,
			id = "working-rate",
			tabular = true,
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		}),
		ui.show(function(): boolean
			return tokens() ~= nil
		end, ui.text {
			function(): string
				return locale.s("ds.working.tokens", { n = tokens() or "" })
			end,
			id = "working-tokens",
			tabular = true,
			text_size = "$font.size.xs",
			color = "$text.tertiary",
		}),
	}
end)
