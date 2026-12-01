local motion = require("@ds/motion")

local M = {}

local BLINK_EVERY, BLINK_MS, PHASES = 900, 130, 6
M.blinking = ui.state("bots_blinking", -1)

function M.blink()
	if motion.reduced_now() then
		return
	end
	local phase = 0
	ui.every(BLINK_EVERY, function()
		phase = (phase + 1) % PHASES
		M.blinking:set(phase)
		ui.after(BLINK_MS, function()
			M.blinking:set(-1)
		end)
	end)
end

function M.phase(name: string?): number
	return #(name or "") % PHASES
end

-- Blob shapes from Bots for BB (prakashchokalingam/bb-plugin-bots, MIT, (c) 2026 Prakash Chokalingam)
local PATHS: { [string]: string } = {
	round = "M50 8 C76 7 92 25 92 50 C92 76 76 91 50 92 C24 93 8 75 8 50 C8 25 24 9 50 8Z",
	flower = "M50 9 C61 -1 70 11 70 20 C82 15 91 24 86 36 C100 42 99 55 87 61 C92 74 82 83 70 79 C66 94 54 98 46 87 C35 98 23 91 25 79 C11 83 4 72 12 61 C0 53 3 41 15 36 C10 23 20 15 31 20 C33 8 42 3 50 9Z",
	star = "M50 5 Q56 5 60 19 L64 30 L77 22 Q88 16 85 30 L81 42 L94 48 Q102 53 90 60 L79 65 L82 80 Q83 91 72 85 L61 78 L54 92 Q49 101 43 91 L37 78 L23 85 Q13 89 17 77 L21 65 L8 59 Q-1 53 10 47 L21 42 L16 28 Q13 17 25 23 L37 30 L42 16 Q45 5 50 5Z",
	cloud = "M21 76 C3 75 2 50 19 44 C15 25 34 16 46 26 C56 9 80 16 81 34 C99 37 101 60 87 70 C84 81 70 83 62 79 C49 86 37 83 31 78 Z",
	heart = "M50 87 C44 83 9 62 9 38 C9 13 36 8 50 28 C64 8 91 13 91 38 C91 62 56 83 50 87Z",
	shield = "M50 8 Q68 17 85 18 Q89 19 89 26 L88 51 Q87 73 53 91 Q50 93 47 91 Q13 73 12 51 L11 26 Q11 19 15 18 Q32 17 50 8Z",
	hexagon = "M34 10 Q38 8 42 8 L58 8 Q62 8 66 10 L85 22 Q90 25 90 31 L90 69 Q90 75 85 78 L66 90 Q62 92 58 92 L42 92 Q38 92 34 90 L15 78 Q10 75 10 69 L10 31 Q10 25 15 22Z",
	sun = "M50 5 Q55 5 58 16 Q62 23 69 16 Q77 10 80 16 Q84 20 80 29 Q79 35 88 36 Q99 38 95 46 Q94 50 87 54 Q82 59 89 66 Q95 74 88 78 Q84 81 76 78 Q69 77 66 86 Q62 97 55 92 Q50 88 46 93 Q38 97 35 86 Q32 78 25 80 Q15 83 13 76 Q11 71 17 64 Q22 58 13 54 Q4 49 7 42 Q9 37 18 36 Q26 35 22 27 Q18 17 25 15 Q30 13 37 20 Q43 24 45 14 Q46 5 50 5Z",
}

M.SHAPES = { "round", "flower", "star", "cloud", "heart", "shield", "hexagon", "sun" }
M.COLORS = { "violet", "blue", "red", "green", "yellow", "pink" }
local HEX: { [string]: string } = {
	violet = "#a78bfa",
	blue = "#60a5fa",
	red = "#fb927c",
	green = "#4ade80",
	yellow = "#fbbf24",
	pink = "#f472b6",
}

export type Look = { frame: string?, color: string?, image: string? }

function M.hex(color: string?): string
	return HEX[color or ""] or HEX.violet
end

