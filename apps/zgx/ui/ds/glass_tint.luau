local M = {}

M.FULL = 40
M.LEAST = 0.25

function M.clarity(blur: number?): number
	if type(blur) ~= "number" or blur >= M.FULL then
		return 1
	end
	return M.LEAST + (1 - M.LEAST) * math.max(blur, 0) / M.FULL
end

function M.thicker(tint: string, keep: number): string?
	local rgb, a = string.match(tint, "^#(%x%x%x%x%x%x)(%x%x)$")
	if not rgb then
		return nil
	end
	local opacity = (tonumber(a, 16) :: number) / 255
	local thick = 1 - (1 - opacity) * math.clamp(keep, 0, 1)
	return string.format("#%s%02x", rgb, math.floor(thick * 255 + 0.5))
end

function M.tuned(tint: string, coverage: number, dim: number?): string?
	local r, g, b = string.match(tint, "^#(%x%x)(%x%x)(%x%x)")
	if not r then
		return nil
	end
	local alpha = if dim then 1 - (1 - coverage) * dim else coverage
	local scale = coverage / math.max(alpha, 0.001)
	if not dim then
		scale = 1
	end
	local function ch(hex: string): number
		return math.floor((tonumber(hex, 16) :: number) * scale + 0.5)
	end
	return string.format("#%02x%02x%02x%02x", ch(r), ch(g), ch(b), math.floor(alpha * 255 + 0.5))
end

return M
