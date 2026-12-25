When an agent uses the browser or an app on a Mac, or runs commands in a project, the iPhone shows it in the session and lets you answer, watch and stop it. The agent always runs on the Mac; see [Browser](zeron://docs/browser) and [Computer use](zeron://docs/computer-use) for how it works there. Android shows the same card and questions.

## The browser and apps in the transcript

What the agent does in the browser and in apps in one turn is one row, **Browser** or **Mac app**, with a card under it. The card shows the picture from the newest step, and the bar under it says what the agent is doing, such as "Clicking “Add to cart”".

![The card of a Mac app in a session, and one step full screen](ios-control-card.jpg)

- Tap the picture to see it full screen. Swipe, or slide a finger along the marks at the bottom, to go through the steps; "3 of 6" says where you are. Pinch to zoom.
- Tap the row to hide the card. The row then shows the current step, how many steps are done, and a stop button. The phone remembers this for that chat, so later work there stays one line until you tap the row again.
- When the agent is done, the card folds by itself after about two seconds and the row reads, for example, **Used shop.example** with its steps and time. Tap the row to look back.

The bar and the row also say when it is your turn: "Waiting for your answer", "Waiting for you to sign in", or "You have control" while someone at the Mac has taken over. Giving control back is done on the Mac.

Calls to a phone or simulator fold under "Used device controls".

## Questions from the agent

Each question is a card in the transcript with the same words as on the Mac:

- **Let the agent use shop.example?** before it opens a site that is new to the chat. Answer with **Deny**, **Always** or **Allow in this chat**; the card then reads, for example, "Allowed shop.example in this chat".
- **Bring** an app **to the front?** before the agent raises a window over yours, with **No** or **Allow for this turn**.
- **Let the agent use your Google Chrome profile?** before it works in your own browser, with an **Elevated Risk** line.
- **Turn on** a macOS permission **first**. **Open System Settings** opens it on the Mac, where you turn it on. The agent goes on by itself after that.

A sign-in is typed on the Mac, never on the phone: the phone says "Sign in to shop.example on your Mac".

When computer use was off for a request, the card **Computer is off for ordinary turns** has **Use for this request**, which puts `/computer-use` in the composer so the next message may use the Mac. Short notes mark what happened there, such as "Desktop access revoked by you", "Paused while you used" an app, or how many windows it left open.

## Stop it

- In a chat: tap the stop button on the card, on the row while the card is hidden, or at the top right of the full-screen view. The agent stops using the browser and apps for that turn and can still answer you.
- On a whole Mac: **Settings** > **Devices** > the Mac > **Stop computer use** does the same for every chat working on that Mac. It asks "Stop computer use on" that Mac first. The row shows only for a computer that can run computer use.

## Terminal

**Terminal** in the session's **…** menu opens the chat's terminals on the Mac, one tab each, in their colors, refreshed every second. "Output only. Type into this terminal on the Mac." With none yet, it says "No terminals in this chat yet." See [Terminal](zeron://docs/terminal).

## Project actions

**Project Actions** in the session's **…** menu lists the project's actions with their icon and command. Tap **Run** to start one on the Mac; it shows **Running**, then how it ended, such as "Failed (exit 1)". Tap a run to open its terminal: "Each run opens a tab named after the action in Terminal." A project with no actions says to add them on the Mac. See [Projects](zeron://docs/projects).
