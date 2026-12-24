-- crates/ui shell.rs `titlebar_nav_shift`.

local ds = require("@ds")
local motion = require("@ds/motion")
local route = require("@app/screens/shell/route")
local view = require("@app/screens/shell/view")
local fit = require("@app/screens/shell/fit")
local art = require("@app/screens/shell/art")

local M = {}

local CONTROL, GAP, PAST_NAV, PAST_EDGE = 24, 2, 20, 8
local PAST_TOGGLE = 2
local PAST_ISLAND = 6
-- The pinned tabs' tray, on the window's frame past the sidebar's toggle: a pin's width, the gap between two, and what stands round it.
M.PIN_W, M.PIN_GAP = 31, 3
local PAST_TRAY, OPTIONS_GAP = 8, 6
M.TRAY_SLIDE = { duration = 130, ease = "out(5)" }

-- (Read by what's beside it, which a `motion.tween` binding can't be.)
local function sliding(key: string, to: () -> number, timing: { duration: number, ease: string }?): State<number>
	local slide = timing or motion.sidebar
	local value = ui.state(key, to())
	local aim = value:peek()
	ui.effect(function()
		local goal = to()
		if aim == goal then
			return
		end
		aim = goal
		if motion.reduced_now() then
			value:set(goal)
		else
			anime.animate(value, { value = goal, duration = slide.duration, ease = slide.ease })
		end
	end)
	return value
end

local reveal = sliding("shell_top_bar_reveal", function(): number
	return if fit.current:get().sidebar and not view.collapsed:get() then 1 else 0
end)

-- (Told by screens/shell/session_tabs, which has them.)
M.pins = ui.state("shell_top_bar_pins", 0)
local tray = sliding("shell_top_bar_tray", function(): number
	local n = M.pins:get()
	return if n == 0 or art.expanded:get() then 0 else n * (M.PIN_W + M.PIN_GAP) - M.PIN_GAP
end, M.TRAY_SLIDE)
function M.tray_w(): number
	return tray:get()
end
-- (0 with no tray, 1 from its first pin on: what makes room for it comes in as it does.)
local function trayed(): number
	return math.clamp(tray:get() / M.PIN_W, 0, 1)
end

function M.wordmark(): number
	return reveal:get() * (1 - trayed())
end

local room = sliding("shell_top_bar_new_tab", function(): number
	return if route.chat:get().name == "home" then 0 else 1
end)
function M.new_tab(): number
	return room:get()
end

local function page_edge(): number
	return art.page_left:get()
end

-- (Over a new chat's wallpaper the toggle stands on its island, which the cove holds whole.)
local function island(): boolean
	return require("@app/screens/shell/frame").island()
end
function M.tray_x(): number
	return if island() then ds.TitleBar.toggle_island_end() + PAST_ISLAND else ds.TitleBar.nav_base()
end
local function cove_wall(): number
	local bare = if island() then ds.TitleBar.toggle_island_end() + PAST_ISLAND else ds.TitleBar.nav_base() - PAST_TOGGLE
	return bare + (M.tray_x() + PAST_TRAY - bare) * trayed() + tray:get()
end

-- With the sidebar open, a tray too long for its head runs on over the page: the card's corner gives way to it and to the view options past it.
local function past_options(): number
	return ds.TitleBar.nav_base() + tray:get() + OPTIONS_GAP + CONTROL + OPTIONS_GAP
end
local long = 0
local over = sliding("shell_top_bar_tray_over", function(): number
	-- (As it stood while the sidebar folds or opens: its edge passes the tray on the way.)
	if reveal:get() == 1 then
		long = if M.pins:get() > 0 and past_options() > art.card_left:get() then 1 else 0
	end
	return long
end)
-- (The sidebar clips its own "…" there: one on the bar opens its menu.)
M.options_open = ui.state("shell_top_bar_options", false)
function M.options_over(): boolean
	return over:get() > 0 and reveal:get() == 1
end
local function given(): number
	return over:get() * reveal:get()
end
local function corner(): number
	return math.max(past_options() - art.card_left:get(), 2 * require("@app/screens/shell/frame").NOTCH_RADIUS)
end

-- How far the page's corner and Back stand clear of what's on the frame: with pins at once, as the page's edge would carry them under the tray on its way.
local function clearing(): number
	return 1 - reveal:get() * (1 - trayed())
end

-- (The sidebar away, Back stands as far in from the cove's wall as the notch's wall stands past New tab.)
function M.nav_left(closed_up: number): number
	local shift = (cove_wall() + PAST_NAV - ds.TitleBar.nav_base()) * clearing()
	local open = page_edge() + PAST_EDGE + given() * (art.card_left:get() - page_edge() + corner() + PAST_NAV - PAST_EDGE)
	return math.max(closed_up + shift, open)
end

function M.cove(): (number, number)
	local left = art.card_left:get()
	return left, left + math.max(math.max(cove_wall() - left, 0) * clearing(), given() * corner())
end

function M.options_x(): number
	return math.max(page_edge() - PAST_EDGE - CONTROL, ds.TitleBar.nav_base(), if tray:get() > 0 then M.tray_x() + tray:get() + OPTIONS_GAP else 0)
end

function M.tabs_start(): number
	local nav = M.nav_left(ds.TitleBar.nav_base())
	-- (New tab's room whether it shows or not: the tabs hold still as it comes in on a new chat sent. Past it, the notch's flare.)
	return nav + CONTROL + GAP + CONTROL + GAP + CONTROL + PAST_NAV
end

return M
