The chat's **Workspace card** has two rows for what agents read at the start of a session: **Instructions**, the folder's `AGENTS.md` and `CLAUDE.md`, and, in a Claude Code chat, **Memory**, the notes Claude saved about the project. Open the card with **Workspace card**, the first of the three buttons at the top right of a chat.

## Instructions

The **Instructions** row shows in every chat that has a folder. It reads **Add** when the folder has neither file, the file's name when it has one, **2 files** when it has both, and **Unsaved** while edits wait. Click it to open **Instructions for** and the project's name.

![The Instructions dialog with AGENTS.md in Lines](instructions-dialog.jpg)

The dialog has a tab for each file, **AGENTS.md** and **CLAUDE.md**, marked **Not created** while the file isn't there. In a Claude Code chat it opens on **CLAUDE.md**, or on **AGENTS.md** when the folder has only that file; in other chats it opens on **AGENTS.md**. **Lines** and **Source** at the top switch between two views of a file that has text:

- **Lines** shows headings, bullets and paragraphs as rows. Click a row to change it, × removes it, and **Add a line** adds one. Code blocks, tables and HTML are shown as they are, with **Edit in Source**.
- **Source** shows the whole file in a code editor.

Click **Save**, or press Cmd+S, to write the files you changed. Lines rewrites only the rows you changed and leaves every other line of the file as it was; a changed bullet that was wrapped over several lines becomes one line. Edits stay when you close the dialog, and the row reads **Unsaved** until you save. The toast after a save says when the agent uses the new text: new sessions read it, and in a Claude Code chat `/compact` makes this session read it too.

### Draft for me

While a file is empty or not created, **Draft for me** asks a model to write its lines from files in the folder such as the README, the Makefile and package files. Each drafted line shows the file it came from, and the dialog names the model: "Drafted by … Check each line before you save." Change or remove lines, then click **Save**; nothing is written before that. **Stop**, or closing the dialog, stops a draft.

After a turn ends in a folder that has neither file, a line under the reply asks "Save how this project works for next time?" **Draft instructions** opens the dialog and starts a draft. × hides the line for that project on this device, and saving instructions hides it too.

### CLAUDE.md beside AGENTS.md

When the folder has `AGENTS.md` and you start a `CLAUDE.md`, the new file begins with the line `@AGENTS.md`, shown in Lines as **Includes AGENTS.md** with "Claude reads AGENTS.md through this line". Its draft asks only for what `AGENTS.md` does not already say. To drop the line, remove it in Source.

### Where it saves

- The files are saved in the chat's folder, on the device the chat runs on. A chat in a worktree saves into its worktree, and other chats get the file once it is committed and merged.
- If a file changed on disk after you opened it, the dialog says so, for example "AGENTS.md changed on disk." **Reload** shows the new text and drops your edits; **Keep mine** saves your text over it. A file deleted on disk offers the same, and **Keep mine** makes it again when you save.
- A file that is a link to another file is not edited here: the dialog says it is a link, and you edit the file it points to. A file that can't be read says why, and one that can't be edited here says so.

## Memory

Claude Code keeps notes about a project in a memory folder, with `MEMORY.md` listing them. In a Claude Code chat, the **Memory** row appears once Claude, running in this chat, has reported that folder. It reads **None**, or the number of notes, such as **3 notes**. Click it to open **Memory**.

![The Memory dialog with a note selected](claude-memory-dialog.jpg)

**Saved by Claude** lists the notes by title, in the order `MEMORY.md` gives them. Choose one to see its title, its file, when it was last saved, and its text. **Search notes** above the list keeps the notes whose title, file name or text holds every word you type: titles match at once, text a moment later. When the chosen note drops out, the top match is chosen; with nothing left the list reads **No notes match** and your words. The field empties when the dialog closes. Claude reads these notes at the start of every session here, and other Claude sessions in this folder or repository use them too, including the terminal.

- **Edit** turns the text into a field with **Cancel** and **Save**; Cmd+S saves too. Saving changes the note's text and keeps the frontmatter at its top as it was. While the field holds changes, choosing another note does nothing and the dialog says "Save or cancel this edit first." Closing the dialog drops an edit you haven't saved.
- **Delete** asks "Delete this note? Claude will no longer remember it." Deleting removes the note's file and its line in `MEMORY.md`.

If a note changed on disk while you edited it, **Reload** shows the new text and drops your edit, and **Keep mine** saves your text over it. A note that changed after you clicked **Delete** is not deleted: the dialog shows its new text so you can check it and delete it again.

Zeron changes notes only in Claude's own project memory, a project's `memory` folder under `projects` in Claude's config folder (`~/.claude` unless Claude is set to use another). When the folder Claude reports is somewhere else, the dialog shows its notes and says they can't be changed here. Memory is for Claude Code chats only; other agents have no **Memory** row.

[Bots](zeron://docs/bots) have a Memory of their own, kept by Zeron, which this dialog does not show.

## Threads in the card

Under its rows the card lists the threads this chat started, under **Threads**, with how many run on the right, such as **2 running**. With none it reads **No threads yet**.
