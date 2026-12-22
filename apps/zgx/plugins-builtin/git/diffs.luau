--!strict

local progress = require("@ds/progress")

-- A file's lines for `Changes.list`, and what stands under them while there are none.
return function(zeron: any, words: any)
	return function(m: any, of: (() -> any)?): { lines: (f: any) -> { any }?, foot: (f: any) -> Node?, foot_when: (f: any) -> boolean }
		local function diff(f: any): any
			return m.diff_of(f, if of then of() else nil)
		end
		return {
			lines = function(f: any): { any }?
				local d = diff(f)
				return if d then d.lines else nil
			end,
			foot = function(f: any): Node?
				if f.binary then
					return ui.text { zeron.t("diff.binary"), text_size = "$font.size.sm", color = "$text.tertiary" }
				end
				local d = diff(f)
				if d and d.problem then
					return ui.text { words(d.problem, m.status:peek()).body, text_size = "$font.size.sm", color = "$zeron.tone.danger.ink" }
				end
				if d and d.cut then
					return ui.text { zeron.t("diff.cut"), text_size = "$font.size.sm", color = "$text.tertiary" }
				end
				return ui.row {
					gap = "$space.2",
					items = "center",
					progress.ProgressRing { size = 12, tone = "neutral", label = zeron.s("loading") },
					ui.text { zeron.t("diff.loading"), text_size = "$font.size.sm", color = "$text.tertiary" },
				}
			end,
			foot_when = function(f: any): boolean
				if f.binary then
					return true
				end
				local d = diff(f)
				return d == nil or d.lines == nil or d.cut == true or d.problem ~= nil
			end,
		}
	end
end
