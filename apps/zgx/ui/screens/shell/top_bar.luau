-- crates/ui shell.rs `titlebar_nav_shift`.

local ds = require("@ds")
local motion = require("@ds/motion")
local route = require("@app/screens/shell/route")
local view = require("@app/screens/shell/view")
local fit = require("@app/screens/shell/fit")
local art = require("@app/screens/shell/art")

local M = {}

local CONTROL, GAP, PAST_NAV, PAST_EDGE = 24, 2, 20, 8
M.PAST_NAV = PAST_NAV
local PAST_TOGGLE = 2
local PAST_ISLAND = 6

-- (Read by what's beside it, which a `motion.tween` binding can't be.)
local function sliding(key: string, to: () -> number): State<number>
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
			anime.animate(value, { value = goal, duration = motion.sidebar.duration, ease = motion.sidebar.ease })
		end
	end)
	return value
end

local reveal = sliding("shell_top_bar_reveal", function(): number
	return if fit.current:get().sidebar and not view.collapsed:get() then 1 else 0
end)
function M.reveal(): number
	return reveal:get()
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
local function cove_wall(): number
	if require("@app/screens/shell/frame").island() then
		return ds.TitleBar.toggle_island_end() + PAST_ISLAND
	end
	return ds.TitleBar.nav_base() - PAST_TOGGLE
end

-- (The sidebar away, Back stands as far in from the cove's wall as the notch's wall stands past New tab.)
function M.nav_left(closed_up: number): number
	local shift = cove_wall() + PAST_NAV - ds.TitleBar.nav_base()
	return math.max(closed_up + (1 - reveal:get()) * shift, page_edge() + PAST_EDGE)
end

function M.cove(): (number, number)
	local left = art.card_left:get()
	return left, left + math.max(cove_wall() - left, 0) * (1 - reveal:get())
end

function M.options_x(): number
	return math.max(page_edge() - PAST_EDGE - CONTROL, ds.TitleBar.nav_base())
end

function M.tabs_start(): number
	local nav = M.nav_left(ds.TitleBar.nav_base())
	-- (New tab's room whether it shows or not: the tabs hold still as it comes in on a new chat sent. Past it, the notch's flare.)
	return nav + CONTROL + GAP + CONTROL + GAP + CONTROL + PAST_NAV
end

return M
