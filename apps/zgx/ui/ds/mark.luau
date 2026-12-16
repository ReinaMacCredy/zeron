export type Name =
	"claude"
	| "openai"
	| "cursor"
	| "grok"
	| "devin"
	| "opencode"
	| "antigravity"
	| "pi"
	| "omp"
	| "hermes"
	| "muse"
	| "fx"
	-- Model providers (an agent's accounts per provider, their API keys):
	-- one set, one ink each.
	| "provider-anthropic"
	| "provider-openai"
	| "provider-openrouter"
	| "provider-gemini"
	| "provider-xai"
	| "provider-deepseek"
	| "nvidia"
	| "moondream"
	| "cohere"

local FILES: { [Name]: string } = {
	claude = "claude-mark",
	openai = "openai-mark",
	cursor = "cursor-mark",
	grok = "grok-mark",
	devin = "devin-mark",
	opencode = "opencode-mark-dark",
	antigravity = "antigravity-mark.png",
	pi = "pi-mark",
	omp = "omp-mark",
	hermes = "hermes-mark",
	muse = "muse-mark",
	fx = "fx-mark",
	["provider-anthropic"] = "provider-anthropic",
	["provider-openai"] = "provider-openai",
	["provider-openrouter"] = "provider-openrouter",
	["provider-gemini"] = "provider-gemini",
	["provider-xai"] = "provider-xai",
	["provider-deepseek"] = "provider-deepseek",
	nvidia = "nvidia-mark",
	moondream = "moondream-mark",
	cohere = "cohere-mark",
}

local MONO: { [Name]: boolean } = {
	openai = true,
	grok = true,
	cursor = true,
	devin = true,
	hermes = true,
	fx = true,
	omp = true,
	["provider-anthropic"] = true,
	["provider-openai"] = true,
	["provider-openrouter"] = true,
	["provider-gemini"] = true,
	["provider-xai"] = true,
	["provider-deepseek"] = true,
}


export type Props = { name: (Name | string | () -> (Name | string)?)?, size: number?, bare: boolean? }

local function registry(name: string): boolean
	return string.sub(name, 1, 4) == "acp."
end

local function file(name: string): string?
	local f = FILES[name :: Name]
	if not f then
		return nil
	end
	return if string.find(f, "%.%a+$") then `assets/icons/{f}` else `assets/icons/{f}.svg`
end

local function picture(name: string, side: number, tint: string?): Node?
	local src = file(name)
	if not src then
		return nil
	end
	if string.sub(src, -4) == ".png" then
		return ui.image { src = src, w = side, h = side, shrink = 0, fit = "contain" }
	end
	return ui.svg { src = src, tint = if MONO[name :: Name] then tint else nil, w = side, h = side, shrink = 0 }
end

-- (Loaded as it's drawn: `glyph` and `chip_icon` need nothing of a registry's.)
local function RegistryMark(props: any): Node
	return (require("@self/registry_mark") :: any)(props)
end

local function draw_bare(name: any, size: number): Node
	if type(name) ~= "string" or name == "" or registry(name) then
		return RegistryMark { harness = if type(name) == "string" then name else "", size = size, bare = true }
	end
	local node = picture(name, size, "currentColor")
	if node then
		return node
	end
	return RegistryMark { harness = name, size = size, bare = true }
end

local function draw_tiled(name: any, size: number): Node
	if type(name) ~= "string" or name == "" or registry(name) then
		return RegistryMark { harness = if type(name) == "string" then name else "", size = size }
	end
	local node = picture(name, size * 0.56, nil)
	if not node then
		return RegistryMark { harness = name, size = size }
	end
	return ui.column {
		w = size,
		h = size,
		-- (ds/look required here, not at the top: a test reads this module on
		-- its own, where look's own requires don't resolve.)
		rounded = function(): any
			return require("@ds/look").corner(function(): any
				return ui.raw(size * 0.25, "a mark tile's radius scales with it")
			end)()
		end,
		items = "center",
		justify = "center",
		bg = "$zeron.mark.bg",
		border = 1,
		border_color = "$zeron.mark.border",
		shadow = "$shadow.sm",
		node,
	}
end

-- (A span's icon takes a file, not a node: a thread chip's mark.)
local function glyph(name: string): (string?, boolean)
	if registry(name) or not FILES[name :: Name] then
		return nil, false
	end
	return file(name), MONO[name :: Name] == true
end

-- A span's icon of a mark at `size`: a one-ink mark in the text's ink. nil for a mark it hasn't.
local function chip_icon(name: string?, size: number, gap: number): { [string]: any }?
	local src, mono = nil, false
	if name then
		src, mono = glyph(name)
	end
	if not src then
		return nil
	end
	return { src = src, size = size, gap = gap, tint = if mono then "currentColor" else nil }
end

local function component(props: Props): Node
	local size = props.size or 40
	local name = props.name
	if props.bare then
		if type(name) ~= "function" then
			return draw_bare(name, size)
		end
		return ui.presence(function(): string
			local now = (name :: any)()
			return if type(now) == "string" then now else ""
		end, function(now: string): Node
			return draw_bare(now, size)
		end)
	end
	if type(name) == "function" then
		return ui.presence(function(): string
			local now = (name :: any)()
			return if type(now) == "string" then now else ""
		end, function(now: string): Node
			return draw_tiled(now, size)
		end)
	end
	return draw_tiled(name, size)
end

return setmetatable({ glyph = glyph, chip_icon = chip_icon }, {
	__call = function(_, props: Props): Node
		return component(props)
	end,
}) :: any
