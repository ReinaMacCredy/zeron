-- Zeron's composer, from the design system's parts: a pill holding the
-- draft, + on the left to attach, the microphone and Send on the right;
-- under it a footer of chips the same size: the access mode (with plan
-- mode's switch in its panel) and where it works (a folder or worktree,
-- the project › the branch, its panel choosing the device and checkout too)
-- on the left; on the right the model, and a ring for how much of its
-- context is used (hovered, a card of the numbers). Over a wallpaper (a new
-- chat's art) the pill's glass continues under the footer as a tray, so
-- the chips sit on the composer rather than on the art. The
-- footer keeps to one line: short of room, it folds a step at a time:
-- "Plan" goes, then the access mode's name (leaving its icon, in the accent
-- while plan mode is on), then the branch's, leaving its icon at the left. Its geometry is Zeron's
-- (crates/ui/src/composer.rs): 26-point corners, 28-point round controls,
-- one 49-point line while the draft fits beside the controls.
--
-- Past that (or always, with `expanded`, as a new chat's is) it opens out:
-- the text on top, growing with it from 76 to 260 points and scrolling past
-- that, the controls in a row beneath. The pill grows from its bottom edge
-- (it sits at the foot of a column), the controls stay put, and only the
-- text moves.
--
-- Everything else is in the pill or behind it. In it, over the draft: the
-- cargo (ds/composer_cargo: what the message carries, as chips), or what
-- the agent asks (ds/composer_ask: a question's options, an approval), the
-- draft then being the answer. Over it, the deck (ds/composer_deck: the
-- queue, the plan, a Cloud machine's alerts with its notice first among
-- them): folded, a pill floating over it; opened, its own top. Above that,
-- the pill row (what runs, what's asked), and any other notice (offline, a
-- failed send, a draft restored) in its own line.
-- Mentions (ds/composer_mentions) open over the pill, its full width. Dictating, a track
-- unrolls from the microphone over the controls: a dot, "Listening", the
-- voice, a clock.
--
-- `Composer { value = draft, model = model, models = { … }, on_send = … }`.

local Button = require("@self/button")
local Icon = require("@self/icon")
local control = require("@self/control")
local FadeText = require("@self/fade_text")
local Tile = require("@self/tile")
local Dropdown = require("@self/dropdown")
local ModelPicker = require("@self/model_picker")
local Switch = require("@self/switch")
local Menu = require("@self/menu")
local IconButton = require("@self/icon_button").IconButton
local status = require("@self/status")
local markdown = require("@self/markdown_edit")
local material = require("@self/material")
local glass = require("@self/glass")
local DropOverlay = require("@self/drop_overlay")
local cargo = require("@self/composer_cargo")
local Lightbox = require("@self/lightbox")
local dock = require("@self/composer_dock")
local deck = require("@self/composer_deck")
local Compaction = require("@self/compaction")
local limit_notice = require("@self/composer_limit")
local composer_surface = require("@self/composer_surface")
local ask = require("@self/composer_ask")
local AskCard = require("@self/ask_card")
local mentions = require("@self/composer_mentions")
local references = require("@self/references")
local PromptClip = require("@self/prompt_clip")
local locale = require("@self/locale")
local Tooltip = require("@self/tooltip")
local VoiceWave = require("@self/voice_wave").VoiceWave
local context_usage = require("@self/context_usage")
local motion = require("@self/motion")
local Draft = require("@self/draft_text")
local EditorMenu = require("@self/editor_menu")
local Kbd = require("@self/kbd")

-- What the model's context holds, as its agent reports it: the tokens in
-- it and the window's size (either may be missing).
export type Usage = context_usage.Usage

-- A device it can run on: its name; Cloud (a machine of its own), this
-- device ("You"), or one out of reach.
-- `disabled`: shown but not to be picked, `description` saying why.
export type Device = {
	value: string,
	label: string,
	cloud: boolean?,
	you: boolean?,
	offline: boolean?,
	description: string?,
	disabled: boolean?,
}
-- A line above the composer: its tone (a dot in its ink; danger, an
-- "Error" badge), what it says, a spinner in place of the dot while
-- something is on its way, an action at its end (its name; the composer's
-- `on_notice_action` does it), and whether it can be put away
-- (`on_dismiss_notice`). Data alone: a state holds no functions.
export type Notice = {
	tone: ("neutral" | "info" | "success" | "warning" | "danger")?,
	text: string,
	spinner: boolean?,
	action: string?,
	dismissable: boolean?,
	-- Worth knowing, not worth raising: read with the deck's alerts once
	-- they're open, never putting up the pill on its own.
	quiet: boolean?,
	-- Said as the deck's first alert rather than on the notice line (a Cloud
	-- machine's state, beside its alerts, as upstream's deck says it).
	alert: boolean?,
}
export type Answer = { values: { string }, text: string }
-- Where an existing chat works (`branch_fixed`). On Cloud (`cloud`): a
-- machine of its own, and what it reaches (`reach`: "devices" | "isolated",
-- nil while not known).
export type Fixed = {
	device: string?,
	name: string?,
	worktree: boolean,
	project: string?,
	hue: string?,
	src: string?,
	emoji: string?,
	cloud: boolean?,
	reach: string?,
}
export type AttachItem = { label: string, icon: Icon.Name?, on_click: () -> () }
export type Props = {
	value: State<string>,
	placeholder: (string | Message)?,
	-- What sends (the shipping app's setting): "enter", ↩ sends and ⇧↩
	-- breaks the line; "mod_enter", ⌘↩ sends and ↩ breaks the line. ⌘↩
	-- sends either way. Enter by default.
	send_with: (() -> string)?,
	-- A name to keep its measures and footer fold under, across the
	-- composer being made again (a reload), so it is laid out as it was
	-- from its first frame rather than growing into place. Without one,
	-- each composer measures afresh.
	keep: string?,
	-- Always opened out (a new chat's), rather than one line while it fits.
	expanded: (boolean | () -> boolean)?,
	-- Moved as the composer is shown for something else (a new chat's
	-- page or a session's, as the route switches): its form and size are
	-- there at once for a moment after, not eased. Growing in place (more
	-- lines, a tray, chips) still eases.
	snap: State<number>?,
	-- A turn is running: Send becomes Stop while the draft is empty, and
	-- queues what is typed.
	running: State<boolean>?,
	-- What the agent may do unasked: "supervised", "edits", "auto" or "full"; and
	-- plan mode (explore and propose before changing anything).
	access: State<string?>?,
	-- The chat's agent has an auto mode of its own (Claude Code's, Codex's
	-- auto-review): the picker offers Auto.
	access_auto: (() -> boolean)?,
	plan: State<boolean>?,
	mission: { value: State<any>, shown: () -> boolean, planned: () -> boolean, defaults: (() -> any)? }?,
	-- The model (a ModelPicker: its agents' tabs, its models, its reasoning,
	-- Fast mode and its other options' picks).
	model: State<string?>,
	effort: State<string?>,
	fast: State<boolean>?,
	options: State<{ [string]: string }>?,
	-- The agents and their models (ds.ModelPicker's: lists, or states or
	-- functions of them, followed in place as a catalog comes and changes).
	harnesses: { ModelPicker.Harness } | State<{ ModelPicker.Harness }> | () -> { ModelPicker.Harness },
	models: { ModelPicker.Model } | State<{ ModelPicker.Model }> | () -> { ModelPicker.Model },
	models_loading: (() -> boolean)?,
	-- The model's name while the catalog doesn't list it (ds.ModelPicker's
	-- `model_label`).
	model_label: (() -> string?)?,
	-- What runs while no model is chosen, shown and not sent
	-- (ds.ModelPicker's `default_model`).
	default_model: (() -> string?)?,
	-- A model's agent's accounts, putting one in use, and asking after them
	-- again (ds.ModelPicker's).
	accounts: ((harness: string, model: string, provider: string?) -> { ModelPicker.Account }?)?,
	account_group: ((harness: string, provider: string?) -> ModelPicker.AccountGroup?)?,
	on_account: ((harness: string, id: string) -> ())?,
	on_accounts_open: (() -> ())?,
	-- How much of the model's context is used (0 to 1): a ring beside its
	-- chip.
	context: (number | () -> number)?,
	-- Or what it holds (tokens and window, as the agent reports them): the
	-- ring shows only once a window is reported (an agent that never says
	-- one has none), and hovering or focusing it opens a card saying the
	-- numbers, as Zeron's does (crates/ui/src/context_usage.rs).
	usage: (() -> Usage?)?,
	-- The chat's stats (the host's `chat.stats`): the card's last turn and
	-- prompt cache under the numbers.
	stats: (() -> any)?,
	-- The footer stands over a wallpaper (a new chat's art): the pill's glass
	-- continues under it as a tray, the chips on it rather than on the art,
	-- easing in and out as the art comes and goes. Without, it stays bare.
	over_art: (() -> boolean)?,
	-- Where it works: the device, the checkout ("local" or "worktree") and
	-- the branch, one chip; its panel lists the branches under rows
	-- choosing the device and the checkout.
	device: State<string?>?,
	devices: ({ Device } | State<{ Device }> | () -> { Device })?,
	checkout: State<string?>?,
	branch: State<string?>?,
	branches: ({ Dropdown.Item } | State<{ Dropdown.Item }> | () -> { Dropdown.Item })?,
	-- What the branches' list says with none to show (still loading, none
	-- found, none matching what is searched for).
	branches_empty: ((query: string) -> Dropdown.Empty)?,
	-- Where an existing chat works, fixed (its branch, live, whether its
	-- folder is a worktree, and its project's name, hue and artwork): the
	-- chip says so, and its panel shows where it works with nothing to
	-- change, as a chat can't move; but a Cloud chat's reach, which
	-- `on_reach` changes. Nil (a new chat): the picker.
	branch_fixed: (() -> Fixed?)?,
	on_reach: ((reach: string) -> ())?,
	place: { line: (place: Place) -> { Child }, head: ((rest: Node?, fixed: boolean) -> Node?)?, width: number? }?,
	-- On Cloud, what a new chat's machine reaches ("devices" | "isolated";
	-- nil: `reach_default`, the account's). No default (an edge that can't
	-- keep one), no choice.
	reach: State<string?>?,
	reach_default: (() -> string?)?,
	on_send: ((text: string) -> ())?,
	draft_moves: { shown: () -> boolean, move: () -> (), send_new: () -> (), keys: () -> { move: string, send_new: string } }?,
	on_stop: (() -> ())?,
	resume: (() -> boolean)?,
	on_resume: (() -> ())?,
	-- A bare Escape no one else took (no mention list, question or
	-- dictation): true if it did something with it.
	on_escape: (() -> boolean)?,
	on_attach: (() -> ())?,
	attach_items: (() -> { AttachItem })?,
	-- Its menus open below it (a composer with room under it: a new
	-- session's, floating mid-page); by default, above (one at the window's
	-- foot). A function follows where the composer is (one travelling
	-- between the two).
	menus_below: (boolean | () -> boolean)?,
	-- The project it works in ("none": no project), the projects to pick
	-- from, and making a new one.
	project: State<string?>?,
	projects: ({ Project } | State<{ Project }> | () -> { Project })?,
	on_new_project: (() -> ())?,

	-- What the message carries (chips over the draft), and what to do about
	-- one: take it off, try its upload again, open it.
	cargo: State<{ cargo.Item }>?,
	on_remove_cargo: ((id: string) -> ())?,
	on_retry_cargo: ((id: string) -> ())?,
	on_open_cargo: ((id: string) -> ())?,
	-- Text pasted in: true takes it (the caller made a chip of it, put at
	-- the caret by `insert`).
	on_paste_text: ((text: string, insert: (shown: string) -> boolean) -> boolean)?,
	-- A paste with no text (a picture on the clipboard): the caller's to
	-- read, true taking it. Files copied in a file manager go to `on_files`.
	on_paste_image: (() -> boolean)?,
	-- Files dropped on the pill.
	on_files: ((files: { any }, words: string?) -> ())?,
	-- Files are being dragged over it (the caller's, for a state of its
	-- own; otherwise the pill's own sense of it).
	dropping: State<boolean>?,

	-- The deck's queue and plan (ds/composer_deck).
	queue: State<{ dock.Queued }>?,
	can_steer: (boolean | () -> boolean)?,
	on_queue_send: ((id: string) -> ())?,
	on_queue_edit: ((id: string) -> ())?,
	on_queue_remove: ((id: string) -> ())?,
	on_queue_reorder: ((from: number, to: number) -> ())?,
	on_queue_save: ((id: string) -> ())?,
	on_queue_cancel: ((id: string) -> ())?,
	todos: State<{ dock.Todo }>?,
	on_dismiss_todos: (() -> ())?,
	-- Which of its tabs is open.
	tray: State<dock.Tray?>?,
	-- (Unused, 1B: the pill row carries what runs; the gallery still passes them.)
	tasks: State<{ dock.Task }>?,
	on_stop_task: ((id: string) -> ())?,
	on_stop_all: (() -> ())?,
	on_open_task: ((id: string) -> ())?,
	-- A Cloud machine's alerts (screens/chat/cloud_tray), the deck's Alerts.
	alerts: State<{ deck.Alert }>?,
	on_alert_action: ((id: string) -> ())?,
	on_dismiss_alert: ((id: string) -> ())?,
	-- Another pill over its middle ("Scroll to end"): its width while it
	-- shows, so the folded trays' pill moves aside for it.
	aside: (() -> number?)?,
	-- The trays' pill's width while it shows (for "Scroll to end" to make
	-- room in turn).
	on_pill_width: ((w: number?) -> ())?,

	-- What the agent asks: a question (its chosen options kept by the
	-- caller), or an approval.
	question: State<ask.Question?>?,
	chosen: State<{ [string]: boolean }>?,
	on_pick: ((value: string) -> ())?,
	on_answer: ((answer: Answer) -> ())?,
	on_back: (() -> ())?,
	on_close_question: (() -> ())?,
	approval: State<ask.Approval?>?,
	on_approve: ((scope: "once" | "always") -> ())?,
	on_deny: ((change: { text: string, focus: () -> (), keep: () -> () }?) -> ())?,
	-- Whether an approval can be given for good ("Always allow"); by
	-- default, yes. An agent that only asks each time hides it.
	can_always: (boolean | () -> boolean)?,

	-- The line above it, what its action does, and putting it away.
	notice: State<Notice?>?,
	on_notice_action: (() -> ())?,
	on_dismiss_notice: (() -> ())?,
	-- Dictating: the track over the controls; the mic starts and stops it,
	-- Escape or the × cancels.
	dictating: State<boolean>?,
	on_dictate: (() -> ())?,
	on_cancel_dictation: (() -> ())?,
	-- Dictation for real (screens/chat/dictation's `bind`): its microphone,
	-- the editor's events it follows, and Send waiting for its words. With
	-- its `levels` and `phase`, the track's waveform follows the microphone
	-- (ds/voice_wave); without, it moves from the time alone.
	dictation: any?,
	-- Nothing can be written (a chat archived, an agent gone): dimmed, the
	-- notice saying why.
	disabled: (boolean | () -> boolean)?,
	-- What `@`, `/` and `$` offer.
	mentions: any?,
	-- Short of room (the caller knows; else the pill's own width says).
	narrow: (() -> boolean)?,
	-- Bumped, it takes the keys, the caret at the draft's end (a shortcut
	-- that goes to the composer).
	focus: State<number>?,
	-- Its controls' row's id (the window's one composer's, for selectors).
	toolbar_id: string?,
	-- False: files over it show no overlay on the pill (the caller draws
	-- one over a wider area).
	drop_overlay: boolean?,
	drop_ring: (() -> boolean)?,
	ring: (() -> number)?,
	-- Bumped, the model picker opens (a shortcut to it).
	open_model: State<number>?,
	step_effort: State<{ n: number, by: number }>?,
	-- Set to whether the model picker is open.
	model_open: State<boolean>?,
	-- Which of `@`, `/`, `$` open their list (an agent's completion
	-- settings), and what an empty list says, by trigger.
	mention_enabled: ((trigger: string) -> boolean)?,
	-- A mention's row taken (after its token lands in the draft): its item
	-- and trigger (a command's or skill's reference, remembered for the
	-- send).
	on_mention: ((item: any, trigger: string, token: string) -> ())?,
	mention_empty: { [string]: string }?,
	refs: (() -> string)?,
	field: any?,
	prediction: (() -> string?)?,
	-- The access modes the chat's agent takes ("supervised", "edits", "auto",
	-- "full"); nil while it isn't known: every one.
	access_modes: (() -> { string }?)?,
	limit: (() -> any)?,
	side_tab: any?,
	pills: Node?,
	panel: Node?,
	lead: Node?,
	-- How far the pill row's pills reach from its left, as laid out: it rises over the deck's folded pill only when they would meet it.
	pills_reach: (() -> number)?,
	-- How far the pill row stands raised, for the room the conversation keeps under it.
	on_lift: ((n: number) -> ())?,
	caption: (() -> string?)?,
	footer_status: boolean?,
	footer_git: (() -> boolean)?,
	on_open_pasted: ((id: string, insert: (text: string) -> boolean) -> ())?,
	on_queue_steer_all: (() -> ())?,
	-- (ds/composer_deck's `queue_held`.)
	queue_held: (() -> boolean)?,
	queue_pictures: any?,
	model_committed: (() -> boolean)?,
	model_take: ((value: string) -> boolean)?,
	model_looking: (() -> boolean)?,
	model_retry: (() -> ())?,
	model_close: State<number>?,
	context_tokens: any?,
	compaction: any?,
	-- Whose draft it shows (a composer that moves between chats: the
	-- chat), so a mention list put away is that draft's alone.
	draft_key: (() -> any)?,
	-- A trigger whose list is a launcher, by trigger: its sections, in order
	-- (ds/composer_mentions `sections`).
	mention_sections: { [string]: { { id: string, label: any } } }?,
}

-- Zeron's geometry. The one line: 47 points inside the hairline, the text
-- centred in it. Opened out: the text box (16 above the text, 4 below)
-- between its floor and cap, then the controls' row (2, a 32-point chip
-- zone, 8). Round controls are 28 across, concentric with the pill's
-- corner: on one line (a pill, its corner half its height) centred in it,
-- as far from its sides as from its foot; opened out, as far in from the
-- side and the foot as the pill's corner (inside its hairline) is round
-- less theirs.
local LINE = 22
local LONG_LINES, COLLAPSED_LINES, TOGGLE_ROOM, TOGGLE_CLEAR = 6, 3, 24, 72
local ONE_LINE = 47
local TEXT_TOP, TEXT_BOTTOM, TEXT_MIN, TEXT_MAX = 16, 4, 76, 260
local ACTIONS = 42
local HAIRLINES = 2
local CONTROL = 28
local INSET_LINE = (ONE_LINE - CONTROL) / 2
local function open_inset(): number
	return control.nest("$zeron.composer.radius", 1) - CONTROL / 2
end
-- The controls' row opened out: its 42 points, or more where a rounder
-- pill (a template's) sets its controls further in from the foot, so they
-- keep the room over them they have at Zeron's own corner (its controls'
-- top 3 under the row's) rather than rising into the text.
local ACTIONS_OVER = 3
local function actions(): number
	return math.max(ACTIONS, open_inset() + CONTROL + ACTIONS_OVER)
end
-- The draft's own inset either side on one line, and opened out.
local TEXT_SIDE = 8
local TEXT_OPEN_SIDE = 16
-- Opened out, the pill folds back to one line only once the text is this
-- much narrower than the line holds, so a width at the boundary cannot
-- flicker between the two.
local HYSTERESIS = 32
-- How wide where-it-works stays before the access mode folds: its project's
-- name (to PROJECT_MAX) and BRANCH_KEEP of the branch's, with the chip's
-- own room (its padding, the glyph, the gaps, the chevron); until
-- the name is measured, BRANCH_MIN. And the footer's side padding and gap
-- (snug, space.1).
local BRANCH_MIN = 156
local BRANCH_KEEP, PLACE_CHROME = 72, 50
-- The project's name in that chip: at least this much of it stays, and it
-- grows to at most this. The branch's at most, and the sliver of it that
-- stays (fading) once the access mode has folded: the branch gives way
-- first, to that, then the name to its least, then the chip folds to its
-- glyph. (Never a bare "›" with nothing after it.)
local PROJECT_MIN, PROJECT_MAX, BRANCH_MAX, BRANCH_FLOOR = 44, 140, 180, 36
-- The device's name before them: how wide at most, kept before the access
-- mode folds, and least.
local DEVICE_MAX, DEVICE_KEEP, DEVICE_MIN = 120, 72, 36
-- What a chevron between two of them takes, with its gap; the glyph leading.
local PLACE_CHEVRON, PLACE_GLYPH = 14, 12
-- The footer's chips: one height, one corner (the menus' row corner),
-- each lead (a glyph's 12) 6 in all round, and as far from its words.
local CHIP_H, CHIP_RADIUS = 24, "$radius.lg"
-- Its words lifted a point, as the footer's other chips' are (ds/dropdown's
-- chip): centred by their capitals, lowercase reads low beside a glyph. (A
-- margin under them of twice that: their box stays centred, a point up.)
local LIFT = "$zeron.space.hair"
type Folded = { level: number, access_at: { [string]: number }, model_at: { [string]: number }? }
local FOOTER_SIDES, FOOTER_GAP = 20, 4
local SIZED_MS = 1400
-- With cargo or a question over the draft, the draft keeps the strip's
-- `below` over it (the theme's; read as the composer is built) rather than
-- the open text box's own top.
local function head_gap(): number
	local v = ui.theme.get("zeron.composer.chip.below")
	return if type(v) == "number" then v else 12
end
local MISSION = { same_agents = false, approve = true, size = "medium" }
local SIZES = { { value = "small", n = 5, ink = "$zeron.tone.success.ink" }, { value = "medium", n = 10, ink = "$zeron.tone.info.ink" }, { value = "large", n = 50, ink = "$zeron.tone.warning.ink" }, { value = "unlimited", ink = "$zeron.tone.danger.ink" } }
local SIZE_KEYS = "alt+tab"
local OPTIONS, OPTION_H, SEND_LABEL_PAD = 32, 24, 7
local MISSION_EASE = "cubicBezier(.2,.8,.2,1)"
ui.theme.tokens { ["zeron.composer.mission.key"] = "mix({border}, {accent}, 0.5)" }
-- A pill narrower than this is short of room: the trays' rows fold their
-- thumbnails and actions.
local NARROW = 480
-- Dictation's limit, and when its clock warns.
local VOICE_LIMIT, VOICE_WARN = 60, 10

local function read<T>(v: T | () -> T): T
	return if type(v) == "function" then (v :: () -> T)() else v :: T
end

-- A table some of whose fields are words: a copy of `t` with each of
-- `words` (field → key) its message's text now. Made where it's read (a
-- list given as a function, read as it's shown), it follows the locale.
local function worded(t: { [string]: any }, words: { [string]: string }): any
	local out = table.clone(t)
	for field, key in words do
		out[field] = locale.s(key)
	end
	return out
end

-- The access modes, as Zeron offers them; their icons (Central Icons,
-- centralicons.com, round outlined, radius 2, stroke 1.5) say what each
-- does: it waits for you (a raised hand), edits go through (a pencil with
-- sparkles), the agent's reviewer vets each action (a shield), nothing is
-- held back (an open padlock). Auto only where the agent has one (`auto`),
-- or while it's the mode chosen. (Made as they're read, in the locale's
-- words.)
local function ACCESS(auto: boolean, chosen: string?): { Dropdown.Item }
	local items = {
		worded({ value = "supervised", icon = "access-supervised" }, {
			label = "ds.composer.access.supervised",
			description = "ds.composer.access.supervised_hint",
		}),
		worded({ value = "edits", icon = "access-edits" }, {
			label = "ds.composer.access.edits",
			description = "ds.composer.access.edits_hint",
		}),
	}
	if auto or chosen == "auto" then
		table.insert(items, worded({ value = "auto", icon = "shield-check", disabled = not auto }, {
			label = if auto then "ds.composer.access.auto" else "ds.composer.access.auto_unavailable",
			description = if auto then "ds.composer.access.auto_hint" else "ds.composer.access.auto_unavailable_hint",
		}))
	end
	table.insert(items, worded({ value = "full", icon = "access-full" }, {
		label = "ds.composer.access.full",
		description = "ds.composer.access.full_hint",
	}))
	return items
end

-- Plan mode's row at the access panel's foot: an item's shape, its icon on
-- its title's line, its switch (centred) where the check would be. The row
-- (or the switch) flips it.
local function plan_row(plan: State<boolean>, choose: (on: boolean) -> ()): Node
	local row: ContainerProps = {
		on_click = function()
			choose(not plan:peek())
		end,
		Menu.glyph("map-arrow-right"),
		ui.column {
			grow = 1,
			min_w = 0,
			gap = "$zeron.space.hair",
			ui.text {
				locale.t("ds.composer.plan.mode"),
				text_size = "$font.size.md",
				line_height = "$font.line.md",
				weight = "$font.weight.medium",
				color = "$text.primary",
			},
			ui.text {
				locale.t("ds.composer.plan.hint"),
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				color = "$text.tertiary",
				wrap = true,
			},
		},
		ui.div { self = "center", Switch { value = plan, label = locale.t("ds.composer.plan.mode") :: any, on_change = choose } },
	}
	Menu.look(row, true)
	return ui.row(row)
end

-- A choice in a nested menu: an item of a dropdown (its name and icon, a
-- line under its name saying what it is, a muted tag, a warning that it is
-- out of reach).
type Choice = Dropdown.Item

-- The checkouts, as Zeron offers them (made as they're read).
local function CHECKOUTS(): { Choice }
	return {
	worded({ value = "local", icon = "folder" }, {
		label = "ds.composer.checkout.local",
		description = "ds.composer.checkout.local_hint",
	}),
	worded({ value = "worktree", icon = "worktree" }, {
		label = "ds.composer.checkout.worktree",
		description = "ds.composer.checkout.worktree_hint",
	}),
	}
end

-- What a Cloud chat's machine reaches, as Zeron offers it: the person's
-- other devices, or nothing past itself and the chats it starts.
local function REACHES(): { Choice }
	return {
	worded({ value = "devices", icon = "monitor" }, {
		label = "ds.composer.reach.devices",
		description = "ds.composer.reach.devices_hint",
	}),
	worded({ value = "isolated", icon = "shield-check" }, {
		label = "ds.composer.reach.isolated",
		description = "ds.composer.reach.isolated_hint",
	}),
	}
end

-- A menu row, the menus' own: compact, full width, washed under the
-- pointer.
local function menu_row(props: ContainerProps): Node
	local row = table.clone(props)
	Menu.look(row)
	return ui.row(row)
end

-- A row's glyph, in an item tile's box: the menus'.
local glyph = Menu.glyph

-- A row of the panel's head that opens its choices beside the panel: a
-- dropdown (its search, keys and list) whose trigger is the row, showing
-- the choice made (its icon, its name, a warning, a chevron). A press
-- anywhere else in the panel closes it, as zgx closes any popover on a
-- press outside it.
-- A list, however it was given (a list, or a state or function of one).
local function list_of(given: any): any
	if type(given) == "function" then
		local call: () -> any = given
		return call()
	elseif type(given) == "userdata" then
		local state: State<any> = given
		return state:get()
	end
	return given or {}
end

-- A choice's own tile (a project's hue or artwork), else its icon: one or
-- the other, following the choice. (`ink`: the icon's, a row's that can't
-- change.)
local function choice_mark(current: () -> Choice, ink: string?): Node
	return ui.presence(function(): string
		local c = current()
		return if c.hue or c.src or c.emoji then "tile" else "icon"
	end, function(kind: string): Node
		if kind == "tile" then
			return Tile {
				label = function(): string?
					return current().label
				end,
				hue = function(): string?
					return current().hue
				end,
				src = function(): string?
					return current().src
				end,
				emoji = function(): string?
					return current().emoji
				end,
				-- (A project's choice: its tile `.project-icon`.)
				project = function(): string?
					return (current() :: any).project
				end,
				size = 18,
			}
		end
		return glyph(function(): Icon.Name
			return current().icon or "monitor"
		end, ink)
	end)
end

-- A row of the panel's head saying a choice that can't be changed (where
-- an existing chat works): a submenu row's mark and name, dimmed, opening
-- nothing.
local function fixed_row(label: Message, current: () -> Choice): Node
	return ui.menu_item(Menu.look {
		label = label,
		disabled = true,
		cursor = "default",
		hover = {},
		active = {},
		choice_mark(current, "$text.disabled"),
		FadeText {
			function()
				return current().label
			end,
			text_size = "$font.size.md",
			color = "$text.disabled",
			grow = 1,
		},
	})
end

local function submenu(
	corridor: Menu.Corridor,
	label: Message,
	value: State<string?>,
	choices: { Choice } | () -> { Choice },
	-- The row shown while nothing is chosen (a function follows a default).
	fallback: number | () -> number,
	-- (A string: Dropdown names its field by it only so.)
	search: string?,
	actions: { Dropdown.Action }?,
	-- Choices named by the row but not listed (one an action picks).
	unlisted: ({ Choice } | () -> { Choice })?,
	-- Told of a pick, after `value` takes it.
	on_choose: ((v: string) -> ())?
): Node
	local function current(): Choice
		local v = value:get()
		local listed = list_of(choices) :: { Choice }
		for _, list in { listed, list_of(unlisted) :: { Choice } } do
			for _, c in list do
				if c.value == v then
					return c
				end
			end
		end
		-- (None yet, as a list still coming: a blank row.)
		local at: number = if type(fallback) == "function" then fallback() else fallback
		return listed[at] or listed[1] or { value = "", label = "" }
	end
	return Dropdown {
		corridor = corridor,
		on_choose = on_choose,
		value = value,
		items = choices,
		actions = actions,
		-- (Dropdown hands its label on, as the trigger's name.)
		label = label :: any,
		search = search or false,
		width = 260,
		submenu = true,
		-- Close beside the panel, as a submenu sits: 2 from its edge (the
		-- row it opens from sits 5 inside it, its inset and border).
		placement = { side = "right", align = "start", offset = 7 },
		trigger = function(menu: Dropdown.Menu): Node
			return ui.menu_item(Menu.look {
				label = label,
				bg = function()
					return if menu.open:get() then "$hover" else "#00000000"
				end,
				on_mount = menu.on_mount,
				-- A press opens it, as hovering does; one already open stays
				-- open (a hover opened it just before), as a system menu's row.
				on_click = menu.on_click,
				on_hover = menu.on_hover,
				on_pointer_move = menu.on_pointer_move,
				choice_mark(current),
				FadeText {
					function()
						return current().label
					end,
					text_size = "$font.size.md",
					color = "$text.primary",
					grow = 1,
				},
				ui.show(function()
					return current().warn == true
				end, ui.div {
					self = "center",
					shrink = 0,
					color = "$warning",
					Icon { name = "wifi-off", size = 12 },
				}),
				Menu.chevron(),
			})
		end,
	}
end

-- The project a chat works in (or none), and the projects offered.
-- `warn` and `disabled` (with `description` saying why): one out of reach
-- (a project no longer where it was).
export type Project = {
	value: string,
	label: string,
	hue: string?,
	src: string?,
	emoji: string?,
	warn: boolean?,
	disabled: boolean?,
	description: string?,
	-- A folder with no git: it can't make a worktree.
	plain: boolean?,
}
-- What working in no project is, among the projects.
local NO_PROJECT = "none"

-- Whether the device chosen is Cloud (a device row marked `cloud`): a
-- machine of its own, so no checkout to choose.
local function on_cloud(device: State<string?>?, devices: any): boolean
	if not device or not devices then
		return false
	end
	local chosen = device:get()
	for _, d in list_of(devices) :: { Device } do
		if d.value == chosen then
			return d.cloud == true
		end
	end
	return false
end

-- The head of where-it-works's panel: "Work in", then the device it runs
-- on, the project there and the checkout (on Cloud, what its machine
-- reaches instead), each a row opening its choices beside the panel (the
-- project's with "New project" under them).
local function work_in(
	corridor: Menu.Corridor,
	project: State<string?>?,
	projects: ({ Project } | State<{ Project }> | () -> { Project })?,
	on_new_project: (() -> ())?,
	checkout: State<string?>?,
	device: State<string?>?,
	devices: ({ Device } | State<{ Device }> | () -> { Device })?,
	reach: State<string?>?,
	reach_default: (() -> string?)?
): Node
	local rows: { Node } = {
		Menu.Heading { locale.t("ds.composer.work_in") },
	}
	if device and devices then
		-- Following the devices as they come and go; with none, no row.
		local function choices(): { Choice }
			local out: { Choice } = {}
			for _, d in list_of(devices) :: { Device } do
				local icon: Icon.Name = if d.cloud then "cloud" else "monitor"
				table.insert(out, {
					value = d.value,
					label = d.label,
					icon = icon,
					tag = if d.you then locale.s("ds.composer.device.you") else nil,
					warn = d.offline,
					description = d.description,
					disabled = d.disabled,
				})
			end
			return out
		end
		table.insert(
			rows,
			ui.show(function(): boolean
				return #choices() > 0
			end, submenu(corridor, locale.t("ds.composer.device.label"), device, choices, 1, locale.s("ds.composer.device.search")))
		)
	end
	if project and projects then
		-- Following the projects as they come and go.
		local function choices(): { Choice }
			local out: { Choice } = {}
			for _, p in list_of(projects) :: { Project } do
				local icon: Icon.Name? = if p.hue or p.src or p.emoji then nil else "folder"
				table.insert(out, {
					value = p.value,
					label = p.label,
					hue = p.hue,
					src = p.src,
					emoji = p.emoji,
					icon = icon,
					warn = p.warn,
					disabled = p.disabled,
					description = p.description,
				})
			end
			return out
		end
		-- Under the projects, together: working in none, and making one. (Not
		-- none on Cloud: its machine clones a project's repository.)
		local p = project
		table.insert(
			rows,
			submenu(corridor, locale.t("ds.composer.project.label"), project, choices, 1, locale.s("ds.composer.project.search"), {
				worded({
					icon = "close",
					on_click = function()
						p:set(NO_PROJECT)
					end,
					shown = function(): boolean
						return not on_cloud(device, devices)
					end,
				}, { label = "ds.composer.project.none_action" }),
				worded({ icon = "plus", on_click = on_new_project }, { label = "ds.composer.project.new" }),
			}, function(): { Choice }
				return { worded({ value = NO_PROJECT, icon = "folder" }, { label = "ds.composer.project.none" }) }
			end)
		)
	end
	if checkout then
		-- Whether the project chosen is a folder with no git.
		local function plain(): boolean
			if not project or not projects then
				return false
			end
			local v = project:get()
			for _, pr in list_of(projects) :: { Project } do
				if pr.value == v then
					return pr.plain == true
				end
			end
			return false
		end
		-- A checkout is a project's: with none, no row; nor in a folder with
		-- no git, with only itself to work in; nor on Cloud, whose machine
		-- checks the repository out on its own.
		table.insert(
			rows,
			ui.show(function(): boolean
				return (project == nil or project:get() ~= NO_PROJECT) and not plain() and not on_cloud(device, devices)
			end, submenu(corridor, locale.t("ds.composer.checkout.label"), checkout, CHECKOUTS, 2))
		)
	end
	if reach and reach_default then
		-- On Cloud, in the checkout's place: whether its machine reaches your
		-- other devices (none chosen: the account's default).
		table.insert(
			rows,
			ui.show(function(): boolean
				return on_cloud(device, devices) and reach_default() ~= nil
			end, submenu(corridor, locale.t("ds.composer.reach.label"), reach, REACHES, function(): number
				return if reach_default() == "isolated" then 2 else 1
			end))
		)
	end
	return ui.column { w_full = true, gap = "$zeron.list.gap", table.unpack(rows) }
end

-- The same head for an existing chat, which can't move: where it works,
-- said in rows that open nothing; and on Cloud, what its machine reaches,
-- which `on_reach` changes (shown at once, the chat's own following).
local function fixed_work_in(corridor: Menu.Corridor, fixed: () -> Fixed?, on_reach: ((reach: string) -> ())?): Node
	local function f(): Fixed
		return fixed() or { worktree = false }
	end
	local rows: { Node } = {
		Menu.Heading { locale.t("ds.composer.work_in") },
		ui.show(function(): boolean
			return f().device ~= nil
		end, fixed_row(locale.t("ds.composer.device.label"), function(): Choice
			local it = f()
			return { value = it.device or "", label = it.device or "", icon = if it.cloud then "cloud" else "monitor" }
		end)),
		fixed_row(locale.t("ds.composer.project.label"), function(): Choice
			local it = f()
			if it.project then
				return { value = it.project, label = it.project, hue = it.hue, src = it.src, emoji = it.emoji }
			end
			return worded({ value = NO_PROJECT, icon = "folder" }, { label = "ds.composer.project.none" })
		end),
		ui.show(function(): boolean
			local it = f()
			return it.project ~= nil and not it.cloud
		end, fixed_row(locale.t("ds.composer.checkout.label"), function(): Choice
			return CHECKOUTS()[if f().worktree then 2 else 1]
		end)),
	}
	if on_reach then
		local reach = ui.use_state(nil :: string?)
		ui.effect(function()
			local now = f().reach
			if reach:peek() ~= now then
				reach:set(now)
			end
		end)
		table.insert(
			rows,
			ui.show(function(): boolean
				return f().cloud == true and f().reach ~= nil
			end, submenu(corridor, locale.t("ds.composer.reach.label"), reach, REACHES, 1, nil, nil, nil, on_reach))
		)
	end
	return ui.column { w_full = true, gap = "$zeron.list.gap", table.unpack(rows) }
end

-- The ring, in a chip-high box of its own (a demo's, its fraction given).
local function ring(used: number | () -> number): Node
	return ui.row {
		id = "composer-context",
		h = CHIP_H,
		px = "$zeron.space.tight",
		items = "center",
		rounded = CHIP_RADIUS,
		label = locale.t("ds.composer.context_used"),
		context_usage.Ring {
			fraction = function(): number
				return math.clamp(if type(used) == "function" then used() else used, 0, 1)
			end,
		},
	}
end

-- Where it works, as a line: where it runs (a worktree's glyph, Cloud's,
-- or a folder: a local checkout's, or no project's), the project's name ›
-- the branch. No project: the folder and "No project". The branch gives
-- way first as room runs short, to a sliver, then the name, to
-- PROJECT_MIN; folded, the glyph alone. Its ink is the chip's own (the
-- chevron a step quieter), so the chip's hover lifts all of it.
export type Place = {
	-- The device it runs on, by name (nil: none to say).
	device: (() -> string?)?,
	-- The project (nil: none named), and whether it works in one at all.
	project: () -> Project?,
	in_project: () -> boolean,
	branch: () -> string,
	-- Where it runs off the branch: "worktree", "cloud", or nil (a local
	-- checkout).
	glyph: () -> Icon.Name?,
	folded: () -> boolean,
	-- Told the name's own width as it's laid out (the footer's fold reads it).
	-- What the line takes of the name and the branch: their own widths, or 0
	-- for one it doesn't show.
	on_measures: ((name: number, branch: number, device: number) -> ())?,
}
local function place_line(p: Place): { Child }
	local function has_project(): boolean
		return p.project() ~= nil
	end
	local function name(): string
		local pr = p.project()
		return if pr then pr.label else locale.s("ds.composer.project.none")
	end
	local function unfolded(): boolean
		return not p.folded()
	end
	-- The name's and the branch's own widths, measured unseen: each keeps
	-- its least of itself, or all of a shorter one (never padded out).
	local natural, branch_natural, device_natural = ui.ref(), ui.ref(), ui.ref()
	local function device_name(): string
		return if p.device then p.device() or "" else ""
	end
	local function has_device(): boolean
		return device_name() ~= ""
	end
	local function branch_min(): number
		return math.min(BRANCH_FLOOR, math.ceil(branch_natural.width or BRANCH_FLOOR))
	end
	if p.on_measures then
		local on_measures = p.on_measures
		ui.effect(function()
			local name_w, branch_w = natural.width, branch_natural.width
			if name_w and branch_w then
				on_measures(
					if has_project() or not p.in_project() then name_w else 0,
					if p.in_project() then branch_w else 0,
					if has_device() then (device_natural.width or 0) + PLACE_CHEVRON else 0
				)
			end
		end)
	end
	-- What leads: where it runs (a worktree's glyph, Cloud's, or a folder:
	-- a local checkout's, or no project's).
	local function lead(): string
		return if p.in_project() then p.glyph() or "folder" else "folder"
	end
	return {
		ui.text {
			name,
			ref = natural,
			absolute = true,
			left = 0,
			top = 0,
			opacity = 0,
			pointer_events = "none",
			aria_hidden = true,
		},
		ui.text {
			p.branch,
			ref = branch_natural,
			absolute = true,
			left = 0,
			top = 0,
			opacity = 0,
			pointer_events = "none",
			aria_hidden = true,
		},
		ui.text {
			device_name,
			ref = device_natural,
			absolute = true,
			left = 0,
			top = 0,
			opacity = 0,
			pointer_events = "none",
			aria_hidden = true,
		},
		ui.presence(lead, function(kind: string): Node
			-- (Its kind named, for tests: "place-lead-worktree".)
			return ui.div { class = `place-lead-{kind}`, Icon { name = kind :: Icon.Name, size = 12 } }
		end, { shrink = 0, w = 12, h = 12, items = "center", justify = "center", id = "composer-place-lead" }),
		ui.show(function(): boolean
			return unfolded() and has_device()
		end, ui.row {
			shrink = 1,
			min_w = function(): number
				return PLACE_CHEVRON + math.min(DEVICE_MIN, math.ceil(device_natural.width or DEVICE_MIN))
			end :: any,
			gap = "$space.1",
			items = "center",
			FadeText {
				device_name,
				roll = true,
				id = "composer-place-device",
				mb = LIFT,
				max_w = DEVICE_MAX,
				shrink = 1,
				fade = 16,
			},
			ui.div {
				shrink = 0,
				color = "$text.disabled",
				aria_hidden = true,
				Icon { name = "alt-arrow-right-bold", size = 10 },
			},
		}),
		ui.show(function(): boolean
			return unfolded() and (has_project() or not p.in_project())
		end, FadeText {
			name,
			roll = true,
			id = "composer-place-project",
			mb = LIFT,
			min_w = function(): number
				return math.min(PROJECT_MIN, math.ceil(natural.width or PROJECT_MIN))
			end :: any,
			max_w = PROJECT_MAX,
			shrink = 1,
			fade = 16,
		}),
		ui.show(function(): boolean
			return unfolded() and p.in_project()
		end, ui.row {
			shrink = 1000,
			-- (Its chevron, its glyph and the branch's sliver: under that it
			-- doesn't go, the name giving way instead.)
			min_w = function(): number
				return (if has_project() then 14 else 0) + branch_min()
			end :: any,
			overflow = "hidden",
			gap = "$space.1",
			items = "center",
			ui.show(has_project, ui.div {
				shrink = 0,
				color = "$text.disabled",
				aria_hidden = true,
				-- (A heavier stroke: at 10 pt the plain one read as a typed "›".)
				Icon { name = "alt-arrow-right-bold", size = 10 },
			}),
			FadeText {
				p.branch,
				roll = true,
				id = "composer-place-branch",
				mb = LIFT,
				min_w = branch_min :: any,
				max_w = BRANCH_MAX,
				shrink = 1,
				fade = 16,
			},
		}),
	}
end

-- The voice, while dictating with no levels to follow (the gallery, fixtures:
-- ds/voice_wave draws the microphone): bars across the track, each breathing on
-- its own, from the time alone (no script per frame). params[0]: the ink.
local VOICE = ui.shader([[
fn fill(input: FillInput) -> vec4<f32> {
 let ink = input.params[0];
 let n = floor(input.size.x / 4.0);
 let x = input.p.x / input.size.x * n;
 let i = floor(x);
 let fx = fract(x);
 if (fx < 0.2 || fx > 0.8) { return vec4(0.0); }
 let t = input.time;
 let a1 = 0.5 + 0.5 * sin(i * 1.71 + t * 7.3);
 let a2 = 0.5 + 0.5 * sin(i * 0.37 - t * 2.9 + 1.3);
 let env = 0.55 + 0.45 * sin(t * 1.9 + i * 0.11);
 let h = 0.12 + 0.88 * a1 * a2 * env;
 let y = abs(input.p.y / input.size.y - 0.5) * 2.0;
 let a = clamp((h - y) * input.size.y * 0.5 * input.scale, 0.0, 1.0);
 return vec4(ink.rgb, ink.a * a);
}
]], { fps = 30 })

-- Composers' lightbox groups, each its own.
local lightboxes = 0

-- The notice line: its words on the draft's own left edge, in the tone's
-- ink (a warning amber, a failure red, the rest the secondary ink), a
-- spinner before them while something is on its way, an action, and the ×
-- that puts it away. No dot, no badge: the words say it.
-- One line while there is a notice, following it in place as it changes
-- (its words, its tone, a spinner, an action): a notice that moves on
-- ("Uploading 2 of 5", "3 of 5") never fades out and in again. Going, it
-- keeps the last it said as it fades.
local function notice_line(notice: State<Notice?>, on_action: (() -> ())?, on_dismiss: (() -> ())?, tab_under: (() -> boolean)?): Node
	return ui.presence(function(): string?
		return if notice:get() then "notice" else nil
	end, function(): Node
		local last = notice:peek() :: Notice
		local function now(): Notice
			local n = notice:get()
			if n then
				last = n
			end
			return last
		end
		-- A failure put away by a click: a card, Zeron's notice (notice.rs), its
		-- kind, its words and a way to copy them.
		local function failure(): boolean
			local n = now()
			return n.dismissable == true and n.action == nil and (n.tone == "danger" or n.tone == "warning")
		end
		local function ink(): string
			return `$zeron.tone.{if now().tone == "warning" then "warning" else "danger"}.ink`
		end
		local card = ui.column {
			id = "composer-failure",
			role = "alert",
			mx = ui.raw(4, "gpui's failure chip"),
			mt = ui.raw(6, "gpui's failure chip"),
			-- (Over the side chat's tab, whose top stands 24 over the composer's.)
			mb = ui.raw(6, "gpui's failure chip"),
			px = ui.raw(12, "gpui's failure chip"),
			py = ui.raw(8, "gpui's failure chip"),
			gap = ui.raw(6, "gpui's failure chip"),
			w_full = true,
			rounded = ui.raw(12, "gpui's failure chip"),
			relative = true,
			border = 1,
			border_color = ink :: any,
			cursor = "pointer",
			on_click = on_dismiss,
			-- (On the composer's own glass, as gpui's chip sits in its composer: the conversation never reads through.)
			ui.div(glass.fill {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				rounded = ui.raw(12, "gpui's failure chip"),
				pointer_events = "none",
			}),
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				rounded = ui.raw(12, "gpui's failure chip"),
				bg = ink :: any,
				opacity = ui.raw(0.05, "Zeron's notice wash"),
				pointer_events = "none",
			},
			ui.row {
				gap = ui.raw(8, "gpui's failure chip"),
				items = "center",
				color = ink :: any,
				Icon { name = "danger-triangle", size = 14 },
				ui.text {
					function(): string
						return locale.s(if now().tone == "warning" then "ds.composer.notice_warning" else "ds.composer.notice_error")
					end,
					grow = 1,
					text_size = "$font.size.sm",
					weight = "$font.weight.medium",
				},
				IconButton {
					icon = "copy",
					label = locale.t("ds.composer.notice_copy"),
					tooltip = locale.s("ds.composer.notice_copy"),
					size = "sm",
					tone = "quiet",
					on_click = function()
						ui.clipboard.write(now().text)
					end,
				},
			},
			ui.text {
				function(): string
					return now().text
				end,
				wrap = true,
				text_size = "$font.size.sm",
				line_height = "$font.line.sm",
				color = ink :: any,
			},
		}
		-- (Clear of the side chat's tab, whose top stands 24 over the composer's.)
		local clear = ui.show(function(): boolean
			return tab_under ~= nil and tab_under()
		end, ui.div { w_full = true, h = 18, shrink = 0 })
		return ui.show(failure, ui.column { w_full = true, card, clear }, ui.row {
			h = 24,
			pl = "$zeron.composer.chip.inset",
			pr = "$space.2",
			gap = "$space.2",
			items = "center",
			role = "status",
			ui.show(function(): boolean
				return now().spinner == true
			end, status.StatusIcon { kind = "working", size = 14 }),
			FadeText {
				function(): string
					return now().text
				end,
				grow = 1,
				text_size = "$font.size.sm",
				color = function(): string
					local tone = now().tone or "neutral"
					return if tone == "danger" or tone == "warning" then `$zeron.tone.{tone}.ink` else "$text.secondary"
				end,
			},
			ui.show(
				function(): boolean
					return now().action ~= nil
				end,
				Button {
					function(): string
						return now().action or ""
					end,
					size = "sm",
					tone = "ghost",
					h = 22,
					px = "$space.2",
					text_size = "$font.size.xs",
					on_click = on_action,
				}
			),
			ui.show(function(): boolean
				return now().dismissable == true
			end, IconButton {
				icon = "close",
				label = locale.t("ds.composer.dismiss"),
				tooltip = locale.s("ds.composer.dismiss"),
				size = "sm",
				tone = "quiet",
				on_click = on_dismiss,
			}),
		})
	end, {
		w_full = true,
		enter = { opacity = { 0, 1 }, y = { 4, 0 }, duration = 180, ease = "outCubic" },
		exit = { opacity = 0, duration = 120 },
	})
end

return ui.component(function(props: Props): Node
	-- Opened out, the controls' inset: from the theme's corner, as this one
	-- is built.
	local INSET_OPEN = open_inset()
	-- On the tray, the chips' inset from the pill's edge above them, the
	-- tray's foot and its sides: the pill's own controls' (+ and Send sit
	-- this far in from its edge, its hairline and INSET_OPEN), so the row
	-- keeps the pill's spacing and its chips line up with those buttons.
	local TRAY_INSET = INSET_OPEN + HAIRLINES / 2
	-- On the tray, the step under the pill and above the tray's foot (one
	-- token: the footer's margins and the tray's height both read it), and
	-- how far the tray tucks up behind the pill, its top hidden there.
	local TRAY_GAP, TRAY_TUCK = "zeron.space.tight", 40
	local function tray_gap(): number
		local _ = ui.theme.current:get()
		return (ui.theme.get(TRAY_GAP) :: number?) or 6
	end
	local function tray_h(): number
		return CHIP_H + tray_gap() * 2 + TRAY_TUCK
	end
	local value = props.value
	local running = props.running
	local spoken = props.dictation
	if spoken then
		props.dictating, props.on_cancel_dictation = spoken.dictating, spoken.cancel
		-- (The caller's field, where it keeps one, is the one dictation writes into.)
		if props.field then
			spoken.editor = props.field
		end
	end
	local field = if spoken then spoken.editor else (props.field or ui.ref())
	local pill = ui.ref()

	-- What it is laid out from, as layout last measured it (0: not yet):
	-- written as each node is laid out (`on_resize`), so what reads them
	-- follows, and kept under `keep` so a composer made again starts from
	-- them rather than from nothing.
	local function kept<T>(key: string, initial: T): State<T>
		return if props.keep then ui.state(`composer:{props.keep}:{key}`, initial) else ui.use_state(initial)
	end
	local pill_w = kept("pill_w", 0)
	-- (What reads only whether it's laid out, or short of room, reads these:
	-- an edge dragged moves the width at every frame, and these seldom.)
	local function is_narrow(w: number): boolean
		return (if w > 0 then w else 1000) < NARROW
	end
	local pill_shown = ui.use_state(pill_w:peek() > 0)
	local pill_narrow = ui.use_state(is_narrow(pill_w:peek()))
	local line_w = kept("line_w", 0)
	local wrapped_h = kept("wrapped_h", 0)
	local head_h_seen = kept("head_h", 0)
	local trailing_seen = kept("trailing_w", 0)
	local lead_seen = kept("lead_w", 0)
	local right_w = kept("right_w", 0)
	local model_w = kept("model_w", 0)
	local access_w = kept("access_w", 0)
	local name_w = kept("name_w", 0)
	local branch_w = kept("branch_w", 0)
	local device_w = kept("device_w", 0)
	-- (The line has said what it takes: until then, BRANCH_MIN.)
	local place_known = kept("place_known", false)
	local folded = kept("fold", { level = 0, access_at = {} } :: Folded)
	local function measure(into: State<number>, axis: "w" | "h"): (size: Size, _el: Element) -> ()
		return function(size: Size, _el: Element)
			local v = if axis == "w" then size.w else size.h
			if math.abs(into:peek() - v) >= 0.5 then
				into:set(v)
			end
		end
	end

	local function place_measures(name: number, branch: number, device: number)
		if math.abs(name_w:peek() - name) >= 0.5 then
			name_w:set(name)
		end
		if math.abs(device_w:peek() - device) >= 0.5 then
			device_w:set(device)
		end
		if math.abs(branch_w:peek() - branch) >= 0.5 then
			branch_w:set(branch)
		end
		if not place_known:peek() then
			place_known:set(true)
		end
	end

	local function has_text(): boolean
		return Draft.has_text(value)
	end
	local function disabled(): boolean
		return read(props.disabled) == true
	end
	local dictating_state: State<boolean>? = props.dictating
	local on_dictate: (() -> ())? = props.on_dictate
	local on_cancel_dictation: (() -> ())? = props.on_cancel_dictation
	-- Auto is chosen on an agent without it ("Auto unavailable"): nothing is
	-- sent until another mode or agent is picked (the engine would refuse
	-- the run).
	local function access_blocked(): boolean
		return props.access ~= nil
			and props.access_auto ~= nil
			and props.access:get() == "auto"
			and not props.access_auto()
	end
	local function dictating(): boolean
		return dictating_state ~= nil and dictating_state:get()
	end
	local function question(): ask.Question?
		return if props.question then props.question:get() else nil
	end
	local function approval(): ask.Approval?
		return if props.approval then props.approval:get() else nil
	end
	local function asking(): boolean
		return question() ~= nil or approval() ~= nil
	end
	-- The cargo the strip shows: a pasted text whose chip stands in the draft isn't tiled too.
	local strip_cargo = ui.computed(function(): { cargo.Item }
		local out: { cargo.Item } = {}
		for _, c in if props.cargo then props.cargo:get() else {} do
			if not (c :: any).inline then
				table.insert(out, c)
			end
		end
		return out
	end)
	local function has_cargo(): boolean
		return #strip_cargo:get() > 0
	end
	local function has_limit(): boolean
		return props.limit ~= nil and props.limit() ~= nil
	end
	local function picked(): number
		local n = 0
		if props.chosen then
			for _, on in props.chosen:get() do
				if on then
					n += 1
				end
			end
		end
		return n
	end
	-- A question can go on once something is picked or typed.
	local function can_answer(): boolean
		return picked() > 0 or has_text()
	end
	local function answer()
		local q = question()
		if not q or not can_answer() then
			return
		end
		local values: { string } = {}
		if props.chosen then
			for _, o in q.options do
				if props.chosen:peek()[o.value] then
					table.insert(values, o.value)
				end
			end
		end
		if props.on_answer then
			props.on_answer({ values = values, text = value:peek() })
		end
		value:set("")
	end
	local function send(opts: { inverted: boolean? }?)
		if spoken and spoken.before_send() then
			return
		end
		local text = value:peek()
		if asking() then
			answer()
			return
		end
		if not string.find(text, "%S") and not has_cargo() then
			return
		end
		if access_blocked() then
			return
		end
		if props.on_send and (props.on_send :: any)(text, opts) == false then
			return
		end
		value:set("")
	end
	if spoken then
		spoken.send = send
	end
	local function stopping(): boolean
		return running ~= nil and running:get() and not has_text() and not has_cargo() and not asking() and not dictating()
	end
	local function resuming(): boolean
		return props.resume ~= nil and props.resume() and not (running and running:get()) and not has_text() and not has_cargo() and not asking() and not dictating()
	end
	local mission = props.mission
	local function mission_now(): any
		local v = if mission then mission.value:get() else nil
		return if type(v) == "table" then v else nil
	end
	local function mission_on(): boolean
		return mission ~= nil and mission.shown() and mission_now() ~= nil
	end
	local mission_lit = ui.computed(function(): number
		return if mission_on() then 1 else 0
	end)
	local function mission_offered(): boolean
		return mission ~= nil and mission.shown() and not asking() and not dictating()
	end
	local function options_room(): number
		return if mission_on() and not asking() then OPTIONS else 0
	end
	local function choose(mode: "plan" | "mission", on: boolean)
		ui.batch(function()
			if mode == "plan" and props.plan and props.plan:peek() ~= on then
				props.plan:set(on)
			elseif mode == "mission" and mission and (type(mission.value:peek()) == "table") ~= on then
				mission.value:set(if on then table.clone(if mission.defaults then mission.defaults() else MISSION) else false)
			end
			if on and mode == "plan" and mission and mission.value:peek() ~= false then
				mission.value:set(false)
			elseif on and mode == "mission" and props.plan and props.plan:peek() then
				props.plan:set(false)
			end
		end)
	end
	local function fade(ms: number, ease: string): TweenOptions
		return { duration = if motion.reduced_now() then motion.FADE else ms, ease = ease }
	end
	-- (Mission's label stands 9 over the pill's top edge: what keeps 6 clear of that edge stands 4 further up while it shows.)
	local function risen(): any
		return ui.tween(mission_lit, { from = 0, to = -4, duration = fade(220, MISSION_EASE).duration, ease = MISSION_EASE })
	end

	-- Mentions over the pill, its full width (Zeron's).
	local m = mentions.use {
		docked = true,
		field = field,
		value = value,
		sources = props.mentions or {},
		enabled = props.mention_enabled,
		empty = props.mention_empty,
		on_choose = props.on_mention,
		key = props.draft_key,
		sections = props.mention_sections,
		in_view = function(): boolean
			return pill_shown:get()
		end,
		refs = props.refs,
	}
	if props.refs and props.cargo and props.on_remove_cargo then
		local cargo_state, remove = props.cargo, props.on_remove_cargo
		ui.effect(function()
			local text = value:get()
			for _, id in references.gone(text, cargo_state:peek() :: any) do
				remove(id)
			end
		end)
	end
	local unit = if props.refs
		then references.unit(props.refs, value, field, function(ref: any, shown: string): boolean
			if ref.kind ~= "pasted" or not props.on_open_pasted or not props.cargo then
				return false
			end
			for _, c in props.cargo:peek() do
				if (c :: any).shown == shown then
					(props.on_open_pasted :: any)(c.id, function(): boolean
						return false
					end)
					return true
				end
			end
			return false
		end)
		else nil
	-- Asked to: the keys, the caret at the end.
	if props.focus then
		local focus = props.focus
		ui.effect(function()
			if focus:get() <= 0 then
				return
			end
			local el = field:peek()
			if el then
				el:focus()
				local n = #value:peek()
				el:set_selection_bytes(n, n)
			end
		end)
	end

	-- Short of room: the caller's word, else the pill's width.
	local narrow = props.narrow or function(): boolean
		return pill_narrow:get()
	end

	-- One line or opened out. On one line the text has the pill less the
	-- leading control and the trailing ones; opened out, it folds back only
	-- once comfortably short again. Anything over the draft opens it out.
	-- The controls at the right, as measured; until they are (a composer
	-- just made, a reload's), their usual two (the microphone and Send),
	-- so the text is laid out where it rests from the first frame rather
	-- than easing in from the full width.
	local function trailing_w(): number
		local w = trailing_seen:get()
		return if w > 0 then w else CONTROL * 2 + 8
	end
	local function lead_w(): number
		local w = lead_seen:get()
		return if w > 0 then w else CONTROL
	end
	local function expanded(): boolean
		return read(props.expanded) == true
	end
	local was_open = expanded()
	local open = ui.computed(function(): boolean
		-- Dictating, the words land in the draft over the track.
		if expanded() or has_cargo() or asking() or dictating() or has_limit() then
			return true
		end
		local text = value:get()
		local width = pill_w:get()
		local tail = trailing_w()
		local need = line_w:get()
		if width <= 0 then
			return false
		end
		local room = width - HAIRLINES - (INSET_LINE + lead_w() + TEXT_SIDE) - (TEXT_SIDE + tail + INSET_LINE)
		local want
		if string.find(text, "\n") then
			want = true
		elseif was_open then
			want = need > room - HYSTERESIS
		else
			want = need > room
		end
		was_open = want
		return want
	end)

	-- What is over the draft: nothing, or its measured height.
	local head_h = ui.computed(function(): number
		if not has_cargo() and not asking() and not has_limit() then
			return 0
		end
		return head_h_seen:get()
	end)
	-- A long draft (14A): more than LONG_LINES rows of words, or its chips
	-- wrapping past a row, can be collapsed to its last COLLAPSED_LINES rows
	-- and one strip of small thumbnails. It opens again by its toggle,
	-- ⌘⇧↓, a send (the draft emptied) or the composer shown for another chat.
	local collapsed = ui.use_state(false)
	-- (The strip's height as it stands opened: collapsed, it's the small one.)
	local strip_h = ui.use_state(0)
	ui.effect(function()
		local h = head_h_seen:get()
		if not collapsed:get() and strip_h:peek() ~= h then
			strip_h:set(h)
		end
	end)
	local function strip_wraps(): boolean
		local tall = false
		for _, c in strip_cargo:get() do
			tall = tall or c.kind == "image" or c.kind == "appshot"
		end
		local row = if tall then 120 else 56
		return strip_h:get() > row * 1.5 + 12
	end
	local long = ui.computed(function(): boolean
		return open:get() and (wrapped_h:get() > LONG_LINES * LINE + 0.5 or (has_cargo() and strip_wraps()))
	end)
	ui.effect(function()
		local ends = not long:get() or value:get() == ""
		if ends and collapsed:peek() then
			collapsed:set(false)
		end
	end)
	if props.snap then
		local snap = props.snap
		ui.effect(function()
			snap:get()
			collapsed:set(false)
		end)
	end
	-- The text box opened out: the wrapped text with its insets, between
	-- the floor and the cap; collapsed, its last rows.
	local box = ui.computed(function(): number
		local h = math.max(wrapped_h:get(), LINE)
		local natural = math.clamp(h + TEXT_TOP + TEXT_BOTTOM, TEXT_MIN, TEXT_MAX)
		if collapsed:get() then
			return math.min(natural, COLLAPSED_LINES * LINE + TEXT_TOP + TEXT_BOTTOM)
		end
		return natural
	end)
	local HEAD_GAP = head_gap()
	-- With nothing over the words, the toggle takes a row of its own above them.
	local function toggle_room(): number
		return if long:get() and head_h:get() == 0 then TOGGLE_ROOM else 0
	end
	local height = ui.computed(function(): number
		if open:get() then
			local head = head_h:get()
			-- With something over it, the draft's box starts under that
			-- with the strip's own gap rather than the pill's top.
			return head + (if head > 0 then box:get() - TEXT_TOP + HEAD_GAP else box:get()) + toggle_room() + actions() + HAIRLINES + options_room()
		end
		return ONE_LINE + HAIRLINES + options_room()
	end)
	-- Where the text sits: beside the controls on one line, over them
	-- opened out, under whatever is over it.
	local text_left = ui.computed(function(): number
		return if open:get() then TEXT_OPEN_SIDE else INSET_LINE + lead_w() + TEXT_SIDE
	end)
	local text_right = ui.computed(function(): number
		return if open:get() then TEXT_OPEN_SIDE else TEXT_SIDE + trailing_w() + INSET_LINE
	end)
	local text_top = ui.computed(function(): number
		if not open:get() then
			return (ONE_LINE - LINE) / 2 + options_room()
		end
		local head = head_h:get()
		return if head > 0 then head + HEAD_GAP else TEXT_TOP + toggle_room()
	end)
	local text_h = ui.computed(function(): number
		return if open:get() then box:get() - TEXT_TOP - TEXT_BOTTOM else LINE
	end)
	local EASE: TweenOptions = { duration = 220, ease = "out(3)" }
	-- Each of the pill's measures as it shows: eased (EASE) as it grows or
	-- shrinks in place; at once for a moment after `snap` moves (what
	-- settles its size, measured, lands over a frame or two), and with
	-- motion reduced.
	local SNAP_MS = 400
	local snap_seen = if props.snap then props.snap:peek() else nil
	local snap_until = 0
	local function at_once(): boolean
		if props.snap then
			local n = props.snap:get()
			if n ~= snap_seen then
				snap_seen = n
				snap_until = ui.now() + SNAP_MS
			end
		end
		return motion.reduced_now() or ui.now() < snap_until
	end
	local function eased(src: ReadOnlyState<number>, how: TweenOptions?): State<number>
		local value = ui.use_state(src:peek())
		local run: any = nil
		ui.effect(function()
			local v = src:get()
			local now = at_once()
			if run then
				run:cancel()
				run = nil
			end
			if now or math.abs(value:peek() - v) < 0.01 then
				value:set(v)
				return
			end
			local by = how or EASE
			run = anime.animate(value, { value = v, duration = by.duration, ease = by.ease })
		end)
		return value
	end
	-- (One on a line, another opened out.)
	local function by_open(line: number, opened: number): State<number>
		return eased(ui.computed(function(): number
			return if open:get() then opened else line
		end))
	end

	-- Up from the footer: the composer sits at the window's foot, so the
	-- menu opens (and opens out, browsing) upward from a still bottom edge,
	-- never flipping across the chip as it grows. With room below
	-- (`menus_below`), down from it, its top edge still. (A placement is read
	-- as the picker is built: one following the composer is built again as
	-- it changes sides, its chip the same either way.)
	local function side(): string
		local below = props.menus_below
		local on = if type(below) == "function" then below() else below == true
		return if on then "bottom" else "top"
	end
	-- +, as a secondary button: a fill of its own, so it reads as a control
	-- beside the draft (the microphone stays ghost). Dictating, it is the
	-- way out.
	local attach_open = ui.use_state(false)
	local attach_lit = ui.use_state(0)
	local attach_extra: { AttachItem } = {}
	local function attach_item(i: number, label: any, icon: Icon.Name?, run: (() -> ())?, els: { any }): Node
		return ui.menu_item(Menu.lights(Menu.look {
			label = label,
			on_click = function()
				if run then
					run()
				end
			end,
			if icon then Menu.glyph(icon) else Menu.glyph_space(),
			FadeText { label, grow = 1, text_size = "$font.size.md", color = "$text.primary" },
		}, i, attach_lit, els))
	end
	local attach = ui.show(dictating, Button {
		tone = "secondary",
		shape = "pill",
		size = "sm",
		icon = true,
		label = locale.t("ds.composer.cancel_dictation"),
		on_click = on_cancel_dictation,
		Icon { name = "close", size = 16 },
	}, ui.menu(Menu.panel {
		open = attach_open,
		anchor = Button {
			tone = "secondary",
			shape = "pill",
			size = "sm",
			icon = true,
			label = locale.t("ds.composer.attach"),
			disabled = disabled,
			on_click = function()
				attach_extra = if props.attach_items then props.attach_items() else {}
				if #attach_extra == 0 then
					if props.on_attach then
						props.on_attach()
					end
					return
				end
				attach_open:set(true)
			end,
			Icon { name = "plus", size = 18 },
		},
		placement = { side = side(), align = "start", offset = 8 },
		w = 220,
		build = function(): Node
			local els: { any } = {}
			local rows: { Node } = { attach_item(1, locale.t("ds.composer.attach_files"), "paperclip", props.on_attach, els) }
			for i, it in attach_extra do
				table.insert(rows, attach_item(i + 1, it.label, it.icon, it.on_click, els))
			end
			return ui.column { w_full = true, p = "$space.1", gap = "$zeron.list.gap", rows }
		end,
	}))
	-- The footer folds a step at a time as it runs short of room, the
	-- fullest that fits: 0, all of it; 1, the model's name shortened (its
	-- effort always whole: ds/model_picker's chip); 2, the access mode
	-- without "Plan" too; 3, the access mode's icon alone; 4, where it works
	-- as its icon too; 5, the model's name to its least. Until 4 where it works
	-- keeps the project's name and BRANCH_KEEP of the branch's (`where_min`,
	-- fading past it).
	--
	-- Its measures: the footer's width (the pill's: both span the
	-- composer), the right group's, and each chip's. A chip's width at each
	-- of its folds is kept from when it was last at that fold; a fold not
	-- yet measured is tried, and measured.
	--
	-- Folded again only as one of them changes, from the pill's own measure
	-- and the chips' (`refold`): a pane's edge dragged runs no more script
	-- than the pill's measure did already.
	--
	-- Kept (`folded`), so one made again (a reload) starts at the fold it
	-- was at, its measures known, rather than unfolded until its chips are
	-- measured again.
	-- What where-it-works keeps before the access mode folds: the project's
	-- name (to its most) and some of the branch (none without a project).
	-- Folded to the access mode's icon (2), it may go further: the branch
	-- to its sliver, the name to its least.
	-- What a footer's fold makes of the chips on the left, and of the model.
	local function left_fold(lv: number): number
		return math.clamp(lv - 1, 0, 3)
	end
	local function model_fold(lv: number): number
		return if lv == 0 then 0 elseif lv >= 5 then 2 else 1
	end
	local function where_min(lv: number): number
		if not place_known:peek() then
			return BRANCH_MIN
		end
		local n, b, d = name_w:peek(), branch_w:peek(), device_w:peek()
		if lv >= 2 then
			return PLACE_CHROME + math.min(n, PROJECT_MIN) + math.min(b, BRANCH_FLOOR) + math.min(d, DEVICE_MIN + PLACE_CHEVRON)
		end
		return PLACE_CHROME + math.min(n, PROJECT_MAX) + math.min(b, BRANCH_KEEP) + math.min(d, DEVICE_KEEP + PLACE_CHEVRON)
	end
	-- Folded to its glyph, where it works is the glyph and the chip's sides.
	local function where_icon(): number
		return PLACE_GLYPH + 2 * ((ui.theme.get("zeron.space.tight") :: number?) or 6)
	end
	local was = folded:peek()
	local access_at: { [number]: number } = {}
	for k, v in was.access_at do
		access_at[tonumber(k) :: number] = v
	end
	local model_at: { [number]: number } = {}
	for k, v in was.model_at or {} do
		model_at[tonumber(k) :: number] = v
	end
	-- (What the model's chip says: another pick, its other folds measure again.)
	local model_says: string? = nil
	local level_now = was.level
	-- What each chip makes of it, apart: a step that folds one chip wakes
	-- that chip's alone.
	local access_fold = ui.use_state(math.min(left_fold(was.level), 2))
	local where_folded = ui.use_state(left_fold(was.level) >= 3)
	local model_folded = ui.use_state(model_fold(was.level))
	-- (A fold not yet measured is looked at again a frame after it's tried:
	-- its chip may lay out no wider or narrower (the access mode without
	-- "Plan" when plan mode is off), so no measure changes to look again by.)
	local retry_at = 0
	local function keep_fold(level: number)
		local at: { [string]: number } = {}
		for k, v in access_at do
			at[tostring(k)] = v
		end
		local chip_at: { [string]: number } = {}
		for k, v in model_at do
			chip_at[tostring(k)] = v
		end
		folded:set { level = level, access_at = at, model_at = chip_at }
	end
	-- (One made again, its measures kept: its first layout passes can run
	-- narrower than it ends, and a fold taken for them needs more than its
	-- room to undo. It folds again once its pill is back at its kept width,
	-- or soon after if it never is.)
	local settled = pill_w:peek() <= 0
	local settle_w = pill_w:peek()
	local function refold()
		if not settled then
			return
		end
		local level = level_now
		local f, r, m = pill_w:peek(), right_w:peek(), model_w:peek()
		-- (Not laid out yet: as it was.)
		if f <= 0 or r <= 0 or m <= 0 then
			return
		end
		local a = if props.access then access_w:peek() else 0
		if props.access and a <= 0 then
			return
		end
		local says = `{props.model:peek()}/{props.effort:peek()}`
		if says ~= model_says then
			if model_says ~= nil then
				table.clear(model_at)
			end
			model_says = says
		end
		access_at[math.min(left_fold(level), 2)] = a
		model_at[model_fold(level)] = m
		-- The footer's room: less its sides, what's on the right but the model,
		-- and the gaps.
		local chips = (if props.branch then 1 else 0) + (if props.access then 1 else 0)
		local room = f - FOOTER_SIDES - FOOTER_GAP * math.max(chips, 1) - (r - m)
		-- What fold `lv` takes; nil, not yet measured.
		local function needs(lv: number): number?
			local left = left_fold(lv)
			local access_w = access_at[math.min(left, 2)]
			local where_w = if not props.branch then 0 elseif left >= 3 then where_icon() else where_min(left)
			local chip_w = model_at[model_fold(lv)]
			if access_w == nil or chip_w == nil then
				return nil
			end
			return access_w + where_w + chip_w
		end
		-- Unfolding needs a little more than folding took, so a width at
		-- the edge cannot flicker.
		local next = 5
		for lv = 0, 4 do
			local need = needs(lv)
			if need == nil or need + (if lv < level then 8 else 0) <= room then
				next = lv
				break
			end
		end
		if next ~= level then
			level_now = next
			access_fold:set(math.min(left_fold(next), 2))
			where_folded:set(left_fold(next) >= 3)
			model_folded:set(model_fold(next))
			keep_fold(next)
			if needs(next) == nil then
				retry_at += 1
				local asked = retry_at
				ui.after(16, function()
					if asked == retry_at then
						refold()
					end
				end)
			end
		end
	end
	-- The chips' own measures (and the model said), as they change: not the
	-- pane's width, which the pill's measure brings.
	ui.effect(function()
		right_w:get()
		model_w:get()
		access_w:get()
		place_known:get()
		name_w:get()
		branch_w:get()
		device_w:get()
		props.model:get()
		props.effort:get()
		refold()
	end)

	if not settled then
		ui.after(250, function()
			if not settled then
				settled = true
				refold()
			end
		end)
	end

	local picker_open = props.model_open or ui.use_state(false)
	local step_context = ui.use_state({ n = 0, by = 0 })
	local function step_context_by(by: number): boolean
		if has_text() then
			return false
		end
		step_context:set({ n = step_context:peek().n + 1, by = by })
		return true
	end
	local sized =ui.use_state(nil :: context_usage.Sized?)
	local sizes = 0
	local function context_stepped(label: string, moved: boolean)
		sizes += 1
		local mine = sizes
		sized:set({ label = label, n = mine, held = not moved })
		ui.after(SIZED_MS, function()
			if sizes == mine then
				sized:set(nil)
			end
		end)
	end
	local picker_outside = ui.use_state(false)
	local picker_was = picker_open:peek()
	ui.effect(function()
		local now = picker_open:get()
		if picker_was and not now then
			ui.after(0, function()
				local el = field:peek()
				if el and not picker_outside:peek() then
					el:focus()
				end
			end)
		end
		picker_was = now
	end)
	-- The side with more room, fixed while open: zgx flips a panel that doesn't fit, so a tall tab would jump across the chip.
	local model_at = ui.use_state(side())
	local model_chip = ui.ref()
	local function place_model()
		local at = side()
		local el = model_chip:peek()
		local found, r = pcall(ui.window_rect, el)
		local sized, size = pcall(function(): any
			return ui.window.size:peek()
		end)
		if at == "bottom" and found and r and sized and type(size) == "table" and type(size.height) == "number" then
			at = if r.y > size.height - r.y - r.height then "top" else "bottom"
		end
		if model_at:peek() ~= at then
			model_at:set(at)
		end
	end
	ui.effect(function()
		pcall(function()
			ui.window.size:get()
		end)
		side()
		if not picker_open:get() then
			ui.after(0, function()
				if not picker_open:peek() then
					place_model()
				end
			end)
		end
	end)
	local model = ui.presence(function(): string
		return model_at:get()
	end, function(at: string): Node
		return ModelPicker {
			model = props.model,
			effort = props.effort,
			fast = props.fast,
			options = props.options,
			harnesses = props.harnesses :: any,
			models = props.models :: any,
			model_label = props.model_label,
			default_model = props.default_model,
			accounts = props.accounts,
			account_group = props.account_group,
			on_account = props.on_account,
			on_accounts_open = props.on_accounts_open,
			placement = { side = at, align = "end", offset = 6 },
			open_with = props.open_model,
			step_with = props.step_effort,
			step_context_with = step_context,
			on_context_step = context_stepped,
			close_with = props.model_close,
			showing = picker_open,
			outside = picker_outside,
			committed = props.model_committed,
			take = props.model_take,
			looking = props.model_looking or props.models_loading,
			on_retry = props.model_retry,
			context_tokens = props.context_tokens,
			context_asks = if props.compaction then props.compaction.asks else nil,
			fold = function(): number
				return model_folded:get()
			end,
		}
	end)

	-- The access mode: its icon and name; with plan mode on, "Plan" after it
	-- and the icon in the accent (all that tells of it, folded).
	local access: Node? = nil
	if props.access then
		local plan = props.plan
		access = Dropdown {
			fold = function()
				return access_fold:get()
			end,
			accent = if plan
				then function()
					return plan:get()
				end
				else nil,
			value = props.access,
			items = function(): { Dropdown.Item }
				local chosen = props.access and props.access:get()
				local offered = if props.access_modes then props.access_modes() else nil
				local auto = (offered == nil or table.find(offered, "auto") ~= nil) and (props.access_auto == nil or props.access_auto())
				local all = ACCESS(auto, chosen)
				if offered == nil then
					return all
				end
				local out: { Dropdown.Item } = {}
				for _, item in all do
					local v = (item :: any).value
					if v == "auto" or table.find(offered, v) then
						table.insert(out, item)
					end
				end
				return out
			end,
			tone = "chip",
			label = locale.t("ds.composer.access.label") :: any,
			search = false,
			width = 300,
			detail = if plan
				then function()
					return if plan:get() then locale.s("ds.composer.plan.short") else ""
				end
				else nil,
			extra = if plan
				then plan_row(plan, function(on: boolean)
					choose("plan", on)
				end)
				else nil,
			placement = { side = "bottom", align = "start", offset = 6 },
		}
	end
	-- Voice on in Settings → Plugins (screens/plugins/builtins says; asked here, as only the app builds a composer).
	local voice_on = ui.shared("builtins.voice", true)
	local mic = ui.show(dictating, Button {
		tone = "accent",
		shape = "pill",
		size = "sm",
		icon = true,
		label = locale.t("ds.composer.stop_dictating"),
		on_click = on_dictate,
		ui.div { w = 10, h = 10, rounded = ui.raw(3, "the stop glyph's corner"), bg = "$accent.text" },
	}, Button {
		tone = "ghost",
		shape = "pill",
		size = "sm",
		icon = true,
		label = locale.t("ds.composer.dictate"),
		disabled = disabled,
		on_click = props.on_dictate,
		Icon { name = "microphone", size = 18 },
	})
	local send_label_w = kept("send_label_w", 0)
	local function labelled(): boolean
		return mission_on() and not (mission :: any).planned() and not narrow() and not dictating()
	end
	local send_shown = eased(ui.computed(function(): number
		return if labelled() then 1 else 0
	end), { duration = 220, ease = MISSION_EASE })
	local function send_room(): number
		return send_shown:get() * (send_label_w:get() + SEND_LABEL_PAD)
	end
	local function send_control(): Node
		return Button {
			shape = "pill",
			size = "sm",
			icon = true,
			tone = if mission
				then function(): any
					return if mission_on() then "accent" else "primary"
				end :: any
				else nil,
			bg = if mission then ui.tween(mission_lit, { from = "$zeron.primary.bg", to = "$accent", duration = fade(220, MISSION_EASE).duration, ease = MISSION_EASE }) else nil,
			w = if mission
				then function(): number
					return CONTROL + send_room()
				end
				else nil,
			gap = if mission then 0 else nil,
			label = function()
				if labelled() then
					return locale.s("ds.composer.mission.start")
				end
				return locale.s(if running and running:get() then "ds.composer.queue_message" else "ds.composer.send_message")
			end,
			disabled = function()
				return disabled() or access_blocked() or not (has_text() or has_cargo() or dictating())
			end,
			on_press = if spoken then spoken.on_send_press else nil,
			on_click = send,
			Icon { name = "arrow-up", size = 14 },
			if mission
				then ui.row {
					id = "composer-send-label",
					items = "center",
					shrink = 0,
					overflow = "hidden",
					pl = "$space.1",
					aria_hidden = true,
					w = send_room,
					-- (Shut, its text runs past a clip of no width on purpose: the faded edge says so.)
					fade_x = function()
						return { 0, if labelled() then 0 else 6 }
					end,
					opacity = ui.tween(ui.computed(function(): number
						return if labelled() then 1 else 0
					end), fade(150, motion.EASE_OUT)),
					ui.text { locale.t("ds.composer.mission.start"), shrink = 0, on_resize = measure(send_label_w, "w") },
				}
				else nil,
		}
	end
	-- Held by an unavailable Auto, it says why when rested on. (A tooltip is
	-- set once, not followed, and a disabled button hears no pointer: the
	-- held one is a button of its own under a box that carries the words.)
	local send_button = ui.show(access_blocked, function(): Node
		return ui.div {
			relative = true,
			send_control(),
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				tooltip = Tooltip { locale.t("ds.composer.send_auto_unavailable") },
			},
		}
	end, send_control)
	local stop_button = Button {
		shape = "pill",
		size = "sm",
		icon = true,
		label = locale.t("ds.composer.stop"),
		on_click = props.on_stop,
		ui.div { w = 10, h = 10, rounded = ui.raw(3, "the stop glyph's corner"), bg = "$zeron.primary.text" },
	}
	local resume_button = Button {
		id = "composer-resume-turn",
		shape = "pill",
		size = "sm",
		icon = true,
		label = locale.t("ds.composer.resume"),
		on_click = props.on_resume,
		Icon { name = "action-play", size = 12 },
	}
	local moves = props.draft_moves
	local send_menu: Node? = nil
	if moves then
		local menu_open = ui.use_state(false)
		local chevron = Button {
			tone = "ghost",
			size = "sm",
			icon = true,
			w = 26,
			rounded = 0,
			id = "composer-send-menu",
			label = locale.t("ds.composer.send_options"),
			expanded = function()
				return menu_open:get()
			end,
			on_click = function()
				menu_open:toggle()
			end,
			ui.div {
				rotate = ui.spring(menu_open, { from = 0, to = 180, stiffness = 380, damping = 30 }),
				Icon { name = "alt-arrow-up", size = 14 },
			},
		}
		local lit = ui.use_state(0)
		local els: { any } = {}
		local function item(i: number, label: string, icon: Icon.Name, keys: () -> string, run: () -> ()): Node
			return ui.menu_item(Menu.lights(Menu.look {
				label = locale.t(label),
				on_click = function()
					menu_open:set(false)
					run()
				end,
				Menu.glyph(icon),
				FadeText { locale.t(label), grow = 1, text_size = "$font.size.md", color = "$text.primary" },
				ui.text {
					function(): string
						return ui.shortcut_text(keys())
					end,
					shrink = 0,
					text_size = "$font.size.md",
					color = "$text.tertiary",
				},
			}, i, lit, els))
		end
		local function offered(): boolean
			return moves.shown() and (has_text() or has_cargo())
		end
		send_menu = ui.menu(Menu.panel {
			open = menu_open,
			anchor = ui.row {
				shrink = 0,
				items = "center",
				rounded = "$radius.full",
				overflow = "hidden",
				bg = function(): string
					return if offered() then "$zeron.secondary.bg" else "#00000000"
				end,
				ui.show(offered, chevron),
				send_button,
			},
			placement = { side = "top", align = "end", offset = 8 },
			w = 268,
			ui.column {
				w_full = true,
				p = "$space.1",
				gap = "$zeron.list.gap",
				item(1, "ds.composer.send", "arrow-up", function(): string
					return if props.send_with and props.send_with() == "mod_enter" then "cmd+enter" else "enter"
				end, function()
					send()
				end),
				Menu.Rule {},
				item(2, "ds.composer.move_draft", "arrow-up-right", function(): string
					return moves.keys().move
				end, moves.move),
				item(3, "ds.composer.send_new", "chat-add", function(): string
					return moves.keys().send_new
				end, moves.send_new),
			},
		})
	end
	local function request_changes()
		if not props.on_deny then
			return
		end
		local words = value:peek()
		local function focus()
			local el = field:peek()
			if el then
				el:focus()
			end
		end
		if string.find(words, "%S") then
			value:set("")
		end
		(props.on_deny :: any)({
			text = words,
			focus = focus,
			keep = function()
				value:set(words)
			end,
		})
	end
	local function waiting_above(): Node
		return ui.row {
			w_full = true,
			px = "$space.3",
			pt = "$space.2",
			ui.button {
				class = "composer-ask-above",
				label = locale.t("ds.composer.question_above"),
				h = 24,
				px = ui.raw(7, "a quiet button, as the design's"),
				gap = "$space.1",
				items = "center",
				rounded = ui.raw(7, "a quiet button, as the design's"),
				bg = "#00000000",
				color = "$text.tertiary",
				text_size = "$font.size.xs",
				hover = { bg = "$hover", color = "$text.primary" },
				focus_on_press = false,
				on_click = function()
					local q = question()
					if not (q and q.request and AskCard.reveal(q.request)) then
						(require :: any)("@self/transcript").latest()
					end
				end,
				Icon { name = "alt-arrow-up", size = 13 },
				ui.text { locale.t("ds.composer.question_above") },
			},
		}
	end
	-- A question's way through: Back (from the second page), then Submit
	-- (or Next, with pages to come), dimmed until something is picked or
	-- typed. An approval's: Deny, Always allow, Allow.
	local function ask_controls(): Node
		return ui.row {
			gap = "$space.2",
			items = "center",
			ui.show(function()
				local q = question()
				return q ~= nil and (q.page or 1) > 1
			end, Button { locale.t("ds.composer.back"), size = "sm", tone = "ghost", on_click = props.on_back }),
			ui.show(function()
				return question() ~= nil
			end, Button {
				size = "sm",
				shape = "pill",
				label = function()
					local q = question()
					return locale.s(if q and q.pages and (q.page or 1) < q.pages then "ds.composer.next" else "ds.composer.submit")
				end,
				disabled = function()
					return not can_answer()
				end,
				on_click = answer,
				ui.text {
					function()
						local q = question()
						return locale.s(if q and q.pages and (q.page or 1) < q.pages then "ds.composer.next" else "ds.composer.submit")
					end,
				},
			}),
			ui.show(function()
				return approval() ~= nil
			end, ui.row {
				-- What an agent may do is the person's to say: no plugin
				-- reaches these.
				hook = false,
				gap = "$space.2",
				items = "center",
				Button {
					locale.t("ds.composer.deny"),
					size = "sm",
					tone = "ghost",
					on_click = function()
						if props.on_deny then
							props.on_deny()
						end
					end,
				},
				Button { locale.t("ds.composer.request_changes"), size = "sm", tone = "secondary", on_click = request_changes },
				ui.show(
					function(): boolean
						local always = props.can_always
						if type(always) == "function" then
							return always()
						end
						return always ~= false
					end,
					Button {
						locale.t("ds.composer.always_allow"),
						size = "sm",
						tone = "secondary",
						on_click = function()
							if props.on_approve then
								props.on_approve("always")
							end
						end,
					}
				),
				Button {
					locale.t("ds.composer.allow"),
					size = "sm",
					shape = "pill",
					on_click = function()
						if props.on_approve then
							props.on_approve("once")
						end
					end,
				},
			}),
		}
	end

	local MISSION_KEYS = "shift+tab"
	local function mission_chip(folded: boolean): Node
		return ui.button {
			id = "composer-mission",
			role = "checkbox",
			checked = mission_on,
			focus_on_press = false,
			label = locale.t("ds.composer.mission.mission"),
			tooltip = locale.s("ds.composer.mission.tip", { keys = ui.shortcut_text(MISSION_KEYS) }),
			shrink = 0,
			h = 24,
			w = if folded then 24 else nil,
			px = if folded then 0 else ui.raw(7, "the mockup's key chip"),
			py = 0,
			gap = ui.raw(5, "the mockup's key chip"),
			items = "center",
			justify = "center",
			rounded = ui.raw(7, "the mockup's key chip"),
			border = 1,
			border_color = ui.tween(mission_lit, {
				from = if folded then "#00000000" else "$border",
				to = "$zeron.composer.mission.key",
				duration = fade(200, MISSION_EASE).duration,
				ease = MISSION_EASE,
			}),
			bg = "#00000000",
			color = function(): string
				return if mission_on() then "$text.primary" else "$text.secondary"
			end,
			hover = { bg = "$hover", color = "$text.primary" },
			text_size = "$font.size.xs",
			weight = "$font.weight.regular",
			on_click = function()
				choose("mission", not mission_on())
			end,
			if folded then Icon { name = "target", size = 12 } else Kbd { keys = MISSION_KEYS, look = "plain", tone = "quiet" },
			if folded then nil else ui.text { locale.t("ds.composer.mission.mission"), shrink = 0 },
		}
	end
	-- (On the thread's own colour, so it masks the pill's edge and the ring behind it.)
	local function mission_label(): Node
		return ui.button {
			id = "composer-mission-off",
			label = locale.t("ds.composer.mission.off"),
			focus_on_press = false,
			h = 18,
			px = ui.raw(7, "the mockup's label"),
			py = 0,
			gap = ui.raw(4, "the mockup's label"),
			items = "center",
			rounded = ui.raw(10, "the mockup's label"),
			bg = "$zeron.window",
			color = "$accent",
			hover = { bg = "$zeron.window", color = "$accent" },
			text_size = "$font.size.xs",
			weight = "$font.weight.semibold",
			on_click = function()
				choose("mission", false)
			end,
			Icon { name = "target", size = 11 },
			ui.text { locale.t("ds.composer.mission.mission"), shrink = 0 },
			ui.text { "×", literal = true, shrink = 0, opacity = 0.6, weight = "$font.weight.regular", ml = ui.raw(2, "the mockup's label") },
		}
	end
	local function option(id: string, icon: Icon.Name, key: string, word: () -> string, flip: () -> ()): Node
		return Button {
			id = id,
			tone = "ghost",
			size = "xs",
			gap = "$space.1",
			shrink = 1,
			min_w = 0,
			label = function(): string
				return locale.s(`ds.composer.mission.{key}_label`, { value = word() })
			end,
			on_click = flip,
			Icon { name = icon, size = 12 },
			ui.text { locale.t(`ds.composer.mission.{key}`), shrink = 0 },
			ui.text { word, color = "$text.primary", truncate = true, min_w = 0 },
		}
	end
	local function flip_option(key: string)
		local now = mission_now()
		if mission and now then
			local v = table.clone(now)
			v[key] = not v[key]
			mission.value:set(v)
		end
	end
	local function size_now(): string
		local now = mission_now()
		return if now and now.size then now.size else "medium"
	end
	local function set_size(v: string)
		local now = mission_now()
		if mission and now and now.size ~= v then
			local m = table.clone(now)
			m.size = v
			mission.value:set(m)
		end
	end
	local function step_size(by: number)
		local at = 2
		for i, s in SIZES do
			if s.value == size_now() then
				at = i
			end
		end
		set_size(SIZES[(at - 1 + by) % #SIZES + 1].value)
	end
	local function size_word(v: string): string
		return locale.s(`ds.composer.mission.size_{v}`)
	end
	local function size_ink(): string
		for _, s in SIZES do
			if s.value == size_now() then
				return s.ink
			end
		end
		return "$text.primary"
	end
	local size_pick = ui.use_state(size_now())
	ui.effect(function()
		size_pick:set(size_now())
	end)
	local function size_items(): { Dropdown.Item }
		local items: { Dropdown.Item } = {}
		for _, s in SIZES do
			table.insert(items, {
				value = s.value,
				label = size_word(s.value),
				ink = s.ink,
				tag = if s.n then locale.s("ds.composer.mission.size_steps", { n = s.n }) else locale.s("ds.composer.mission.size_no_limit"),
			})
		end
		return items
	end
	local function size_option(): Node
		return Dropdown {
			value = size_pick,
			items = size_items,
			search = false,
			label = locale.t("ds.composer.mission.size") :: any,
			width = 232,
			placement = { side = "top", align = "start", offset = 6 },
			on_choose = function(v: string)
				set_size(v)
				return nil
			end,
			trailing_item = function(item: Dropdown.Item): Node
				return ui.div {
					self = "center",
					shrink = 0,
					opacity = function(): number
						return if size_pick:get() == item.value then 1 else 0
					end,
					Icon { name = "check", size = 12 },
				}
			end,
			on_key = function(e: any): boolean
				if e.key == "Tab" and e.alt and not e.cmd and not e.ctrl then
					step_size(if e.shift then -1 else 1)
					return true
				end
				return false
			end,
			extra = ui.row {
				gap = "$space.1",
				px = "$space.1",
				items = "center",
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				Kbd { keys = SIZE_KEYS, look = "plain", tone = "quiet" },
				ui.text { locale.t("ds.composer.mission.size_next"), shrink = 0 },
			},
			trigger = function(menu: Dropdown.Menu): Node
				return Button {
					id = "composer-mission-size",
					tone = "ghost",
					size = "xs",
					gap = "$space.1",
					shrink = 1,
					min_w = 0,
					label = function(): string
						return locale.s("ds.composer.mission.size_label", { value = size_word(size_now()) })
					end,
					on_click = menu.toggle,
					Icon { name = "list", size = 12 },
					ui.text { locale.t("ds.composer.mission.size"), shrink = 0 },
					ui.text { function(): string
						return size_word(size_now())
					end, color = size_ink, truncate = true, min_w = 0 },
					Kbd { keys = SIZE_KEYS, look = "plain", tone = "quiet" },
				}
			end,
		}
	end
	local function mission_options(): Node
		return ui.row {
			w_full = true,
			h_full = true,
			items = "center",
			gap = "$space.1",
			min_w = 0,
			pointer_events = "none",
			option("composer-mission-agents", "users-group-rounded", "agents", function(): string
				local now = mission_now()
				return locale.s(if now and now.same_agents then "ds.composer.mission.agents_same" else "ds.composer.mission.agents_by_role")
			end, function()
				flip_option("same_agents")
			end),
			option("composer-mission-approve", "check", "approve", function(): string
				local now = mission_now()
				return locale.s(if now and now.approve == false then "ds.composer.mission.approve_not_needed" else "ds.composer.mission.approve_before")
			end, function()
				flip_option("approve")
			end),
			size_option(),
		}
	end

	-- Dictation's clock: seconds since it began; warning in its last ten.
	local voice_seconds = ui.use_state(0)
	if dictating_state then
		local since = 0
		local stop: (() -> ())? = nil
		ui.effect(function()
			if (dictating_state :: State<boolean>):get() then
				since = os.time()
				voice_seconds:set(0)
				if stop then
					stop()
				end
				stop = ui.every(500, function()
					voice_seconds:set(os.time() - since)
				end)
			elseif stop then
				stop()
				stop = nil
			end
		end)
	end
	local function clock(): string
		local s = voice_seconds:get()
		return `{s // 60}:{string.format("%02d", s % 60)}`
	end
	-- The track, unrolling from the microphone over the controls (and, on
	-- one line, the draft): the room it has is from the attach's right edge
	-- to the microphone's left; it is revealed from the right.
	-- The track is there only while dictating (its dot's pulse and its
	-- voice would otherwise ask for frames forever, unseen): it comes in
	-- from the microphone's side and leaves the same way.
	local function voice_track(): Node
		local track_w = ui.ref()
		return ui.div {
			absolute = true,
			-- (Insets take points: the control, the sides, and a breath.)
			left = by_open(INSET_LINE + CONTROL + 8, INSET_OPEN + CONTROL + 8),
			right = by_open(INSET_LINE + CONTROL * 2 + 8 + 8, INSET_OPEN + CONTROL * 2 + 8 + 8),
			bottom = by_open(INSET_LINE, INSET_OPEN),
			h = "$zeron.composer.voice.h",
			ref = track_w,
			overflow = "hidden",
			rounded = "$radius.full",
			pointer_events = "none",
			ui.presence(function(): string?
				return if dictating() then `on:{ui.theme.current:get()}` else nil
			end, function(_k: string): Node
				return ui.row {
					absolute = true,
					right = 0,
					top = 0,
					bottom = 0,
					w = function(): number
						return track_w.width or 0
					end,
					pl = "$space.3",
					pr = "$space.3",
					gap = "$space.2",
					items = "center",
					rounded = "$radius.full",
					bg = "$zeron.composer.voice.bg",
					ui.div {
						w = 8,
						h = 8,
						shrink = 0,
						rounded = "$radius.full",
						bg = "$zeron.composer.voice.ink",
						opacity = ui.loop { from = 0.35, to = 1, duration = 900, fps = 30 },
					},
					ui.text {
						function(): string
							return if spoken and spoken.status then spoken.status() else locale.s("ds.composer.listening")
						end,
						shrink = 0,
						text_size = "$font.size.sm",
						weight = "$font.weight.medium",
						color = "$text.primary",
					},
					if spoken and spoken.levels and spoken.phase then VoiceWave { levels = spoken.levels, phase = spoken.phase } else ui.div {
						grow = 1,
						h = 16,
						min_w = 24,
						bg_shader = VOICE,
						-- (The engine steps its time: without it, it holds its first frame.)
						shader_clock = true,
						-- (Its ink as a colour, not a token: a clocked shader's parameters
						-- drop theme tokens, zgx 4809bcce. Its presence's key holds the
						-- theme, so the bar is made again as that changes.)
						shader_params = { ui.theme.get("zeron.composer.voice.ink"), { 0, 0, 0, 0 }, { 0, 0, 0, 0 }, { 0, 0, 0, 0 } },
					},
					ui.text {
						clock,
						shrink = 0,
						tabular = true,
						font = "$font.mono",
						text_size = "$font.size.xs",
						color = function()
							return if VOICE_LIMIT - voice_seconds:get() <= VOICE_WARN then "$warning" else "$text.secondary"
						end,
					},
				}
			end, {
				enter = { opacity = { 0, 1 }, x = { 40, 0 }, duration = 320, ease = "out(3)" },
				exit = { opacity = 0, x = 40, duration = 200, ease = "out(3)" },
			}),
		}
	end

	-- Files over the pill: its own sense of it, or the caller's.
	local dropping = props.dropping or ui.use_state(false)

	-- Collapsed, the chips as one strip of small thumbnails, the rest counted.
	local MINI = 28
	local function mini_strip(): Node
		local function fits(): number
			return math.max(1, math.floor((pill_w:get() - 140) / (MINI + 5)))
		end
		local function items(): { cargo.Item }
			local list = strip_cargo:get()
			local out: { cargo.Item } = {}
			for i = 1, math.min(#list, fits()) do
				table.insert(out, list[i])
			end
			return out
		end
		return ui.row {
			id = "composer-mini-strip",
			w_full = true,
			h = MINI + 12,
			pt = "$space.3",
			px = "$zeron.composer.chip.inset",
			gap = ui.raw(5, "the mockup's strip gap"),
			items = "center",
			ui.each(ui.computed(items), function(c: cargo.Item): Node
				local picture = (c.kind == "image" or c.kind == "appshot") and c.src ~= nil and c.src ~= ""
				return ui.div {
					w = MINI,
					h = MINI,
					shrink = 0,
					rounded = "$radius.lg",
					overflow = "hidden",
					bg = "$hover",
					items = "center",
					justify = "center",
					if picture
						then ui.image { src = c.src or "", fit = "cover", w_full = true, h_full = true }
						else Icon { name = "document", size = 14 },
				}
			end),
			ui.show(function(): boolean
				return #strip_cargo:get() > fits()
			end, ui.text {
				function(): string
					return locale.s("ds.composer.more", { n = #strip_cargo:get() - fits() })
				end,
				id = "composer-mini-more",
				text_size = "$font.size.xs",
				color = "$text.tertiary",
				px = "$zeron.space.hair",
			}),
		}
	end
	local function toggle_collapsed()
		if long:peek() then
			collapsed:set(not collapsed:peek())
			-- (The keys back in the words: the field keeps its caret's rows in view.)
			local el = field:peek()
			if el then
				el:focus()
			end
		end
	end
	-- The toggle (14A): at the pill's top right while the draft is long.
	local collapse = ui.show(function(): boolean
		return long:get()
	end, ui.button {
		id = "composer-collapse",
		absolute = true,
		top = 6,
		right = 8,
		h = 24,
		px = "$space.2",
		gap = ui.raw(5, "the mockup's toggle gap"),
		items = "center",
		rounded = "$radius.lg",
		color = "$text.tertiary",
		hover = { bg = "$hover", color = "$text.primary" },
		text_size = "$font.size.xs",
		label = function(): string
			return locale.s(if collapsed:get() then "ds.composer.expand" else "ds.composer.collapse")
		end,
		on_click = toggle_collapsed,
		ui.text {
			function(): string
				return locale.s(if collapsed:get() then "ds.composer.expand" else "ds.composer.collapse")
			end,
		},
		ui.div {
			shrink = 0,
			rotate = function(): number
				return if collapsed:get() then 180 else 0
			end :: any,
			Icon { name = "alt-arrow-down", size = 12 },
		},
	})

	-- What sits over the draft: the agent's ask, or the cargo strip.
	local head: Node = ui.column {
		on_resize = measure(head_h_seen, "h"),
		absolute = true,
		left = 0,
		right = 0,
		top = 0,
		w_full = true,
		-- (Clear of the collapse toggle at its top right, as the mockup keeps it.)
		pr = function(): number
			return if long:get() then TOGGLE_CLEAR else 0
		end :: any,
		ui.show(has_limit, limit_notice.Notice {
			limit = function(): any
				return if props.limit then props.limit() else nil
			end,
		}),
		ui.presence(function(): string?
			local q = question()
			if q and q.inline then
				return "above"
			elseif q then
				-- A new question (or its next page) is built afresh.
				return `question:{q.text}:{q.page or 1}:{if q.multi then 1 else 0}`
			elseif approval() then
				return "approval"
			elseif has_cargo() then
				return if collapsed:get() then "mini" else "cargo"
			end
			return nil
		end, function(key: string): Node
			local kind = string.match(key, "^(%a+)")
			if kind == "mini" then
				return mini_strip()
			end
			if kind == "above" then
				return waiting_above()
			end
			if kind == "question" then
				local q = question() :: ask.Question
				return ask.Question {
					question = q,
					chosen = props.chosen or ui.use_state({} :: { [string]: boolean }),
					on_pick = props.on_pick,
					on_close = props.on_close_question,
					closes_on_escape = function()
						return (q.page or 1) <= 1 and not can_answer()
					end,
				}
			elseif kind == "approval" then
				return ask.Approval { approval = approval() :: ask.Approval }
			end
			-- An image chip opens its picture in the lightbox (unless the
			-- caller opens chips itself), growing from the chip; ← → go
			-- through the chips' pictures.
			lightboxes += 1
			local group = `composer{lightboxes}`
			local items = strip_cargo
			local function open_image(id: string)
				local images: { Lightbox.Item } = {}
				local at = nil
				for _, c in items:peek() do
					if (c.kind == "image" or c.kind == "appshot") and c.src and c.src ~= "" then
						table.insert(images, { src = c.src, name = c.name, path = (c :: any).path, key = c.id })
						if c.id == id then
							at = #images
						end
					end
				end
				if at then
					Lightbox.open(images, at, group)
				end
			end
			return ui.column {
				w_full = true,
				cargo.Strip {
					items = items,
					on_remove = props.on_remove_cargo,
					on_retry = props.on_retry_cargo,
					on_open = props.on_open_cargo or open_image,
					on_open_pasted = if props.on_open_pasted
						then function(id: string)
							(props.on_open_pasted :: any)(id, function(text: string): boolean
								local el = field:peek()
								if el then
									el:replace_selection(text)
								end
								return el ~= nil
							end)
						end
						else nil,
					source = function(item: cargo.Item): { [string]: any }?
						if props.on_open_cargo then
							return nil
						end
						local radius = ui.theme.get("zeron.composer.chip.radius")
						return Lightbox.source(group, item.id, if type(radius) == "number" then radius else 0)
					end,
				},
				Lightbox.Host(),
			}
		end, {
			w_full = true,
			enter = { opacity = { 0, 1 }, duration = 200, ease = "outCubic" },
			exit = { opacity = 0, duration = 120 },
		}),
	}

	local function shown_prediction(): string?
		if not props.prediction or asking() or m.open() then
			return nil
		end
		local p = props.prediction()
		if not p or p == "" then
			return nil
		end
		local text = value:get()
		return if #text < #p and string.sub(p, 1, #text) == text then p else nil
	end
	local function placeholder(): string
		local q = question()
		if q and q.inline then
			return locale.s("ds.composer.placeholder.inline_answer")
		elseif q then
			return locale.s(if picked() > 0 then "ds.composer.placeholder.answer_picked" else "ds.composer.placeholder.answer")
		elseif approval() then
			return locale.s("ds.composer.placeholder.instead")
		end
		if shown_prediction() then
			return ""
		end
		-- (A message follows the language: read here, as it's drawn.)
		local own = props.placeholder :: any
		if own == nil then
			return locale.s("ds.composer.placeholder.default")
		end
		return if type(own) == "string" then own else own:get()
	end

	local function hint(text: () -> string, lit: () -> boolean): Node
		return ui.text {
			text,
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			truncate = true,
			text_size = "$zeron.composer.text",
			line_height = "$zeron.composer.line",
			color = "$text.tertiary",
			opacity = ui.tween(ui.computed(function(): number
				return if lit() then 1 else 0
			end), fade(220, motion.EASE)),
		}
	end

	if props.toolbar_id then
		composer_surface.field = field
		ui.effect(function()
			local _ = pill.width, pill.height
			local el = pill:get()
			if el then
				composer_surface.element = el
				composer_surface.moved:set(composer_surface.moved:peek() + 1)
			end
		end)
	end
	-- The rest of a prediction the draft starts with, at the caret, while the
	-- caret is at the draft's end with nothing selected.
	local caret_moved = ui.use_state(0)
	local ghost = ui.use_state(nil :: { x: number, y: number, text: string }?)
	ui.effect(function()
		caret_moved:get()
		local text = value:get()
		local whole = shown_prediction()
		local el = field:peek() :: any
		if not whole or not el then
			if ghost:peek() then
				ghost:set(nil)
			end
			return
		end
		if text == "" then
			ghost:set { x = 0, y = 0, text = whole }
			return
		end
		local a, b = el:selection_bytes()
		if a ~= b or b ~= #text then
			if ghost:peek() then
				ghost:set(nil)
			end
			return
		end
		ui.after(0, function()
			local ok, at = pcall(function(): any
				return el:caret_rect()
			end)
			if not ok then
				return
			end
			if at then
				ghost:set { x = at.x - el.x, y = at.y - el.y, text = string.sub(whole, #text + 1) }
			end
		end)
	end)
	local function accept_prediction(): boolean
		local whole = shown_prediction()
		local el = field:peek()
		if not whole or not el or #whole == #value:peek() then
			return false
		end
		local a, b = el:selection_bytes()
		if a ~= b or b ~= #value:peek() then
			return false
		end
		value:set(whole)
		el:set_selection_bytes(#whole, #whole)
		return true
	end

	-- Tab or Right arrow with nothing holding the keys: the draft becomes the
	-- whole prediction and takes the keys, its caret at its end.
	local function fill_prediction(): boolean
		local whole = shown_prediction()
		local el = field:peek()
		if not whole or not el then
			return false
		end
		value:set(whole)
		el:focus()
		el:set_selection_bytes(#whole, #whole)
		return true
	end
	if props.toolbar_id then
		composer_surface.fill_prediction = fill_prediction
		composer_surface.step_context = function(by: number): boolean
			local el = field:peek()
			if not el or not step_context_by(by) then
				return false
			end
			el:focus()
			return true
		end
	end

	-- A press on the composer's blank room (the pill's padding, its controls'
	-- rows between them, under the draft): the draft takes the keys, its
	-- caret at its end.
	local function to_draft()
		local el = field:peek()
		if el then
			el:focus()
			local n = #value:peek()
			el:set_selection_bytes(n, n)
		end
	end

	local surface = ui.div {
		ref = pill,
		-- (The footer's width too: it folds as this moves.)
		on_resize = function(size: Size)
			if math.abs(pill_w:peek() - size.w) >= 0.5 then
				pill_w:set(size.w)
				pill_shown:set(size.w > 0)
				pill_narrow:set(is_narrow(size.w))
			end
			if not settled and math.abs(size.w - settle_w) < 0.5 then
				settled = true
			end
			refold()
		end,
		relative = true,
		w_full = true,
		h = eased(height),
		overflow = "hidden",
		-- (Its glass, edge and shadow are the frame's, round it and the deck
		-- over it: one surface. Its own corner only clips what's in it, and
		-- its edge, clear, keeps the room the frame's takes, so everything in
		-- it sits where it always has.)
		rounded = "$zeron.composer.radius",
		border = 1,
		border_color = "#00000000",
		-- (Neither `on_files` nor its overlay: files are what's around it to
		-- take, the drop going on up to it.)
		on_file_hover = if props.on_files or props.drop_overlay ~= false
			then function(inside: boolean)
				dropping:set(inside)
			end
			else nil,
		on_file_drop = if props.on_files or props.drop_overlay ~= false
			then function(files: { any })
				dropping:set(false)
				if props.on_files then
					props.on_files(files)
				end
			end
			else nil,
		-- A press anywhere but a control goes to the draft (its caret at
		-- its end). (Under the pill's controls and draft, which take their
		-- own; `focus_on_press = false`, so zgx doesn't move focus off it
		-- to what's under the press after.)
		ui.div {
			absolute = true,
			left = 0,
			right = 0,
			top = 0,
			bottom = 0,
			cursor = "text",
			focus_on_press = false,
			on_press = to_draft,
		},
		-- The measures: the draft on one line, and wrapped as it would be
		-- opened out (a mark after it, so a last empty line counts).
		ui.text {
			on_resize = measure(line_w, "w"),
			absolute = true,
			left = 0,
			top = 0,
			opacity = 0,
			pointer_events = "none",
			text_size = "$zeron.composer.text",
			line_height = "$zeron.composer.line",
			function()
				return value:get()
			end,
		},
		ui.text {
			on_resize = measure(wrapped_h, "h"),
			absolute = true,
			left = TEXT_OPEN_SIDE,
			right = TEXT_OPEN_SIDE,
			top = 0,
			opacity = 0,
			pointer_events = "none",
			wrap = true,
			text_size = "$zeron.composer.text",
			line_height = "$zeron.composer.line",
			function()
				return value:get() .. "\u{200B}"
			end,
		},
		head,
		collapse,
		-- The draft.
		ui.div {
			absolute = true,
			left = eased(text_left),
			right = eased(text_right),
			top = eased(text_top),
			h = eased(text_h),
			-- Collapsed, its top fades over a row's height.
			overflow = "hidden",
			fade = function(): { number }
				return if collapsed:get() and wrapped_h:get() > COLLAPSED_LINES * LINE + 0.5 then { LINE, 0 } else { 0, 0 }
			end :: any,
			-- The prediction past the draft, and its keys (Tab, →) on the same
			-- line: the words give way before the keys do.
			ui.show(function(): boolean
				return ghost:get() ~= nil
			end, ui.row {
				absolute = true,
				left = function(): number
					local g = ghost:get()
					return if g then g.x else 0
				end :: any,
				top = function(): number
					local g = ghost:get()
					return if g then g.y else 0
				end :: any,
				right = 0,
				h = "$zeron.composer.line",
				items = "center",
				gap = "$space.2",
				pointer_events = "none",
				aria_hidden = true,
				ui.text {
					function(): string
						local g = ghost:get()
						return if g then g.text else ""
					end,
					id = "composer-ghost",
					literal = true,
					truncate = true,
					shrink = 1,
					min_w = 0,
					text_size = "$zeron.composer.text",
					line_height = "$zeron.composer.line",
					color = "$text.tertiary",
				},
				ui.row {
					id = "composer-prediction-keys",
					shrink = 0,
					items = "center",
					gap = "$space.1",
					Kbd { text = "Tab", tone = "quiet" },
					Kbd { text = "→", tone = "quiet" },
				},
			}),
			if mission
				then ui.show(function(): boolean
					return value:get() == "" and not asking() and shown_prediction() == nil
				end, ui.div {
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					h = LINE,
					pointer_events = "none",
					aria_hidden = true,
					hint(placeholder, function(): boolean
						return not mission_on()
					end),
					hint(function(): string
						local now = mission_now()
						return locale.s(if now and now.approve == false then "ds.composer.placeholder.mission_runs" else "ds.composer.placeholder.mission")
					end, mission_on),
				})
				else nil,
			ui.textarea(EditorMenu.on({
				ref = field,
				value = value,
				label = locale.t("ds.composer.message"),
				placeholder = if mission
					then function(): string
						return if asking() then placeholder() else ""
					end
					else placeholder,
				placeholder_color = "$text.tertiary",
				read_only = disabled,
				w_full = true,
				h_full = true,
				px = 0,
				py = 0,
				border = 0,
				rounded = 0,
				bg = "#00000000",
				focus = { border = 0, outline = 0 },
				wrap = true,
				text_size = "$zeron.composer.text",
				line_height = "$zeron.composer.line",
				color = "$text.primary",
				-- The caret: the accent, two points wide, as Zeron's.
				caret_color = "$zeron.composer.caret",
				caret_width = ui.theme.get("zeron.composer.caret_width"),
				-- Markdown as it is typed: its markers greyed, bold, italic
				-- and struck text in their faces, code washed; and a wash
				-- behind each file, command or skill mentioned.
				highlight = if props.refs then references.highlight(props.refs) else mentions.highlight,
				chips = if props.refs then references.chips(props.refs, value, (ui.theme.get("zeron.composer.line") :: number?) or 22) else nil,
				active_descendant = m.descendant,
				on_caret = function(line: number, column: number, anchor: number, focus: number)
					if unit then
						unit.on_caret(line, column, anchor, focus)
					end
					m.on_caret(line, column, anchor, focus)
					caret_moved:set(caret_moved:peek() + 1)
					if spoken then
						spoken.on_caret()
					end
				end,
				on_change = if spoken then spoken.on_change else nil,
				on_focus = function()
					m.on_focus(true)
					if spoken and spoken.on_focus then
						spoken.on_focus()
					end
				end,
				on_blur = function()
					m.on_focus(false)
					if spoken and spoken.on_blur then
						spoken.on_blur()
					end
				end,
				on_copy = if props.refs and props.cargo
					then function(e)
						local text = references.encode((props.refs :: any)(), e.text)
						local files = PromptClip.draft_files(text, (props.cargo :: any):peek())
						return if #files > 0 then PromptClip.content(e.text, text, files) else nil
					end
					else nil,
				on_paste = function(e)
					-- (Files first: a copied file puts its name in `text` too.)
					local clip = if e.text and props.on_files then PromptClip.read() else nil
					local files = if clip then clip.files else e.files
					if files and #files > 0 and props.on_files then
						props.on_files(files, if clip then clip.text else nil)
						return true
					end
					if e.text and m.paste(e.text) then
						return true
					end
					if e.text and props.on_paste_text then
						return props.on_paste_text(e.text, function(shown: string): boolean
							local el = field:peek()
							if el then
								el:replace_selection(shown)
							end
							return el ~= nil
						end)
					end
					if e.text == nil and props.on_paste_image then
						return props.on_paste_image()
					end
					return false
				end,
				-- Enter sends; Shift+Enter breaks the line, continuing a
				-- list (or undoing an empty item). The mentions' keys come
				-- first, then a question's (1 to 9 pick, Escape goes back
				-- or closes), then ⌘Enter sending the newest queued row.
				on_key_up = if spoken then spoken.on_key_up else nil,
				on_key = function(e)
					if e.cmd and e.shift and e.key == "ArrowDown" and long:peek() then
						toggle_collapsed()
						return true
					end
					-- (A dictation shortcut's own key, held on: never typed.)
					if spoken and spoken.on_key and spoken.on_key(e) then
						return true
					end
					if dictating() and e.key == "Escape" then
						if on_cancel_dictation then
							on_cancel_dictation()
						end
						return true
					end
					if m.keys(e) then
						return true
					end
					if unit and unit.keys(e) then
						return true
					end
					if (e.key == "ArrowUp" or e.key == "ArrowDown") and e.shift and not e.cmd and not e.alt and not e.ctrl and step_context_by(if e.key == "ArrowUp" then 1 else -1) then
						return true
					end
					if e.key == "Tab" and e.alt and not e.cmd and not e.ctrl and mission_on() then
						step_size(if e.shift then -1 else 1)
						return true
					end
					if e.key == "Tab" and e.shift and not e.cmd and not e.alt and not e.ctrl and mission_offered() then
						choose("mission", not mission_on())
						return true
					end
					if (e.key == "Tab" or e.key == "ArrowRight") and not e.shift and not e.cmd and not e.alt and not e.ctrl and accept_prediction() then
						return true
					end
					local q = question()
					if q and not q.inline then
						local d = string.match(e.key, "^(%d)$")
						if d and not has_text() and not e.cmd and not e.ctrl and not e.alt then
							local o = q.options[tonumber(d) :: number]
							if o and props.on_pick then
								props.on_pick(o.value)
							end
							return true
						end
						if e.key == "Escape" then
							if (q.page or 1) > 1 and props.on_back then
								props.on_back()
							elseif not can_answer() and props.on_close_question then
								props.on_close_question()
							end
							return true
						end
					end
					-- A bare Escape: the caller's first (stopping the agent, where
					-- settings say Escape does); else the keyboard goes back to
					-- the window, whose bare letters (the panel's B, F, T…, I
					-- to come back) work again, as vim's normal mode.
					if e.key == "Escape" and not e.shift and not e.cmd and not e.alt then
						if props.on_escape and props.on_escape() then
							return true
						end
						local el = field:peek()
						if el then
							el:blur()
							return true
						end
						return false
					end
					-- (⌘↩ under "mod_enter"; plain ↩ there breaks the line.)
					local enter_breaks = props.send_with ~= nil and props.send_with() == "mod_enter" and not e.cmd
					if e.key == "Enter" and not e.shift and not enter_breaks then
						if e.cmd and not has_text() and not has_cargo() and props.queue and props.on_queue_send then
							local list = props.queue:peek()
							local newest = list[#list]
							if newest then
								props.on_queue_send(newest.id)
								return true
							end
						end
						if stopping() then
							return true
						end
						send(if e.cmd and (props.send_with == nil or props.send_with() == "enter") then { inverted = true } else nil)
						return true
					end
					if e.key == "Enter" and (e.shift or enter_breaks) then
						local el = field:peek()
						if el then
							local a, b = el:selection_bytes()
							local from, to, text = nil, nil, nil
							if a and b then
								from, to, text = markdown.newline(value:peek(), a, b)
							end
							if from and to and text then
								el:set_selection_bytes(from, to)
								el:replace_selection(text)
								return true
							end
						end
					end
					return false
				end,
			}, { takes_paste = props.on_paste_image ~= nil or props.on_files ~= nil })),
		},
		-- The controls, on the pill's foot.
		ui.row {
			on_resize = measure(lead_seen, "w"),
			absolute = true,
			left = by_open(INSET_LINE, INSET_OPEN),
			bottom = by_open(INSET_LINE, INSET_OPEN),
			items = "center",
			gap = "$space.2",
			ui.show(function()
				return not asking()
			end, attach),
		},
		if mission
			then ui.div {
				absolute = true,
				left = by_open(INSET_LINE, INSET_OPEN),
				right = by_open(INSET_LINE, INSET_OPEN),
				bottom = by_open(ONE_LINE, actions() + 4),
				h = OPTION_H,
				pointer_events = "none",
				ui.presence(function(): string?
					return if options_room() > 0 then "on" else nil
				end, mission_options, {
					w_full = true,
					h_full = true,
					pointer_events = "none",
					enter = motion.transition({ opacity = { 0, 1 }, duration = 150, ease = motion.EASE_OUT }),
					exit = motion.transition({ opacity = 0, duration = 150, ease = motion.EASE_OUT }),
				}),
			}
			else nil,
		voice_track(),
		ui.row {
			on_resize = measure(trailing_seen, "w"),
			absolute = true,
			right = by_open(INSET_LINE, INSET_OPEN),
			-- (Its row is 32: the control centred in it.)
			bottom = by_open(INSET_LINE - 2, INSET_OPEN - 2),
			h = 32,
			items = "center",
			gap = "$space.2",
			ui.show(asking, ask_controls()),
			ui.show(function()
				return not asking()
			end, ui.row {
				items = "center",
				gap = "$space.2",
				if mission then ui.show(mission_offered, ui.show(function(): boolean
					return narrow() or mission_on()
				end, mission_chip(true), mission_chip(false))) else nil,
				if spoken then spoken.mic() else ui.show(function(): boolean
					return dictating() or (props.on_dictate ~= nil and voice_on:get() ~= false)
				end, mic),
				ui.show(stopping, stop_button),
				ui.show(resuming, resume_button),
				ui.show(function()
					return not stopping() and not resuming()
				end, send_menu or send_button),
			}),
		},
		-- Files over it: the pill says what a drop does, over everything, as
		-- Zeron's drop overlay does (shell.rs `attachment_drop_overlay`): the
		-- scrim, the words in the text's ink, there while files are over it.
		-- (Not when the caller covers more than the pill with its own.)
		if props.drop_overlay ~= false
			then DropOverlay {
				shown = function(): boolean
					return dropping:get()
				end,
			}
			else nil,
		if props.drop_ring
			then ui.show(
				props.drop_ring,
				ui.div {
					id = "composer-drop-ring",
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					rounded = "$zeron.composer.radius",
					border = 1,
					border_dash = { 2, 1 },
					border_color = "$accent",
					pointer_events = "none",
				}
			)
			else nil,
		if props.ring
			then ui.div {
				id = "composer-ring",
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				rounded = "$zeron.composer.radius",
				border = 1,
				border_color = "$accent",
				opacity = props.ring,
				pointer_events = "none",
			}
			else nil,
	}

	local footer: Node? = nil
	-- (Whether the footer sits on its tray: set as it's made, read by the
	-- tray behind the pill.)
	local footer_on_tray: (() -> boolean)? = nil
	do
		local left: { Child } = {}
		local over_art = props.over_art
		-- Over art, the footer sits on a tray (the pill's glass under it).
		local function on_tray(): boolean
			return over_art ~= nil and over_art()
		end
		footer_on_tray = on_tray
		-- The access mode first, then where it works.
		if access then
			-- (Out of plugins' reach: it says what the agent may do unasked.)
			table.insert(left, ui.div { on_resize = measure(access_w, "w"), shrink = 0, hook = false, access })
		end
		if props.branch then
			local checkout = props.checkout
			local picker_corridor = if checkout or props.device or props.project then Menu.corridor() else nil
			-- Built for each chip it heads (a node lives in one place).
			local function head_node(): Node?
				return if picker_corridor
					then work_in(
						picker_corridor,
						props.project,
						props.projects :: any,
						props.on_new_project,
						checkout,
						props.device,
						props.devices :: any,
						props.reach,
						props.reach_default
					)
					else nil
			end
			-- In a project, its refs: the branch chip, its search and its
			-- branches. With none, no refs to pick: the chip says so (a folder,
			-- "No project"), and opens on where to work alone. One dropdown
			-- either way, so its panel stays open as the project changes.
			local project = props.project
			local function in_project(): boolean
				return project == nil or project:get() ~= NO_PROJECT
			end
			-- The project chosen, as the projects list it (nil: none, or
			-- none named: a caller with no projects).
			local function chosen_project(): Project?
				if not project or not props.projects or not in_project() then
					return nil
				end
				local v = project:get()
				for _, pr in list_of(props.projects) :: { Project } do
					if pr.value == v then
						return pr
					end
				end
				return nil
			end
			-- The branch's name as its row has it, else as it is (its list
			-- still coming), else "No ref".
			local branch_state = props.branch :: State<string?>
			local function branch_name(): string
				local v = branch_state:get()
				for _, item in list_of(props.branches) :: { Dropdown.Item } do
					if item.value == v then
						return item.label
					end
				end
				return v or locale.s("ds.composer.branch.no_ref")
			end
			-- Where it runs off the branch: Cloud's machine, a worktree, or
			-- (nil) the project's own checkout.
			local function runs_in(): Icon.Name?
				if on_cloud(props.device, props.devices) then
					return "cloud"
				end
				local chosen = chosen_project()
				if chosen and chosen.plain then
					return nil
				end
				return if checkout and checkout:get() == "local" then nil else "worktree"
			end
			local function folded(): boolean
				return where_folded:get()
			end
			-- The device chosen, by name, leading the chip.
			local function chosen_device(): string?
				if not props.device or not props.devices then
					return nil
				end
				local v = props.device:get()
				for _, d in list_of(props.devices) :: { Device } do
					if d.value == v then
						return d.label
					end
				end
				return nil
			end
			-- The chip: [glyph] device › project › branch, washed under the
			-- pointer and while its panel is open, as a chip is.
			local function chip(menu: Dropdown.Menu, label: Message | () -> string, place: Place): Node
				return ui.button {
					label = label :: any,
					h = CHIP_H,
					px = "$zeron.space.tight",
					gap = "$zeron.space.tight",
					items = "center",
					min_w = 0,
					rounded = CHIP_RADIUS,
					text_size = "$font.size.sm",
					weight = "$font.weight.medium",
					bg = function(): string
						return if menu.open:get() then "$hover" else "#00000000"
					end,
					color = "$text.tertiary",
					hover = { bg = "$hover", color = "$text.secondary" },
					active = { bg = "$pressed", color = "$text.secondary" },
					on_click = menu.toggle,
					table.unpack((if props.place then props.place.line else place_line)(place)),
				}
			end
			local picker = Dropdown {
				value = props.branch,
				label = locale.t("ds.composer.branch.label") :: any,
				-- (A string: Dropdown names its field by it only so.)
				search = locale.s("ds.composer.branch.search"),
				items = (props.branches or {}) :: any,
				empty = props.branches_empty,
				list_when = in_project,
				width = if props.place and props.place.width then props.place.width else 280,
				placement = if props.place then { side = side(), align = "start", offset = 8 } else nil,
				corridor = picker_corridor,
				head = if props.place and props.place.head then props.place.head(head_node(), false) else head_node(),
				trigger = function(menu: Dropdown.Menu): Node
					return chip(menu, locale.t("ds.composer.branch.label"), {
						device = chosen_device,
						project = chosen_project,
						in_project = in_project,
						branch = branch_name,
						glyph = runs_in,
						folded = folded,
						on_measures = place_measures,
					})
				end,
			}
			-- An existing chat's: where it works, said; its panel says so too
			-- (nothing there to change, as a chat can't move), but for what a
			-- Cloud chat's machine reaches.
			local fixed = props.branch_fixed
			local static_corridor = if fixed then Menu.corridor() else nil
			local static: Node? = if fixed and static_corridor
				then Dropdown {
					value = ui.use_state(nil :: string?),
					label = locale.t("ds.composer.branch.label") :: any,
					items = {},
					search = false,
					list_when = function(): boolean
						return false
					end,
					width = if props.place and props.place.width then props.place.width else 280,
					placement = if props.place then { side = side(), align = "start", offset = 8 } else nil,
					corridor = static_corridor,
					head = if props.place and props.place.head
						then props.place.head(fixed_work_in(static_corridor, fixed, props.on_reach), true)
						else fixed_work_in(static_corridor, fixed, props.on_reach),
					trigger = function(menu: Dropdown.Menu): Node
						return chip(menu, function(): string
							local f = fixed()
							return locale.s("ds.composer.branch.fixed", { name = if f and f.name then f.name else "" })
						end, {
							device = function(): string?
								local f = fixed()
								return if f then f.device else nil
							end,
							project = function(): Project?
								local f = fixed()
								if f and f.project then
									return { value = f.project, label = f.project, hue = f.hue, src = f.src, emoji = f.emoji }
								end
								return nil
							end,
							in_project = function(): boolean
								return true
							end,
							branch = function(): string
								local f = fixed()
								return if f and f.name then f.name else locale.s("ds.composer.branch.no_ref")
							end,
							-- Where it runs off the branch: Cloud's machine, a
							-- worktree, or the project's own folder.
							glyph = function(): Icon.Name?
								local f = fixed()
								if f and f.cloud then
									return "cloud"
								end
								return if f and f.worktree then "worktree" else nil
							end,
							folded = folded,
							on_measures = place_measures,
						})
					end,
				}
				else nil
			table.insert(
				left,
				ui.row {
					min_w = 0,
					if static
						then ui.show(function(): boolean
							return (fixed :: any)() ~= nil
						end, static, picker)
						else picker,
				}
			)
		end
		-- The plan of the account the chosen model's agent is using (ModelPicker's `accounts`).
		local function plan(): context_usage.Plan?
			local v = props.model:get()
			if not props.accounts or not v then
				return nil
			end
			local m: any = nil
			for _, it in list_of(props.models) do
				if it.value == v then
					m = it
				end
			end
			if not m then
				return nil
			end
			local a: any = nil
			for _, it in props.accounts(m.harness, m.value) or {} do
				if it.active then
					a = it
				end
			end
			if not a or not a.windows or #a.windows == 0 then
				return nil
			end
			local agent: any = { id = m.harness, label = m.harness }
			for _, h in list_of(props.harnesses) do
				if h.id == m.harness then
					agent = h
				end
			end
			return { agent = agent, plan = a.plan, windows = a.windows }
		end
		local function working(): boolean
			return props.running ~= nil and props.running:get()
		end
		local readout: context_usage.Compaction? = if props.compaction and props.compaction.next then props.compaction else nil
		local function context_card(): Node
			return context_usage.Card {
				usage = props.usage or function(): Usage?
					return nil
				end,
				stats = props.stats,
				working = working,
				plan = plan,
				compaction = readout,
			}
		end
		footer = ui.row {
			id = props.toolbar_id,
			relative = true,
			h = 24,
			-- On the tray: a tight step under the pill and above the tray's
			-- foot (the pill's full control inset read too airy there), and
			-- the pill's controls' inset from its sides, lined up with + and
			-- Send.
			mt = function(): any
				return if on_tray() then `${TRAY_GAP}` else "$space.2"
			end :: any,
			mb = function(): any
				return if on_tray() then `${TRAY_GAP}` else 0
			end :: any,
			px = function(): any
				return if on_tray() then ui.raw(TRAY_INSET, "the pill's controls' inset") else "$zeron.space.snug"
			end :: any,
			items = "center",
			gap = "$space.1",
			-- Its blank room, between and beside its controls: the draft's,
			-- as the pill's is.
			ui.div {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				focus_on_press = false,
				on_press = to_draft,
			},
			-- Clipped: past every fold, it gives way under the right group
			-- rather than running beneath it.
			ui.row {
				hook = "chat.composer.toolbar.start",
				-- (Its blank room passes the press on, to the draft's;
				-- its controls take their own.)
				pointer_events = "none",
				gap = "$space.1",
				items = "center",
				min_w = 0,
				grow = 1,
				overflow = "hidden",
				table.unpack(left),
			},
			if props.footer_status ~= false
				then ui.show(function(): boolean
					return props.footer_git == nil or props.footer_git()
				end, ui.row { class = "composer-footer-status", items = "center", shrink = 0 })
				else nil,
			ui.row {
				hook = "chat.composer.toolbar.end",
				pointer_events = "none",
				on_resize = measure(right_w, "w"),
				items = "center",
				shrink = 0,
				ui.row { ref = model_chip, on_resize = measure(model_w, "w"), items = "center", shrink = 0, model },
				context_usage.PlanChip { plan = plan, card = context_card(), side = side },
				if props.usage
					then context_usage.Chip {
						usage = props.usage,
						stats = props.stats,
						working = working,
						plan = plan,
						compaction = readout,
						side = side,
						sized = sized,
					}
					elseif props.context then ring(props.context)
					else nil,
			},
		}
	end

	-- The deck (1B): the queue and the plan only, the composer's own top, and
	-- folded a pill over it. What runs and what's asked are the pill row's.
	local trays: Node? = nil
	local tray_pill: Node? = nil
	local deck_folded: () -> boolean = function()
		return false
	end
	local deck_left: () -> number? = function()
		return nil
	end
	local deck_crowded: () -> boolean = function()
		return false
	end
	local side_tab_w = kept("side_tab_w", 0)
	-- The side chat's tab, its inset and a gap: the room the folded pill keeps clear of at the right.
	local function tab_room(): number
		local tab = props.side_tab
		local w = side_tab_w:get()
		return if tab and tab.shown() and w > 0 then 16 + w + deck.PILL_PAIR_GAP else 0
	end
	-- The same for the pill row, before the tab has said its width.
	local function row_tab_room(): number
		local tab = props.side_tab
		if not tab or not tab.shown() then
			return 0
		end
		local room = tab_room()
		return if room > 0 then room else 112
	end
	-- How far the pill row's pills reach: 0 with none (the empty slots' gaps alone reach less than a pill, which is as wide as it is tall).
	local function pills_reach(): number
		local reach = if props.pills_reach then props.pills_reach() else 0
		return if reach >= 28 then reach else 0
	end
	-- A notice marked `alert` (a Cloud machine's state) is the deck's first
	-- alert, in its tone, as upstream's deck says every notice; it goes only as
	-- what it says is over, unless it says it may be let go.
	local NOTICE = "\0notice"
	local alerts: any = props.alerts
	if props.notice then
		local notice = props.notice
		alerts = ui.computed(function(): { deck.Alert }
			local out: { deck.Alert } = {}
			local n = notice:get()
			if n and n.alert then
				local tone: deck.AlertTone = if n.tone == "danger" then "danger" elseif n.tone == "warning" then "warning" else "info"
				table.insert(out, {
					id = NOTICE,
					tone = tone,
					title = n.text,
					action = n.action,
					spinner = n.spinner,
					dismissable = n.dismissable == true,
					quiet = n.quiet == true,
				})
			end
			if props.alerts then
				for _, x in props.alerts:get() do
					table.insert(out, x)
				end
			end
			return out
		end)
	end
	if props.queue or props.todos or alerts then
		trays, tray_pill, deck_folded, deck_left, deck_crowded = deck.parts {
			queue = props.queue,
			can_steer = props.can_steer,
			on_queue_send = props.on_queue_send,
			on_queue_steer_all = props.on_queue_steer_all,
			queue_held = props.queue_held,
			composer_empty = function(): boolean
				return not has_text() and not has_cargo()
			end,
			pictures = props.queue_pictures,
			on_queue_edit = props.on_queue_edit,
			on_queue_remove = props.on_queue_remove,
			on_queue_reorder = props.on_queue_reorder,
			on_queue_save = props.on_queue_save,
			on_queue_cancel = props.on_queue_cancel,
			todos = props.todos,
			live = function()
				return running ~= nil and running:get()
			end,
			on_dismiss_todos = props.on_dismiss_todos,
			open = props.tray :: any,
			narrow = narrow,
			aside = props.aside,
			alerts = alerts,
			on_alert_action = function(id: string)
				if id == NOTICE then
					if props.on_notice_action then
						props.on_notice_action()
					end
				elseif props.on_alert_action then
					props.on_alert_action(id)
				end
			end,
			on_dismiss_alert = function(id: string)
				if id == NOTICE then
					if props.on_dismiss_notice then
						props.on_dismiss_notice()
					end
				elseif props.on_dismiss_alert then
					props.on_dismiss_alert(id)
				end
			end,
			on_pill_width = props.on_pill_width,
			width = function(): number
				return pill_w:get()
			end,
			clear_right = tab_room,
			-- ("Scroll to end" stands beside the folded pill only with no pill row: with one, it stands over the row.)
			pairs = function(): boolean
				return pills_reach() <= 0
			end,
			pill_w = kept("deck_pill_w", 0),
		}
	end
	-- The pill row rises over the folded pill where its pills would meet it,
	-- and over the side chat's tab where they would run under it. The
	-- caller's transcript keeps the room (`on_lift`): the row's own while it
	-- has pills, the rise, and the folded pill's line again when "Scroll to
	-- end" has no room beside it (it stands over the pill, then).
	local LIFT = deck.PILL_H + deck.PILL_GAP
	local ROW_ROOM = 34
	local lift = ui.computed(function(): number
		if not props.pills_reach then
			return if deck_folded() then LIFT else 0
		end
		local reach = pills_reach()
		if reach <= 0 then
			return 0
		end
		local room = row_tab_room()
		local w = pill_w:get()
		if room > 0 and w > 0 and reach >= w - room - 0.5 then
			return LIFT
		end
		if not deck_folded() then
			return 0
		end
		local left = deck_left()
		return if left and reach + deck.PILL_PAIR_GAP > left then LIFT else 0
	end)
	if props.on_lift then
		local report = props.on_lift
		ui.effect(function()
			local own = if pills_reach() > 0 then ROW_ROOM + (if mission_on() then 4 else 0) else 0
			report(lift:get() + own + (if deck_crowded() then LIFT else 0))
		end)
	end

	-- The side chat's tab, behind the pill's top right corner, tucked 26 behind it.
	local function side_tab(): Node?
		local tab = props.side_tab
		if not tab then
			return nil
		end
		return ui.show(function(): boolean
			return tab.shown()
		end, ui.row {
			w_full = true,
			justify = "end",
			shrink = 0,
			pointer_events = "none",
			pr = ui.raw(16, "gpui's side chat tab"),
			-- (Taking no room: nothing under it moves as it comes.)
			h = 42,
			mb = ui.raw(-42, "its own height"),
			y = -24,
			ui.button(glass.fill {
				id = "composer-side-chat",
				on_resize = measure(side_tab_w, "w"),
				label = locale.t("ds.composer.side_chat"),
				tooltip = locale.s("ds.composer.side_chat_tip"),
				pointer_events = "auto",
				h = 42,
				px = ui.raw(8, "gpui's side chat tab"),
				pb = ui.raw(18, "gpui's side chat tab"),
				gap = ui.raw(5, "gpui's side chat tab"),
				items = "center",
				shrink = 0,
				rounded_tl = ui.raw(10, "gpui's side chat tab"),
				rounded_tr = ui.raw(10, "gpui's side chat tab"),
				border = 1,
				border_sides = { 1, 1, 0, 1 },
				border_color = function(): string
					return if tab.open() then "$accent" else "$zeron.composer.tray.edge"
				end,
				color = function(): string
					return if tab.open() then "$text.primary" else "$text.tertiary"
				end,
				hover = { opacity = 0.85 },
				on_click = tab.on_click,
				Icon { name = "chat-round-line", size = 12 },
				ui.show(function(): boolean
					return tab.status() ~= nil
				end, ui.div {
					w = 6,
					h = 6,
					shrink = 0,
					rounded = "$radius.full",
					bg = function(): string
						return tab.status() or "#00000000"
					end,
				}),
				ui.text { locale.t("ds.composer.side_chat"), shrink = 0, wrap = false, text_size = "$font.size.xs" },
				ui.text {
					function(): string
						return tab.hint() or ""
					end,
					shrink = 0,
					text_size = "$font.size.xs",
					color = "$text.disabled",
				},
			}),
		})
	end
	local function pill_row(): Node?
		if not props.pills then
			return nil
		end
		return ui.row {
			w_full = true,
			shrink = 0,
			pointer_events = "none",
			h = 28,
			mb = ui.raw(-28, "its own height"),
			y = ui.tween(ui.computed(function(): number
				return -34 - lift:get()
			end), { duration = 180, ease = "out(3)" }),
			-- (Raised, it stands over the tab: the composer's whole width.)
			pr = if props.side_tab
				then function(): any
					return if lift:get() > 0 then 0 else ui.raw(row_tab_room(), "clear of the side chat's tab")
				end :: any
				else nil,
			props.pills,
		}
	end
	local function caption_line(): Node?
		local caption = props.caption
		if not caption then
			return nil
		end
		return ui.show(function(): boolean
			return caption() ~= nil
		end, ui.text {
			function(): string
				return caption() or ""
			end,
			mx = ui.raw(8, "gpui's caption"),
			mb = ui.raw(6, "gpui's caption"),
			y = risen(),
			wrap = true,
			text_size = ui.raw(11, "gpui's caption"),
			line_height = 14,
			color = "$text.disabled",
		})
	end

	-- The pill (the mentions' popover anchored on it: its panel opens at
	-- the caret inside), its trays behind, the footer under.
	local function dimmed(): number
		return if disabled() then (ui.theme.get("zeron.disabled") :: number?) or 0.4 else 1
	end
	local body = ui.column {
		w_full = true,
		relative = true,
		opacity = dimmed,
		side_tab(),
		caption_line(),
		-- The tray (over a wallpaper): the pill's glass continued under the
		-- footer, tucked behind the pill (its top hidden under it, its sides
		-- the pill's), so the chips sit on the composer's surface rather than
		-- on the art. They sit as far in from its sides as the pill's own
		-- controls sit in it (TRAY_INSET), a tight step (TRAY_GAP) below the
		-- pill and above its foot; its height is theirs (tray_h), its corner
		-- the trays'.
		ui.presence(function(): string?
			return if footer_on_tray and footer_on_tray() then "tray" else nil
		end, function(): Node
			return ui.div(glass.fill {
				class = "composer-tray",
				absolute = true,
				left = 0,
				right = 0,
				bottom = 0,
				h = tray_h,
				pointer_events = "none",
				-- Its corner at its foot only, its top square, and no edge of
				-- its own anywhere: it is the pill's glass continued (the pill
				-- keeps its edge). A rounded top, or a hairline, showed a second
				-- curve against the pill's own.
				rounded = "$zeron.composer.tray.radius",
				rounded_tl = 0,
				rounded_tr = 0,
			})
		end, {
			absolute = true,
			left = 0,
			right = 0,
			bottom = 0,
			h = tray_h,
			pointer_events = "none",
			enter = { opacity = { 0, 1 }, duration = 220, ease = "out(3)" },
			exit = { opacity = 0, duration = 160 },
		}),
		-- The frame: the pill's glass, edge and shadow, round the deck (what
		-- waits on the agent, the composer's own top) and the pill, so the two
		-- read as one surface growing upward.
		ui.column {
			w_full = true,
			shrink = 0,
			relative = true,
			-- (The glass is a layer behind what's in it, not this column's own:
			-- a backdrop blur on the column took in its children too, blurring
			-- the draft and its controls.)
			ui.div(glass.fill {
				absolute = true,
				left = 0,
				right = 0,
				top = 0,
				bottom = 0,
				pointer_events = "none",
				rounded = "$zeron.composer.radius",
				border = 1,
				border_color = "$zeron.composer.edge",
				shadow = function()
					return if material.see_through() then "$zeron.composer.rest" else "$zeron.composer.shadow"
				end,
			}),
			if mission
				then ui.div {
					id = "composer-mission-ring",
					absolute = true,
					left = 0,
					right = 0,
					top = 0,
					bottom = 0,
					pointer_events = "none",
					rounded = "$zeron.composer.radius",
					border = 1,
					border_color = "$accent",
					shadow = "$zeron.composer.mission.ring",
					bg = "$zeron.composer.mission.wash",
					opacity = ui.tween(mission_lit, fade(220, MISSION_EASE)),
				}
				else nil,
			trays,
			ui.popover(m.popover(surface)),
			if mission
				then ui.presence(function(): string?
					return if mission_on() then "on" else nil
				end, mission_label, {
					absolute = true,
					left = ui.raw(26, "the mockup's label"),
					top = -9,
					h = 18,
					enter = motion.transition({ opacity = { 0, 1 }, y = { 3, 0 }, duration = 200, ease = MISSION_EASE }),
					exit = motion.transition({ opacity = 0, y = 3, duration = 120, ease = motion.EASE_OUT }),
				})
				else nil,
		},
		footer,
	}

	-- The pill row and the folded pill stand over all of it, the notice
	-- line and the compaction's cards included, so neither covers those.
	return ui.column {
		w_full = true,
		gap = 0,
		relative = true,
		if props.pills then ui.div { w_full = true, h = 0, shrink = 0, opacity = dimmed, y = risen(), pill_row() } else nil,
		if props.panel then ui.div { w_full = true, h = 0, shrink = 0, relative = true, props.panel } else nil,
		ui.column {
			w_full = true,
			y = risen(),
			props.lead,
			if props.notice
				then notice_line(ui.computed(function(): Notice?
					local n = (props.notice :: State<Notice?>):get()
					return if n and n.alert then nil else n
				end), props.on_notice_action, props.on_dismiss_notice, function(): boolean
					return props.side_tab ~= nil and props.side_tab.shown()
				end)
				else nil,
			if props.compaction then Compaction.Chip { label = props.compaction.label } else nil,
			if props.compaction
				then Compaction.Resume {
					offer = props.compaction.resume,
					on_compact = props.compaction.on_resume_compact,
					on_keep = props.compaction.on_resume_keep,
				}
				else nil,
		},
		body,
		-- Folded, what waits on the agent: a pill floating just over the
		-- composer's middle, out of the layout (the conversation shows under
		-- it, as under "Scroll to end", which it moves aside for).
		if tray_pill
			then ui.row {
				absolute = true,
				left = 0,
				right = 0,
				justify = "center",
				top = ui.raw(-(deck.PILL_H + deck.PILL_GAP), "the pill's height and its gap over everything above the composer"),
				y = risen(),
				h = deck.PILL_H,
				pointer_events = "none",
				opacity = dimmed,
				tray_pill,
			}
			else nil,
	}
end)
