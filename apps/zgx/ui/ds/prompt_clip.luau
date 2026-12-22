local AttachmentMentions = require("@self/attachment_mentions")

local M = {}

M.MIME = "application/x-zeron-prompt"

export type File = { name: string, path: string, number: number? }
export type Clip = { text: string, files: { File } }

-- The files stay here, the clipboard holding a mark of the copy: a web page can read a paste's types and write its own.
local written: { mark: string, clip: Clip }? = nil
local copies = 0

function M.content(plain: string, text: string, files: { File }): any
	if #files == 0 and text == plain then
		return plain
	end
	copies += 1
	written = { mark = `{ui.now()}:{copies}`, clip = { text = text, files = files } }
	return { text = plain, types = { [M.MIME] = (written :: any).mark } }
end

function M.sent_files(text: string, attachments: { any }?): { File }
	local out: { File } = {}
	local mentions = AttachmentMentions.mentions(text)
	for _, a in attachments or {} do
		if type(a.path) == "string" and a.path ~= "" and (a.kind == "image" or a.kind == "file") then
			local file: File = { name = AttachmentMentions.display_name(a.name or string.match(a.path, "([^/\\]+)$") or a.path), path = a.path }
			for _, m in mentions do
				if AttachmentMentions.names(m, a.path) then
					file.number = m.index
					if not m.image then
						file.name = m.label
					end
					break
				end
			end
			table.insert(out, file)
		end
	end
	return out
end

function M.draft_files(text: string, cargo: { any }): { File }
	local named: { [number]: boolean } = {}
	for _, m in AttachmentMentions.mentions(text) do
		named[m.index] = true
	end
	local out: { File } = {}
	for _, item in cargo do
		if
			type(item.number) == "number"
			and named[item.number]
			and type(item.path) == "string"
			and (item.kind == "image" or item.kind == "file")
			and not item.pasted
			and not item.on_host
		then
			table.insert(out, { name = item.name, path = item.path, number = item.number })
		end
	end
	return out
end

function M.read(): Clip?
	local ok, mark = pcall(ui.clipboard.read_type, M.MIME)
	if not ok or not written or mark ~= written.mark then
		return nil
	end
	return written.clip
end

return M
