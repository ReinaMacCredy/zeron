A goal is Claude Code's own `/goal` command: you give it a condition, and Claude Code keeps taking turns until a check says the condition holds. Zeron shows the goal beside the chat, so you can see what the agent is working toward, how far it got, and stop it. Only Claude Code chats have goals.

## Set a goal

In a Claude Code chat, send `/goal` followed by the condition, for example `/goal every test in the shop passes`. Claude Code starts working. After each turn it checks the condition, and when the condition does not hold yet it takes another turn.

## Where the goal shows

- A **Goal** pill appears above the composer. It reads **Goal · not checked** until the first check, then counts the turns, as in **Goal · 2 turns**, and reads **Goal · paused** while the goal is paused.
- Click the pill for a card with the condition, the number of turns and the reason the last check gave, as in **2 turns · last check:** and the reason. **Show all** opens a long condition or reason, and **Show less** folds it again.
- With the **Workspace card** open (the first of the three buttons at the top right of a chat), the same content is the **Goal** section at the top of the card, and the pill is hidden.

![The Goal pill and its card while a goal runs](goal-pill.jpg)

## Stop or clear a goal

- While a turn runs, the button beside **Goal** reads **Stop and clear**: it stops the turn, then clears the goal. If the turn does not stop, a toast says "Couldn't stop the turn. The goal is still set."
- With no turn running, the button reads **Clear**.
- Sending `/goal clear` does the same as the button.

A line in the chat, **Goal cleared:** and the condition, marks where the goal was cleared.

## Paused goals

A goal pauses in two cases, and the card says which:

- **Paused · you stopped it**: you stopped a turn while the goal was set.
- **Paused · 9 checks without progress**: Claude Code stopped after nine checks that found no progress.

Any message starts a paused goal again. **Clear** removes it.

A goal that paused after nine checks waits on you. Until you open the chat, its row in the sidebar reads **Goal paused**, and the tray under the titlebar pill lists it under **Needs you** as **Goal paused · 9 checks**, with **Dismiss** and **Open**. Cmd+Shift+J goes to it as it goes to a chat with a question. A goal you stopped yourself is not listed.

![A paused goal at the top of the Workspace card](goal-card.jpg)

## When a goal ends

When a check ends the goal, the pill and the Goal section go away, and a line in the chat marks where it ended. When Claude Code drops the goal after a turn that failed, the card goes away without a line.

> The goal belongs to the Claude Code session of that chat. It is still shown after Zeron restarts, and a chat you switch to another agent drops it.
