Computer use lets an agent see and use the apps on your Mac: it reads their windows, clicks and types while you work in others. It needs macOS and a chat at **Full access**. For web pages, agents have a browser of their own that works in every chat: see [Browser](zeron://docs/browser).

## Ask for a task

Type `/computer-use` followed by your task, for example:

```
/computer-use open Calculator and calculate 123 × 45
```

This turns Computer on for that one request. To give agents Computer tools on every turn, turn on **Computer** in [Settings > Browser and computer](zeron://settings/computer). It is off by default.

In a chat that is not at Full access, the request goes on without Computer and the chat says **Computer needs Full access**. Set the chat to Full access, then send it again.

## Follow the work

While the agent uses an app, its reply shows a row, **Mac app**, and under it a card with the app's window. The picture is the one from the agent's newest step, not live video. The bar under it names the step, such as "Clicking in Calculator", and a line of marks above the bar grows by one for each step.

![The card of an agent using Calculator](computer-use-card.jpg)

- **Hide**, the arrow at the end of the row, folds the card away and the agent goes on. The row then shows the current step, how many steps are done, and **Stop**. Later work in that chat stays hidden too, until you click **Show**.
- When the agent is done, the bar reads **Done, 6 steps** and the card folds by itself after about two seconds, unless your pointer is on it. The row keeps the app, the steps and the time, such as **Used Calculator** and "6 steps · 21s".
- Open a finished card and move along its marks to see each step again, with its picture.

One card holds everything the agent did in one turn, in apps and in the browser. The pictures are kept on the Mac that ran it, up to 60 MB a chat, with the oldest turns making room first. Deleting the chat deletes them.

On another of your computers the card shows the same pictures and has **Stop**; you take over on the Mac itself. On a phone, see [Devices and computer use on iPhone](zeron://docs/mobile-devices).

## Take over, or stop it

- **Take over** on the card, or a click on its picture, makes the agent wait. The card reads **You have control** until you click **Give back**. After five minutes without it the agent stops waiting and tells you what is left.
- Click or type in the app itself and the agent pauses, with a line in the chat such as "Paused while you used Calculator". Once your input goes quiet it looks at the window again and goes on.
- **Stop** on the card ends its use of apps, and of the browser, for that turn. The agent can still answer you. The chat's own Stop button ends the whole turn.
- **Escape** stops every chat that is using an app or the browser on this Mac, while an agent drives an app.

The agent works in the background by default. It can bring a window forward when your task asks to watch, and background input may still affect which window has focus. Two chats can use different apps at the same time; an app one chat is using is refused to the other until that turn ends.

## macOS permissions

Zeron needs three macOS permissions. When one is off as an agent starts, a card over the message box asks for it, such as **Turn on Input Monitoring first**, and says what it is for. **Open System Settings** takes you to its page. The agent waits, and goes on by itself once the permission is on. **Not now** leaves it off.

![Zeron asks for Input Monitoring before the agent starts](computer-use-consent.jpg)

- **Accessibility** to click and type in your apps.
- **Input Monitoring** to notice when you take over.
- **Screen Recording** to see the screen. The rest works without it: after **Not now** that chat goes on without pictures.

If macOS asks to quit and reopen Zeron, say yes: the agent waits for that too.

## What it asks first

At Full access Zeron does not ask before each app. The agent is told to check with you right before purchases, deletions, sending messages or forms, installs, and typing sensitive data. Zeron itself asks two things, in a card over the message box:

- **Bring Calculator to the front?** Some input only reaches an app that is in front. It covers your screen until the turn ends. Choose **Allow for this turn** or **No**.
- **Let the agent use your Google Chrome profile?** The agent wants to work in your own Chrome or Edge, in the tabs you are signed in to. Choose **Allow for this task**, **Always** or **Deny**.

## Notes in the chat

| Note | What it means |
| --- | --- |
| **Computer is off for ordinary turns** | The agent tried to use the desktop, but **Computer** is off and you did not ask with `/computer-use`. **Use for this request** puts `/computer-use` in front of your draft so the next message may use it. |
| **Computer is unavailable for this turn** | The desktop could not be reached. The note says why. |
| **Computer control needs setup** | A macOS permission or the desktop driver is not ready. The note says what to turn on. |
| "Desktop access revoked by you" | You stopped the agent's use of apps for that turn, with **Stop** or, with "(Esc)" after it, with Escape. |
| "Left 2 Safari windows open" (for example) | Windows the agent opened during the turn are still open. |

## Settings > Browser and computer

The page has a half for the browser, described in [Browser](zeron://docs/browser), and one for **Computer**. You can change it only on the Mac itself.

- **Computer**: the switch that gives agents Computer in every chat at Full access. The line under it says whether the desktop is ready.
- **Accessibility**, **Input Monitoring** and **Screen Recording**: each reads **On**, or has **Open System Settings**.
- **Cursor colors**: **Stock** (the default, a monochrome pointer) or **Custom**, which adds **Fill** and **Rim** fields for hex colors such as `#ff8800`. Custom colors apply to new computer sessions.
- **Click sounds**: **Foreground clicks** (the default), **Foreground and background clicks**, or **Off**.
- **Always-allowed apps**: what you answered **Always** for, such as a browser profile. Remove one and Zeron asks again.
- **Getting started**: a three-step guide (**Ask for a task**, **Answer what it asks**, **Follow and stop**). It stays open until you click **Got it** or **Hide guide**; after that, **Show guide** brings it back.
- **Advanced**: click **Show** for **Desktop driver**, the driver's revision and whether it matches this build.

![Settings > Browser and computer](computer-use-settings.jpg)

> To show an agent a window without giving it control, use an [Appshot](zeron://docs/appshots).
