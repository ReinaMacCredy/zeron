Zeron has a built-in browser in the right pane, so your local app or a website sits beside the conversation. Agents can use it too, and HTML pages they write open in it or render in the chat.

## Open a browser tab

Open the right pane with the pane button at the right of the titlebar (or Cmd+R), then click the **Browser** tab at the head of its tab strip. Type an address such as `example.com` or `localhost:3000` and press Enter; words that are not an address go to your search engine, which you pick in [Settings > Browser](zeron://settings/browser). The field suggests the dev servers running in this project as you type.

The toolbar has **Back**, **Forward**, **Reload** (**Stop** while a page loads), the address, **Annotate** and **Open in Browser**, which opens the page in your default browser. **More** has zoom, **Find in page**, **Copy Link**, **History…** and **Browser Settings…**. While the browser has focus:

| Shortcut | Action |
| --- | --- |
| Cmd+L | Focus the address field, while the page has the keyboard; elsewhere it goes to the message box |
| Cmd+T / Cmd+W | New tab / close tab |
| Cmd+[ / Cmd+] | Back / forward |
| Cmd+Shift+I | Annotate |
| Cmd+Shift+R | Reload (**Reload browser page** in [Settings > General > Shortcuts](zeron://settings/shortcuts)) |

## What is kept after a restart

Browser tabs close when Zeron quits, like every right-pane tab. What a site stores, such as your logins and cookies, is kept for next time on macOS 14 or later and on Linux. On macOS 12 and 13 it is kept only until Zeron quits, and a notice under the toolbar says so. On Windows the browser is private and keeps nothing.

That data belongs to a browser profile: one per device for a local workspace, and one per signed-in account and workspace for a synced workspace (see [Devices](zeron://docs/devices)). Turning sync on or off, or signing in or out, switches the profile and closes your open browser tabs.

## Agents in the browser

On macOS, any chat's agent can open and use real web pages with the `browser` tool, whichever agent runs it and whatever its access mode. It opens a page when the task needs a live one: a site to use, a page that needs a sign-in, a local app to check. The switch is **Browser** in [Settings > Browser and computer](zeron://settings/computer), on by default, and it does not depend on [computer use](zeron://docs/computer-use).

In a tab, the agent can read the page (its text, its links and fields, and same-site frames), click, type, choose from a list, press keys, scroll, wait for something to appear, go back, forward or reload, answer an alert, confirm or prompt, upload, download and take a screenshot, and it can send up to 12 of these steps at once. Each action waits until the page has settled, and its answer says what changed on the page. It also carries the page's console errors and failed requests, so the agent can find what is broken on a page without running scripts in it. A popup the page opens becomes another agent tab, up to 10 tabs a chat.

Agent tabs share the pane's sign-ins, so the agent sees the sites you are signed in to. Its clicks and keys are page events, not real input, and a site that only accepts real input ignores them.

### The live card

While the agent works, its reply shows a row, **Browser** and the site, and under it a card with the page itself, live, at the size of the card. The agent's cursor moves to each thing it acts on. The bar under the page names the step, such as "Clicking “Add to cart”", and a line of marks above the bar grows by one for each step. What the agent types never shows in a step.

![A chat's browser card while the agent places an order](browser-live-card.jpg)

The page is in one place at a time, and moving it never reloads it:

- **Hide**, the arrow at the end of the row, folds the card away and the agent goes on. The row then shows the current step, how many steps are done, and **Stop**. Later work in that chat stays hidden too, until you click **Show**.
- **Open in panel**, beside it, moves the page to the right pane, with the address and the other tabs. **Show in chat**, on the row and in the page's toolbar, brings it back. Closing the pane puts the page back where it was: in the card, or hidden.

![The agent's page in the right pane, with its step under it](browser-card-panel.jpg)

When the agent is done, the bar reads **Done, 6 steps** and the card folds by itself after about two seconds, unless your pointer is on it. The row keeps the site, the steps and the time, such as **Used shop.example** and "6 steps · 21s". Open it again and move along the marks to see each step with its picture. The pictures are kept with the chat on the Mac that ran it, and are deleted with it.

![A finished card at its fourth step](browser-card-replay.jpg)

### Take over, or stop it

- **Take over** on the bar, a click on the page, or typing in it gives you the tab, and the agent waits. The bar reads **You have control** until you click **Give back**. After five minutes without it the agent stops waiting and tells you what is left.
- **Stop** ends the browser, and the use of apps, for that turn. The agent can still answer you. The chat's own Stop button ends the whole turn.

### What the agent asks you first

Each question shows on a card over the message box, also while the page is hidden, and the row reads **Waiting for your answer**, or **Waiting for you to sign in**.

- **Sites.** A localhost address needs no ask. Any other site asks once per chat: **Let the agent use shop.example?** "It acts as you there, with your sign-in. Passwords and card numbers still wait for you." **Allow in this chat** covers that exact address, scheme and port included, so `https://example.com` does not cover `https://www.example.com`. **Always** allows it in every chat and lists it under **Always-allowed sites** in Settings, where you can remove it. A site you **Deny** stays refused for the rest of the chat, and the agent is told so. When a page moves to a site you have not allowed, the agent reads nothing there until you answer the card for it.
- **Uploads.** **Let the agent upload to shop.example?** names the files and the page, and **Allow once** covers that one upload. The files must be in the chat's folder, at most 10 files and 25 MB a call.
- **Downloads.** A download is saved into the chat's folder, in `downloads` unless the agent names another folder. One file can be up to 200 MB, and a chat holds at most 5 downloads and 500 MB that the agent has not collected yet. A download from a site the chat has not allowed asks first. In a Supervised chat every download asks before it is saved, and a read-only chat saves none.

![Zeron asks before an agent uses a new site](browser-site-question.jpg)

### Signing in to a site

When a page asks for a sign-in, Zeron shows its own card, such as **Sign in to shop.example** or, when the page already has your account, **Password for shop.example**. Type on the card and click **Fill in**. Zeron types it into that page only, and only while the page is still the one that asked. What you type goes straight from the card to the page: it is not in the chat, not in a file, and the agent learns only that the fields are filled. A one-time code gets a card of its own, **Code for shop.example**.

![The password card over the message box, and the page it is for](browser-sign-in-card.jpg)

- **Sign in on the page** opens the page in the right pane and gives you control. Use it for a passkey, a captcha or a button such as "Sign in with Google", then click **Give back**.
- **Not now** leaves the page as it is, and the agent does not ask for that site again in the same turn.
- If the form sends what you type to another site, the card names that site before you type.

Zeron fills in only pages on https or localhost, and never a form that sets a new password: do those on the page. The agent never types a password or a code itself. What you typed reads as `[redacted]` to it and is masked in its pictures.

You usually sign in once: the browser keeps a site's sign-in as described in **What is kept after a restart**.

### What it never gets

- **Payment fields.** Card number, security code and expiry fields are never filled; the agent is told to ask you. Zeron spots them by their hints and labels, so a field that has neither can be missed.
- **Pictures of other sites' frames.** The agent's screenshot is refused when the page holds a frame from another site, an embedded object, or was restored from history; it reads the page as text instead.
- **Its own scripts.** The agent runs JavaScript in a page only with **Developer access** on in [Settings > Browser and computer](zeron://settings/computer), off by default. Page scripts can read sensitive site data, and the password and payment checks do not hold for them. Once Zeron has filled in a sign-in on a page, scripts are refused there until the page is reloaded, and a page where a script ran has to be reloaded before Zeron fills it in.

### When a child chat browses

A chat calls the browser itself, so it does not need a child chat for the web. When a child chat does open a page, its tab opens in the pane of the chat that started it, and its cards come to you, as a question waiting on that chat. **Stop** on the child's tab ends its browsing for that turn: the agent's tabs close, and one you had taken over stays open as your own. When the child finishes, the tabs its agent opened close and one you opened stays, and the message that brings its result back carries a **Browser pane facts** block that Zeron writes from the pane itself: the sites visited, blocked and declined, and where the last screenshot is. The child's own words are treated as untrusted.

## Annotate

Click **Annotate** in the toolbar, or press Cmd+Shift+I, to point at parts of a loaded page. The page reads **Point at an element, or drag a region**: click an element to pick it, or drag a box around an area. Hold Shift to pick more than one, up to 24. Escape finishes without picking.

![Two picks on a page, and their chips in the message box](browser-annotate.jpg)

Each pick gets a number on the page and a chip in the message box. The chip carries the page's title and address and what the element is: its place in the page, its text, its HTML and its main styles, with values that look like secrets taken out. Describe the change in the message box; the page's own scripts cannot change your words there. Nothing is sent until you send the message.

## HTML files the agent mentions

On macOS, when an agent's message links or names an `.html` file, it shows a card with the page title and path. **Open in** opens it in your default browser, or in the app you picked last. The arrow next to it lists **Zeron** (a browser tab in the right pane), your browsers, **Reveal in Finder**, and **Copy path**.

## Pages rendered in the chat

An agent can also publish an HTML page straight into the chat, sized to fit. Click the expand arrow on its header to open it larger, switch between **Live** and **Source**, or click **Save .html** to keep a copy. Press Escape to close it. Live pages show on macOS; elsewhere you read the source.

An agent can also point a card at a server running on your machine, such as `localhost:3000`, instead of sending a page. The card is the running page: you can click and type in it, and its header has the address, reload and **Open in browser**. Only `localhost`, `127.0.0.1` and `[::1]` addresses work. If the server refuses or stops, the card says **localhost:3000 is not responding** with **Retry**. On another device the row says where the page runs.

![An HTML page in the chat](browser-html-card.jpg)
