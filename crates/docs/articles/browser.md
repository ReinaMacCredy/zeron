Zeron has a built-in browser in the right pane, so your local app or a website sits beside the conversation. Agents can use it too, and HTML pages they write open in it or render in the chat.

## Open a browser tab

Open the right pane with the pane button at the right of the titlebar (or Cmd+R), then click the **Browser** tab at the head of its tab strip. In a chat, a new tab lists the dev servers running in this project under **Running locally** (or **Running on your device** for a chat on another device); click **Open** next to one. A server appears when a program started in the project folder listens on a port and answers web requests. This works for chats that run on a Mac or a Linux machine.

Or choose **Or enter a website address** and type an address such as `example.com` or `localhost:3000`. The field takes http and https addresses only; it does not search the web. A tab that is not tied to a chat, such as one opened on New chat, shows **Preview your work** with an **Enter an address** button instead of the server list.

The toolbar has **Back**, **Forward**, **Reload page**, the address field, and **Open in default browser**. While the browser has focus:

| Shortcut | Action |
| --- | --- |
| Cmd+L | Focus the address field, while the page has the keyboard; elsewhere it goes to the message box |
| Cmd+T / Cmd+W | New tab / close tab |
| Cmd+[ / Cmd+] | Back / forward |
| Cmd+Shift+R | Reload (**Reload browser page** in [Settings > General > Shortcuts](zeron://settings/shortcuts)) |

## What is kept after a restart

Browser tabs close when Zeron quits, like every right-pane tab. What a site stores, such as your logins and cookies, is kept for next time on macOS 14 or later and on Linux. On macOS 12 and 13 it is kept only until Zeron quits, and a notice under the toolbar says so. On Windows the browser is private and keeps nothing.

That data belongs to a browser profile: one per device for a local workspace, and one per signed-in account and workspace for a synced workspace (see [Devices](zeron://docs/devices)). Turning sync on or off, or signing in or out, switches the profile and closes your open browser tabs.

## Agents in the browser

On macOS, an agent drives tabs in its chat's right pane with the `computer_zeron_browser` tool. It is listed beside `computer` under **Computer** in [Settings > Context & tools > Tools](zeron://settings/tools), with a switch of its own, on by default, that works while Computer use is off. The chat needs Full access.

In a tab, the agent can read the page (its text, its links and fields, and same-site frames), click, type, choose from a list, press keys, scroll, wait for something to appear, go back, forward or reload, answer an alert, confirm or prompt, upload, download and take a screenshot, and it can send up to 12 of these steps at once. Each answer also carries the page's console errors and failed requests, so the agent can find what is broken on a page without running scripts in it. A popup the page opens becomes another agent tab, up to 10 tabs a chat.

Agent tabs share the pane's sign-ins, so the agent sees the sites you are signed in to. Its clicks and keys are page events, not real input, and a site that only accepts real input ignores them.

### What you see

While the agent holds a tab, a violet pointer moves to each thing it acts on, with a pill that names the step, such as "Clicking “Sign in”". A line sweeps under the tab's name, and a red **Stop** pill sits at the bottom centre of the page. In the chat, the running row shows the same step, and when the turn ends the calls fold into one **Browser · N steps** row that opens into one line per step. What the agent types never shows in the pill or the chat.

### Taking the tab back

Click **Stop**, or type in the page yourself, and the agent loses that tab: its next call there is refused. **Stop** also ends the chat's turn. Only you hand the tab back, with **Resume agent** at the start of the page toolbar.

### What the agent asks you first

- **Sites.** A localhost address needs no ask. Any other site asks once per chat: "Allow the agent to use https://example.com in the Zeron browser for this chat?", with **Allow for this chat**. The answer covers that exact address, scheme and port included, so `https://example.com` does not cover `https://www.example.com`. A site you deny stays refused for the rest of the chat, and the agent is told so. When a page moves to a site you have not allowed, the agent reads nothing there until you answer the card for it.
- **Passwords.** Each time the agent is about to type into a password field, a sign-in card asks "Let the agent sign in on …?". Its **Allow once** covers that one call. The agent never sees a password: it reads as `[redacted]`, and password fields are masked in its screenshots.
- **Payment fields.** Card number, security code and expiry fields are never filled; the agent is told to ask you. Zeron spots them by their hints and labels, so a field that has neither can be missed.
- **Uploads.** An upload card names the files and the page. The files must be in the chat's folder, at most 10 files and 25 MB a call.
- **Downloads.** A download is saved into the chat's folder, in `downloads` unless the agent names another folder. One file can be up to 200 MB, and a chat holds at most 5 downloads and 500 MB that the agent has not collected yet. A download from a site the chat has not allowed asks first.
- **Screenshots.** The agent's screenshot is refused when the page holds a frame from another site, an embedded object, or was restored from history; it reads the page as text instead.
- **JavaScript.** The agent runs its own scripts in a page only with **Developer access** on in [Settings > This Mac > Computer use](zeron://settings/computer).

### Browsing handed to a cheaper agent

An agent can hand browsing to a child chat on the cheapest model you have that gets the browser tool, such as Claude Haiku, GPT Luna or Devin SWE; no model is fixed. The child's tab opens in the pane of the chat that handed it the work, which needs to be open in one window. Its site, sign-in and upload cards come to you, as a question waiting on that chat; the agent that handed the work over cannot answer them. **Stop** on the child's tab ends the child: the tab you stopped stays open as your own, and its other tabs close. When the child finishes, its tabs close, and the message that brings its result back carries a **Browser pane facts** block, ahead of the child's own words, that Zeron writes from the pane itself: the sites visited, blocked and declined, and where the last screenshot is. The child's own words are treated as untrusted.

## Annotate

On macOS, click the pencil (**Annotate elements, regions, and drawings**) on a loaded page to mark it up. A toolbar at the top of the page has **Select** (V) to pick elements, **Region** (R) to draw a box, **Draw** (D) for freehand marks, and **Erase** (E) to remove one. The expand button at the left end of the row that holds **Attach** opens a style panel where you can try other font, color, border, and spacing values on what you picked.

![Annotating a page in the browser](browser-annotate.jpg)

Click **Attach** or press Enter. Zeron attaches a screenshot of the marked area to the composer as an [Appshot](zeron://docs/appshots), carrying the page title, URL, and details of the picked elements, adds any requested style changes to your draft, and moves focus to the composer, where you describe the change. You type it there rather than on the page so the page's own scripts cannot change your words. Nothing is sent until you send it. Press Escape, or click the pencil again, to cancel.

## HTML files the agent mentions

On macOS, when an agent's message links or names an `.html` file, it shows a card with the page title and path. **Open in** opens it in your default browser, or in the app you picked last. The arrow next to it lists **Zeron** (a browser tab in the right pane), your browsers, **Reveal in Finder**, and **Copy path**.

## Pages rendered in the chat

An agent can also publish an HTML page straight into the chat, sized to fit. Click the expand arrow on its header to open it larger, switch between **Live** and **Source**, or click **Save .html** to keep a copy. Press Escape to close it. Live pages show on macOS; elsewhere you read the source.

An agent can also point a card at a server running on your machine, such as `localhost:3000`, instead of sending a page. The card is the running page: you can click and type in it, and its header has the address, reload and **Open in browser**. Only `localhost`, `127.0.0.1` and `[::1]` addresses work. If the server refuses or stops, the card says **localhost:3000 is not responding** with **Retry**. On another device the row says where the page runs.

![An HTML page in the chat](browser-html-card.jpg)
