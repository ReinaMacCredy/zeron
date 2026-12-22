Zeron updates itself and the agent CLIs it runs, and tells you what changed in each release.

## Updating the app

Zeron checks for a new version shortly after launch and then every hour. When one is out, a dot appears on **Settings** in the app rail. Hover the button to read what waits; click it, and Settings opens on [About & updates](zeron://settings/updates), where **Updates** lists it:

- Zeron downloads the new version in the background while you keep working.
- **Restart to update** starts it. A version you did not restart for installs when you quit.
- A download that failed says why and has **Retry**.
- **Skip** takes this version off the list until the next one.

On a copy that cannot replace itself, such as a source build or a Mac copy running from a disk image, clicking **Update** says why. On a Mac, move Zeron to your Applications folder and open it from there.

## Settings > About & updates

[Settings > About & updates](zeron://settings/updates) gathers every update in one page:

- The first block shows the version and build you run. **Copy** beside **Version info** copies them for a bug report.
- **Updates** starts with Zeron's own row: **Check for updates**, or the version that waits with **Update**, **Restart to update** or **Retry**. **Get beta updates** switches to the beta channel.
- Under it is each agent CLI with a new version, by device when several have one, with **Update** and **Skip**. A CLI Zeron cannot update has **View steps**. One you must update on another device has **Copy command**.
- **Update all** opens a dialog that lists what will update, how many running chats it stops, and what is **Not included** and why. **Skip all** hides everything listed until there is a newer version.
- **Devices** lists each paired device with the Zeron version it runs, and says **Update on that device** where one is behind.

![About & updates in Settings, with two agent updates waiting](updates-page.jpg)

To check by hand, click **Check for updates** there, or choose **Zeron > Check for Updates…** in the menu bar on macOS.

From a terminal, `zeron update` checks and installs in one step, and `zeron update --check` only reports.

## Updating agents

When agent CLIs (Claude, Codex, and others) have an update on any of your devices, the same dot shows on **Settings**, and [About & updates](zeron://settings/updates) lists them under Zeron's own row, by device. Each has **Update** and **Skip**, and **Update all** lists what it will do before it starts. On a new install, setup's **Your agents** step shows the same count with **Update all**.

Each agent's **Update policy** is in its settings in [Settings > Providers](zeron://settings/providers), and the refresh button in that page's header looks for new versions. With **Check for agent and plugin updates** off in [Settings > General](zeron://settings/general) under **Privacy**, Zeron looks only when you check yourself.

## Resuming after a usage limit

When a thread stops on a plan's usage limit, a notice inside that chat's composer says so. While Zeron waits to continue the thread on its own shortly after the reset, it reads, for example, "Waiting for the Claude Code reset at 4:10 PM." with **Cancel** to keep the thread stopped. Otherwise it reads, for example, "**Claude Code 5-hour limit reached.** Resets at 4:10 PM." with **Wait for reset**, which turns the automatic resume back on, and **Switch model** (or **Switch to** a model Zeron offers) to go on with another model now. The usage ring in the rail turns red with a **!** while a chat waits.

This follows **Auto-resume after usage limits** in [Settings > Providers](zeron://settings/providers), which is on by default and set per device.

## What's new

After an update, a card at the bottom of the sidebar shows the release: a moving preview or a picture, **New · v** and the version, the release's headline feature, and a count of its smaller changes, such as "+ 9 improvements and fixes". While the sidebar is hidden, the card floats at the bottom left, beside the rail. Click the card (**See what's new**) to open the **What's new** dialog on that release's highlights, or click the **×** to dismiss it. Each new feature has its own section, most with a moving picture; the smaller changes follow as one list under **Improvements and fixes**. **Changelog** at the top of the dialog lists every release, newest first. Escape or a click outside closes the dialog.

![The What's new card](updates-whats-new-card.jpg)

To open it any time, choose **Help > What's New…** in the menu bar.

On iPhone, the same card shows above the tabs after an update, and **Settings** > **Help** > **What's New** opens the release and the changelog. See [Zeron on iPhone](zeron://docs/mobile).

## The Help menu

The question-mark button in the app rail (**Help**) opens a menu with:

- **Docs**: opens these help pages. See [Getting around](zeron://docs/getting-around).
- **What's New**: the latest release's highlights, with **Changelog** at the top for every release.
- **Keyboard shortcuts**: opens [Settings > General > Shortcuts](zeron://settings/shortcuts).
- **Star Zeron on GitHub**: opens the repository in your browser.

## One sheet per launch

Zeron shows at most one sheet each time it starts. A new install opens on setup in three steps: a welcome that offers sync (**Use without an account** keeps everything on this device), **Your agents**, and a last step with a link to these docs. After an update it is the What's new card above, and only one card is shown however many releases you skipped. How Tasks and plans work is in [Tasks](zeron://docs/tasks) and [Mission](zeron://docs/mission).

## What Zeron sends on its own

**What Zeron sends on its own**, under **Privacy** in [Settings > General](zeron://settings/general), lists four kinds of request Zeron and its agents make without you asking. Each is on until you turn it off, and the row says how many are on, such as **4 of 4 on**. Click the row to show its switches.

- **Check agent usage automatically** asks each signed-in agent's provider for your plan usage at start, every 5 minutes and after turns. Off, it asks only when you open the account picker.
- **Check for agent and plugin updates** looks for new agent versions every 6 hours, and for plugin updates. Off, it looks only when you check yourself. Zeron's own updates are not affected.
- **Download model lists and prices** fetches model lists, prices from models.dev, and which agent versions Zeron works with. Off, Zeron uses the copies it has and cannot warn about an agent version it does not support.
- **Let agents send their own telemetry**: off, every agent Zeron starts gets its telemetry and error reports turned off. Claude Code and Codex honor this; another agent may still send its own. It applies as each agent starts.

**Send crash and error reports** is its own row below it, on until you turn it off. It sends Zeron's server a scrubbed report when Zeron or its engine crashes or hits an error, including macOS's crash logs for this Zeron, whether or not you're signed in. When you're signed in, a report is linked to your Zeron account. Off, nothing is kept to send later, and reports waiting to go are deleted. With the `ZERON_DISABLE_ERROR_REPORTING` environment variable set, the row reads **Disabled by ZERON_DISABLE_ERROR_REPORTING.** and its switch is off and can't be changed.