function M.random(): Look
	return { frame = M.SHAPES[math.random(1, #M.SHAPES)], color = M.COLORS[math.random(1, #M.COLORS)] }
end

local function channel(hex: string, at: number): number
	local c = (tonumber(string.sub(hex, at, at + 1), 16) or 0) / 255
	return if c <= 0.03928 then c / 12.92 else ((c + 0.055) / 1.055) ^ 2.4
end

local function eyes(hex: string): string
	local l = 0.2126 * channel(hex, 2) + 0.7152 * channel(hex, 4) + 0.0722 * channel(hex, 6)
	return if l > 0.18 then "#17131f" else "#ffffff"
end

function M.svg(look: Look, blind: boolean?): string
	local fill = M.hex(look.color)
	local eye = eyes(fill)
	local path = PATHS[look.frame or ""] or PATHS.round
	local pair = if blind then "" else `<ellipse cx="40" cy="50" rx="4" ry="6" fill="{eye}"/><ellipse cx="60" cy="50" rx="4" ry="6" fill="{eye}"/>`
	return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="{path}" fill="{fill}"/>{pair}</svg>`
end

local function Eyes(size: number, look: () -> Look, phase: number): Node
	local function eye(cx: number): Node
		return ui.div {
			absolute = true,
			left = (cx - 4) / 100 * size,
			top = 0.44 * size,
			w = 0.08 * size,
			h = 0.12 * size,
			rounded = "$radius.full",
			bg = function(): any
				return ui.raw(eyes(M.hex(look().color)), "the blob's eyes")
			end,
		}
	end
	return ui.div {
		absolute = true,
		left = 0,
		top = 0,
		w = size,
		h = size,
		pointer_events = "none",
		scale_y = ui.tween(
			ui.computed(function(): number
				return if M.blinking:get() == phase then 0.12 else 1
			end),
			{ duration = 90, ease = "outQuad" }
		),
		eye(40),
		eye(60),
	}
end

-- Decoded here: an image avatar arrives as a `data:` URL, which `ui.image` would read as a file's path.
local decoded: { [string]: any } = {}
local waiting: { [string]: { (any) -> () } } = {}
local function bitmap(url: string, got: (any) -> ())
	if decoded[url] then
		got(decoded[url])
		return
	end
	if waiting[url] then
		table.insert(waiting[url], got)
		return
	end
	local base64 = string.match(url, "^data:image/[%w.+-]+;base64,(.+)$")
	if not base64 then
		return
	end
	waiting[url] = { got }
	ui.decode_image(base64):after(function(b: any)
		decoded[url] = b
		local all = waiting[url] or {}
		waiting[url] = nil
		for _, f in all do
			f(b)
		end
	end, function()
		waiting[url] = nil
	end)
end

M.Avatar = ui.component(function(props: { look: Look | (() -> Look), size: number, id: string?, blinks: number? }): Node
	local size = props.size
	local function look(): Look
		local l = props.look
		return (if type(l) == "function" then l() else l) or {}
	end
	local shown = ui.use_state(nil :: any)
	ui.effect(function()
		local image = look().image
		if not image or image == "" then
			shown:set(nil)
			return
		end
		bitmap(image, function(b: any)
			if look().image == image then
				shown:set(b)
			end
		end)
	end)
	return ui.div {
		id = props.id,
		w = size,
		h = size,
		shrink = 0,
		aria_hidden = true,
		ui.presence(function(): string
			return if shown:get() then look().image or "" else ""
		end, function(image: string): Node
			if image ~= "" then
				return ui.div {
					w = size,
					h = size,
					rounded = "$radius.full",
					overflow = "hidden",
					ui.image { src = shown:peek(), w = size, h = size, fit = "cover", aria_hidden = true },
				}
			end
			local blob = ui.svg {
				src = function(): string
					return "code:" .. M.svg(look(), props.blinks ~= nil)
				end,
				w = size,
				h = size,
				aria_hidden = true,
			}
			if props.blinks == nil then
				return blob
			end
			return ui.div { relative = true, w = size, h = size, blob, Eyes(size, look, props.blinks) }
		end, { w = size, h = size }),
	}
end)

return M
